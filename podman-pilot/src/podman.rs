//
// Copyright (c) 2022 Elektrobit Automotive GmbH
// Copyright (c) 2023 Marcus Schäfer
//
// This file is part of flake-pilot
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in
// all copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.
//
use crate::defaults;
use crate::config::{RuntimeSection, config, is_usermode};

use atty::Stream;
use rand::prelude::*;
use rand_chacha::ChaCha20Rng;

use flakes::user::{User, mkdir, get_caller_name};
use flakes::lookup::Lookup;
use flakes::io::IO;
use flakes::error::FlakeError;
use flakes::command::{CommandError, CommandExtTrait, ProcessError};
use flakes::config::read_storage_conf;
use flakes::podman as engine;

use std::io;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::env;
use std::fs;
use std::io::Write;

use spinoff::{Spinner, spinners};
use regex::Regex;


pub fn create(
    program_name: &String
) -> Result<(String, String), FlakeError> {
    /*!
    Create container for later execution of program_name.
    The container name and all other settings to run the program
    inside of the container are taken from the config file(s)

    CONTAINER_FLAKE_DIR/
       ├── program_name.d
       │   └── other.yaml
       └── program_name.yaml

    All commandline options will be passed to the program_name
    called in the container. An example program config file
    looks like the following:

    container:
      name: name
      target_app_path: path/to/program/in/container
      host_app_path: path/to/program/on/host

      # Optional base container to use with a delta 'container: name'
      # If specified the given 'container: name' is expected to be
      # an overlay for the specified base_container. podman-pilot
      # combines the 'container: name' with the base_container into
      # one overlay and starts the result as a container instance
      #
      # Default: not_specified
      base_container: name

      # Optional additional container layers on top of the
      # specified base container
      layers:
        - name_A
        - name_B

      runtime:
        # Resume the container from previous execution.
        # If the container is still running, the app will be
        # executed inside of this container instance.
        #
        # Default: false
        resume: true|false

        # Attach to the container if still running, rather than
        # executing the app again. Only makes sense for interactive
        # sessions like a shell running as app in the container.
        #
        # Default: false
        attach: true|false

        # Pilot options which are always effective for this
        # application. The same options can be given at call
        # time and then take precedence over the setting here
        pilot_options:
          - "%ignore_missing_volume_path"
          - "%pull_newer"
          - "%prune_images"

        podman:
          - --storage-opt size=10G
          - -ti

    Calling this method returns a vector including the
    container ID and and the name of the container ID
    file.
    !*/
    // setup app command path name to call
    let target_app_path = get_target_app_path(program_name);

    // get runtime section
    let RuntimeSection {
        resume, attach, podman, ..
    } = config().runtime();

    // Read optional @NAME pilot argument to differentiate
    // simultaneous instances of the same container application.
    // If no @NAME is assigned and the flake is not a resume flake
    // and not an attach flake, a random seed sequence_number
    // considered collision free is used as described in:
    // https://rust-random.github.io/book/guide-seeding.html#fresh-entropy
    let (name_value, _): (Vec<_>, Vec<_>) = env::args()
        .skip(1).partition(|arg| arg.starts_with('@'));
    for instance_name in &name_value {
        if ! Lookup::is_safe_instance_name(instance_name) {
            return Err(FlakeError::IOError {
                kind: "Invalid instance name".to_string(),
                message: format!(
                    "The instance name {instance_name} contains characters \
                    which are not allowed"
                )
            })
        }
    }
    let name = name_value.first().map(String::as_str).unwrap_or("");
    let suffix = if name.is_empty() && ! (resume || attach) {
        let mut rng = ChaCha20Rng::from_os_rng();
        let sequence_number: u32 = rng.random();
        format!("@NAME={sequence_number}")
    } else {
        name.to_string()
    };

    // A flake registered by the calling user runs in the user
    // specific podman setup, a system wide flake in the system
    // wide setup
    let usermode = is_usermode();
    // name of the user the flake is called for
    let calling_user_name = get_caller_name();
    // user identity to use for podman calls
    let user = if usermode {
        // The system wide storage conf is not in use.
        // This indicates a user specific storage setup is in place.
        // all provisioning operations need root permissions
        // and will be disabled
        User::from(calling_user_name.as_str())
    } else {
        // A system wide flake runs as root, a user who calls it
        // got this pilot started as root by the helper
        User::ROOT
    };

    // A delta container is provisioned in the system wide storage
    // which needs root permissions. Such a flake is refused before
    // anything is pulled or created for it
    if usermode && config().container.base_container.is_some() {
        return Err(FlakeError::ProvisioningNotSupported)
    }

    // Make sure CID dir exists. The meta data directory it is
    // placed in is not created by the pilot, a missing one is an
    // error which is reported before the storage paths are created
    let container_ids_dir = engine::init_cid_dir(user)?;

    // read podman storage setup
    let storage = read_storage_conf(usermode)?;

    // create storage paths
    mkdir(storage.get("graphroot").unwrap(), "755", user)?;
    let container_runroot = format!(
        "{}/{}", storage.get("runroot").unwrap(), calling_user_name
    );
    mkdir(&container_runroot, "700", user)?;

    let container_cid_file = engine::cid_file(
        &container_ids_dir, &format!("{program_name}{suffix}")
    );
    IO::no_symlink(&container_cid_file)?;

    let pilot_options = Lookup::get_pilot_run_options(
        config().pilot_options()
    );

    // init podman creation call
    let mut app = engine::setup_podman_call(usermode);
    app.arg("create");
    // An image which is in the local registry is used as it is. Only
    // with %pull_newer the registry is asked for a newer one on every
    // creation. An image which is missing is pulled in any case
    if pilot_options.contains_key("%pull_newer") {
        app.arg("--pull=newer");
    }
    app.arg("--cidfile").arg(&container_cid_file);

    // Check early return condition in resume mode
    if Path::new(&container_cid_file).exists() &&
       gc_cid_file(&container_cid_file)? && (resume || attach) {
        // resume or attach mode is active and container exists
        // report ID value and its ID file name
        let cid = fs::read_to_string(&container_cid_file)?;
        return Ok((cid, container_cid_file));
    }

    // Garbage collect occasionally, unused images only with %prune_images
    gc(user, pilot_options.contains_key("%prune_images"))?;

    // create the container with configured runtime arguments
    let var_pattern = Regex::new(r"%([A-Z]+)").unwrap();
    let mut is_volume = false;
    for arg in podman.iter().flatten().flat_map(|x| x.splitn(2, ' ')) {
        let mut arg_value = arg.to_string();
        // The value of a variable can contain another %VAR reference.
        // Expansion is therefore done repeatedly but only up to a
        // fixed limit. Without it a variable value referencing itself
        // would keep this loop running forever
        let mut expansion_count = 0;
        while var_pattern.captures(&arg_value.clone()).is_some() {
            expansion_count += 1;
            if expansion_count > defaults::VAR_EXPANSION_LIMIT {
                return Err(FlakeError::IOError {
                    kind: "Invalid runtime option".to_string(),
                    message: format!(
                        "Too many variable expansions in: {arg}"
                    )
                })
            }
            for capture in var_pattern.captures_iter(&arg_value.clone()) {
                // replace %VAR placeholder(s) with the respective
                // environment variable value if possible.
                // If not possible replace by the variable name
                let var_name = capture.get(1).unwrap().as_str();
                let var_value = env::var(var_name)
                    .unwrap_or(format!("${var_name}"));
                arg_value = arg_value.replace(
                    &format!("%{var_name}"), &var_value
                );
            }
        }
        if arg_value == "--volume" || arg_value == "-v" {
            is_volume = true;
            continue
        } else if is_volume {
            is_volume = false;
            if pilot_options.contains_key("%ignore_missing_volume_path") {
                let host_volume_path = arg_value.split(':').next().unwrap_or("");
                if ! Path::new(&host_volume_path).exists() {
                    if Lookup::is_debug() {
                        debug!("Volume path {} not found", host_volume_path);
                        debug!("Call option --volume {} skipped", arg_value);
                    }
                    continue
                }
            }
            app.arg("--volume");
            app.arg(arg_value);
        } else {
            app.arg(arg_value);
        }
    };

    // set default runtime arguments if none configured
    let has_runtime_args = podman
        .as_ref().map(|p| !p.is_empty()).unwrap_or_default();
    if !has_runtime_args {
        app.arg("--tty").arg("--interactive");
    }

    if target_app_path != "/" {
        if resume {
            app.arg("--init");
            app.arg("--entrypoint").arg("sleep");
        } else {
            app.arg("--entrypoint").arg(target_app_path.clone());
        }
    }

    // setup container name to use
    app.arg(
        config().container.base_container.unwrap_or(config().container.name)
    );

    // setup entry point
    if resume {
        // create the container with a sleep entry point
        // to keep it in running state
        // sleep "forever" ... I will be dead by the time this sleep ends ;)
        // keeps the container in running state to accept podman exec for
        // running the app multiple times with different arguments
        // Note: This requires the sleep program to be found in the container
        if target_app_path != "/" {
            app.arg("4294967295d");
        } else {
            // If the target_app_path is set to / this means the
            // container configured entry point is called. Such a
            // setup cannot be used as resume flake because we
            // don't know the entry point command to exec
            return Err(FlakeError::UnknownCommand)
        }
    } else {
        for arg in Lookup::get_run_cmdline(Vec::new(), false) {
            app.arg(arg);
        }
    }
    // create container
    if Lookup::is_debug() {
        debug!("{:?} {:?}", app.get_program(), app.get_args());
    }
    let mut spinner = None;
    if pilot_options.contains_key("%progress") {
        spinner = Some(
            Spinner::new_with_stream(
                spinners::Line, "Launching flake...",
                None, spinoff::Streams::Stderr
            )
        );
    }

    let creation = ensure_images().and_then(
        |()| run_podman_creation(app, user)
    );
    match creation {
        Ok(cid) => {
            if let Some(spinner) = spinner {
                spinner.stop_and_persist("✓", "Launching flake");
            }
            Ok((cid, container_cid_file))
        },
        Err(err) => {
            if let Some(spinner) = spinner {
                spinner.stop_and_persist("✗", "Flake launch has failed");
            }
            Err(err)
        },
    }
}

fn ensure_images() -> Result<(), FlakeError> {
    /*!
    Check that the container images of the flake are present in
    the podman storage the flake runs in

    An image which is missing is pulled, as podman would do on
    creation of the instance. If it cannot be pulled either the
    flake cannot run and the missing image is reported together
    with the storage it was looked up in, rather than letting the
    podman calls of the instance creation fail
    !*/
    for image in config().images() {
        if container_image_exists(image)? {
            continue
        }
        if Lookup::is_debug() {
            debug!("Container image {image} not found, pulling it...");
        }
        if let Err(error) = pull(image) {
            return Err(FlakeError::ContainerImageNotFound {
                image: image.to_string(),
                storage: engine::storage_description(usermode()),
                reason: podman_failure_reason(&error)
            })
        }
    }
    Ok(())
}

fn podman_failure_reason(error: &CommandError) -> String {
    /*!
    Provide the reason podman reported for a failed call

    podman reports progress and warnings on stderr followed by
    the error message, the last line is the reason
    !*/
    match &error.base {
        ProcessError::ExecutionError(output) => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if Lookup::is_debug() {
                debug!("{stderr}");
            }
            match stderr.lines().map(str::trim).rfind(|l| ! l.is_empty()) {
                Some(reason) => {
                    reason.trim_start_matches("Error: ").to_string()
                },
                None => format!("{} failed with {}", error.program, output.status)
            }
        },
        ProcessError::IO(io_error) => {
            format!("{} could not be called: {io_error}", error.program)
        }
    }
}

fn run_podman_creation(
    mut app: Command, user: User
) -> Result<String, FlakeError> {
    /*!
    Create and provision container prior start
    !*/
    let RuntimeSection { resume, .. } = config().runtime();
    let output: Output = match app.perform() {
        Ok(output) => {
            output
        }
        Err(error) => {
            if resume {
                // Cleanup potentially left over container instance from an
                // inconsistent state, e.g powerfail
                if Lookup::is_debug() {
                    debug!("Force cleanup container instance...");
                }
                let error_pattern = Regex::new(r"in use by (.*)\.").unwrap();
                if let Some(captures) = error_pattern.captures(
                    &format!("{:?}", error.base)
                ) {
                    let cid = captures.get(1).unwrap().as_str();
                    call_instance("rm_force", cid, "none")?;
                }
                app.perform()?
            } else {
                return Err(FlakeError::CommandError(error))
            }
        }
    };

    let cid = String::from_utf8_lossy(&output.stdout)
        .trim_end_matches('\n').to_owned();

    if config().container.base_container.is_some() {
        if Lookup::is_debug() {
            debug!("Mounting instance for provisioning workload");
        }
        let instance_mount_point = match mount_container(&cid, false) {
            Ok(mount_point) => {
                mount_point
            },
            Err(error) => {
                call_instance("rm", &cid, "none")?;
                return Err(error);
            }
        };

        if Lookup::is_debug() {
            debug!("Provisioning delta container...");
        }
        let layers = config().layers();
        let layers = layers.iter()
            .inspect(|layer| if Lookup::is_debug() {debug!(
                "Adding layer: [{layer}]"
            )}).chain(Some(&config().container.name));

        if Lookup::is_debug() {
            debug!(
                "Adding main app [{}] to layer list",
                config().container.name
            );
        }

        for layer in layers {
            if Lookup::is_debug() {
                debug!("Syncing delta dependencies [{layer}]...");
            }
            let app_mount_point = mount_container(layer, true)?;
            IO::sync_data(
                &format!("{app_mount_point}/"),
                &format!("{instance_mount_point}/"),
                [].to_vec(),
                user
            )?;

            let _ = umount_container(layer, true);
        }

        let _ = umount_container(&cid, false);
    }

    Ok(cid)
}

pub fn start(program_name: &str, cid: &str) -> Result<(), FlakeError> {
    /*!
    Start container with the given container ID
    !*/
    let RuntimeSection { resume, attach, .. } = config().runtime();
    let pilot_options = Lookup::get_pilot_run_options(
        config().pilot_options()
    );
    let is_running = container_running(cid)?;
    let is_created = container_exists(cid)?;
    let mut is_removed = false;

    if is_running {
        if attach {
            // 1. Attach to running container
            call_instance("attach", cid, program_name)?;
        } else {
            // 2. Execute app in running container
            call_instance("exec", cid, program_name)?;
        }
    } else if resume {
        // 3. Startup resume type container and execute app
        call_instance("start", cid, program_name)?;
        call_instance("exec", cid, program_name)?;
    } else {
        // 4. Startup container
        call_instance("start", cid, program_name)?;
        if ! attach || ! is_created {
            call_instance("rm_force", cid, program_name)?;
            is_removed = true
        }
    };

    if pilot_options.contains_key("%remove") && ! is_removed {
        call_instance("rm_force", cid, program_name)?;
    };
    Ok(())
}

pub fn get_target_app_path(program_name: &str) -> String {
    /*!
    setup application command path name

    This is either the program name specified at registration
    time or the configured target application from the flake
    configuration file
    !*/
    config().container.target_app_path.unwrap_or(program_name).to_owned()
}

pub fn call_instance(
    action: &str, cid: &str, program_name: &str
) -> Result<(), FlakeError> {
    /*!
    Call container ID based podman commands
    !*/
    let RuntimeSection { resume, .. } = config().runtime();

    let usermode = usermode();
    let pilot_options = Lookup::get_pilot_run_options(
        config().pilot_options()
    );
    let mut interactive = false;
    if pilot_options.contains_key("%interactive") {
        interactive = true;
    }

    if action == "rm" || action == "rm_force" {
        // A container which could not be deleted is not fatal,
        // the caller is in the process of cleaning up
        if let Err(error) = engine::remove_container(cid, true, usermode) {
            if Lookup::is_debug() {
                debug!("{error}");
            }
        }
        return Ok(())
    }

    let mut call = engine::setup_podman_call(usermode);
    call.arg(action);
    if action == "exec" {
        call.arg("--interactive");
        call.arg("--tty");
    }
    if action == "start" && ! resume {
        call.arg("--attach");
    } else if action == "start" {
        // start detached, we are not interested in the
        // start output in this case
        call.stdout(Stdio::null());
    }
    call.arg(cid);
    if action == "exec" {
        call.arg(
            get_target_app_path(program_name)
        );
        for arg in Lookup::get_run_cmdline(Vec::new(), false) {
            call.arg(arg);
        }
    }
    if Lookup::is_debug() {
        debug!("{:?} {:?}", call.get_program(), call.get_args());
    }
    if interactive || atty::is(Stream::Stdout) {
        call.status()?;
    } else if let Ok(output) = call.output() {
        let _ = io::stdout().write_all(&output.stdout);
        let _ = io::stderr().write_all(&output.stderr);
    }
    Ok(())
}

pub fn mount_container(
    container_name: &str, as_image: bool
) -> Result<String, FlakeError> {
    /*!
    Mount container and return mount point

    The images of the flake are made available in the storage
    by ensure_images() prior the instance is created
    !*/
    // Provisioning is done in the system wide storage, it
    // requires root permissions in any case
    engine::mount_container(container_name, as_image, false)
}

pub fn umount_container(
    mount_point: &str, as_image: bool
) -> Result<(), FlakeError> {
    /*!
    Umount container image
    !*/
    engine::umount_container(mount_point, as_image, false)
}

pub fn usermode() -> bool {
    /*!
    Check if the flake runs in a rootless podman setup

    A flake registered by the calling user uses the podman
    storage of that user
    !*/
    is_usermode()
}

pub fn container_exists(cid: &str) -> Result<bool, FlakeError> {
    /*!
    Check if container exists according to the specified cid
    !*/
    engine::container_exists(cid, usermode())
}

pub fn container_image_exists(name: &str) -> Result<bool, FlakeError> {
    /*!
    Check if container image is present in the podman storage
    the flake runs in

    podman reports a missing image with exit status 1. Any other
    failure means the storage could not be looked up, which is
    reported as error rather than as a missing image
    !*/
    let mut exists = engine::setup_podman_call(usermode());
    exists.arg("image").arg("exists").arg(name);
    if Lookup::is_debug() {
        debug!("{:?} {:?}", exists.get_program(), exists.get_args());
    }
    match exists.perform() {
        Ok(_) => Ok(true),
        Err(CommandError {
            base: ProcessError::ExecutionError(ref output), ..
        }) if output.status.code() == Some(1) => Ok(false),
        Err(error) => Err(FlakeError::ContainerImageLookupFailed {
            image: name.to_string(),
            storage: engine::storage_description(usermode()),
            reason: podman_failure_reason(&error)
        })
    }
}

pub fn container_running(cid: &str) -> Result<bool, FlakeError> {
    /*!
    Check if container with specified cid is running
    !*/
    engine::container_running(cid, usermode())
}

pub fn pull(uri: &str) -> Result<(), CommandError> {
    /*!
    Call podman pull with the provided uri
    !*/
    let mut pull = engine::setup_podman_call(usermode());
    pull.arg("pull").arg(uri);
    if Lookup::is_debug() {
        debug!("{:?} {:?}", pull.get_program(), pull.get_args());
    }
    pull.perform()?;
    Ok(())
}

pub fn gc_cid_file(container_cid_file: &String) -> Result<bool, FlakeError> {
    /*!
    Check if container exists according to the specified
    container_cid_file. Garbage cleanup the container_cid_file
    if no longer present. Return a true value if the container
    exists or the given file is not a CID file(ignored),
    in any other case return false.
    !*/
    if ! container_cid_file
        .ends_with(&format!(".{}", flakes::defaults::PODMAN_ID_EXTENSION))
    {
        return Ok(true);
    }
    IO::no_symlink(container_cid_file)?;
    let cid = fs::read_to_string(container_cid_file)?;

    if container_exists(&cid)? {
        Ok(true)
    } else {
        fs::remove_file(container_cid_file)?;
        Ok(false)
    }
}

pub fn gc(user: User, prune_images: bool) -> Result<(), FlakeError> {
    /*!
    Garbage collect CID files for which no container exists anymore

    With prune_images the images which are not used by a container
    anymore are deleted as well. This affects all images of the
    podman setup the flake runs in, not only the ones of this flake,
    and is therefore only done on request
    !*/
    let mut cid_file_names: Vec<String> = Vec::new();
    let mut cid_file_count: i32 = 0;
    let paths;
    let container_ids_dir = engine::init_cid_dir(user)?;
    match fs::read_dir(&container_ids_dir) {
        Ok(result) => { paths = result },
        Err(error) => {
            return Err(FlakeError::IOError {
                kind: format!("{:?}", error.kind()),
                message: format!("fs::read_dir failed on {}: {}",
                    container_ids_dir, error
                )
            })
        }
    };
    for path in paths {
        cid_file_names.push(format!("{}", path?.path().display()));
        cid_file_count += 1;
    }
    if cid_file_count > defaults::GC_THRESHOLD {
        for container_cid_file in cid_file_names {
            let _ = gc_cid_file(&container_cid_file);
        }
    }
    if prune_images {
        engine::prune(usermode());
    }
    Ok(())
}
