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
use crate::cli::ListFormat;
use crate::{
    app_config, defaults, firecracker, instance, network, output, podman,
    volume
};
use serde::Serialize;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::Path;
use flakes::config::get_flakes_dir;
use flakes::registration;
use flakes::registration::basename;
use flakes::report::report;

pub fn register(
    app: Option<&String>, target: Option<&String>,
    engine: &str, usermode: bool,
) -> bool {
    /*!
    Register container application for specified engine.

    Create an app symlink pointing to the engine launcher.
    !*/
    if app.is_none() {
        report("Invalid argument", "No application specified");
        return false;
    }
    let host_app_path = app.unwrap();
    let target_app_path = target.unwrap_or(host_app_path);
    for path in &[host_app_path, target_app_path] {
        if !path.starts_with('/') {
            report(
                "Invalid path",
                &format!(
                    "Application {path:?} must be specified with an absolute \
                    path"
                )
            );
            return false;
        }
    }
    info!("Registering application: {host_app_path}");

    // host_app_path -> pointing to engine
    let host_app_dir = Path::new(host_app_path)
        .parent().unwrap().to_str().unwrap();
    match fs::create_dir_all(host_app_dir) {
        Ok(dir) => dir,
        Err(error) => {
            report(
                "Creating failed",
                &format!("Failed creating: {}: {}", host_app_dir, error)
            );
            return false;
        }
    };
    match symlink(engine, host_app_path) {
        Ok(link) => link,
        Err(error) => {
            report(
                "Creating failed",
                &format!(
                    "Error while creating symlink \"{} -> {}\": {}",
                    host_app_path, engine, error
                )
            );
            return false;
        }
    }

    // creating default app configuration, a system wide flake
    // also gets an empty drop-in directory below /etc/flakes
    let app_basename = basename(host_app_path);
    for app_config_dir in registration::config_dirs(&app_basename, usermode) {
        match fs::create_dir_all(&app_config_dir) {
            Ok(dir) => dir,
            Err(error) => {
                report(
                    "Creating failed",
                    &format!("Failed creating: {}: {}", app_config_dir, error)
                );
                return false;
            }
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub fn create_container_config(
    container: &str,
    app: Option<&String>,
    target: Option<&String>,
    base: Option<&String>,
    layers: Option<Vec<String>>,
    resume: bool,
    attach: bool,
    usermode: bool,
    opts: Option<Vec<String>>,
    pilot_options: Option<Vec<String>>,
) -> bool {
    /*!
    Create app configuration for the container engine.

    Create an app configuration file as get_flakes_dir()/app.yaml
    containing the required information to launch the
    application inside of the container engine.
    !*/
    if base.is_none() && layers.is_some() {
        report("Invalid argument", "Layer(s) specified without a base");
        return false;
    }
    let host_app_path = app.unwrap();

    let target_app_path = target.unwrap_or(host_app_path);

    let app_config_file = registration::config_file(
        &basename(host_app_path), usermode
    );
    match app_config::AppConfig::save_container(
        Path::new(&app_config_file),
        container,
        target_app_path,
        host_app_path,
        base,
        layers,
        resume,
        attach,
        opts,
        pilot_options,
    ) {
        Ok(_) => true,
        Err(error) => {
            report(
                "Creating failed",
                &format!(
                    "Failed to create AppConfig {app_config_file}: {error}"
                )
            );
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn create_vm_config(
    vm: &String,
    app: Option<&String>,
    target: Option<&String>,
    overlay_size: Option<&String>,
    resume: bool,
    force_vsock: bool,
    user: Option<&String>,
    pilot_options: Option<Vec<String>>,
    usermode: bool,
) -> bool {
    /*!
    Create app configuration for the firecracker engine.

    Create an app configuration file as get_flakes_dir()/app.yaml
    containing the required information to launch the
    application inside of the firecracker engine.
    !*/
    let host_app_path = app.unwrap();
    let target_app_path = target.unwrap_or(host_app_path);
    let app_config_file = registration::config_file(
        &basename(host_app_path), usermode
    );
    match app_config::AppConfig::save_vm(
        Path::new(&app_config_file),
        vm,
        target_app_path,
        host_app_path,
        overlay_size,
        resume,
        force_vsock,
        user,
        pilot_options,
        usermode,
    ) {
        Ok(_) => true,
        Err(error) => {
            report(
                "Creating failed",
                &format!(
                    "Failed to create AppConfig {app_config_file}: {error}"
                )
            );
            false
        }
    }
}

pub fn create_sandbox_config(
    rootfs: &str,
    app: Option<&String>,
    target: Option<&String>,
    opts: Option<Vec<String>>,
    no_opts: Option<Vec<String>>,
    pilot_options: Option<Vec<String>>,
    usermode: bool,
) -> bool {
    /*!
    Create app configuration for the bubblewrap engine.

    Create an app configuration file as get_flakes_dir()/app.yaml
    containing the required information to launch the
    application inside of a bubblewrap sandbox.
    !*/
    if ! rootfs.starts_with('/') {
        report(
            "Invalid path",
            &format!(
                "Rootfs {rootfs:?} must be specified with an absolute path"
            )
        );
        return false;
    }
    if ! Path::new(rootfs).is_dir() {
        // The rootfs is expected to exist at call time of the
        // application. Registering it ahead of its creation is
        // allowed but most probably a typo
        warn!("Rootfs {rootfs} does not exist or is not a directory");
    }
    let host_app_path = app.unwrap();
    let target_app_path = target.unwrap_or(host_app_path);
    let app_config_file = registration::config_file(
        &basename(host_app_path), usermode
    );
    match app_config::AppConfig::save_sandbox(
        Path::new(&app_config_file),
        rootfs,
        target_app_path,
        host_app_path,
        opts,
        no_opts,
        pilot_options,
    ) {
        Ok(_) => true,
        Err(error) => {
            report(
                "Creating failed",
                &format!(
                    "Failed to create AppConfig {app_config_file}: {error}"
                )
            );
            false
        }
    }
}

pub fn remove(
    app: &str, engine: &str, usermode: bool, silent: bool, force: bool
) -> bool {
    /*!
    Delete application link and config files
    !*/
    if !app.starts_with('/') {
        if !silent {
            report(
                "Invalid path",
                &format!(
                    "Application {app:?} must be specified with an absolute \
                    path"
                )
            );
        };
        return false
    }
    if !silent {
        info!("Removing application: {app}");
    }

    // sanity checks
    let app_basename = basename(app);
    let config_file = registration::config_file(&app_basename, usermode);
    let app_config_dir = registration::config_dir(&app_basename, usermode);
    let config_file_exists = Path::new(&config_file).exists();
    let app_config_dir_exists = Path::new(&app_config_dir).exists();
    let app_exists = Path::new(&app).exists();
    if ! force {
        if ! config_file_exists {
            if !silent {
                report(
                    "Not found",
                    &format!(
                        "No app config file found: {config_file}, consider \
                        --force"
                    )
                );
            }
            return false
        }
        if ! app_config_dir_exists {
            if !silent {
                report(
                    "Not found",
                    &format!(
                        "No app directory found: {app_config_dir}, consider \
                        --force"
                    )
                );
            }
            return false
        }
    }

    if force {
        if app_exists {
            match fs::remove_file(app) {
                Ok(_) => {}
                Err(error) => {
                    if !silent {
                        report(
                            "Removing failed",
                            &format!("Error removing: {app}: {error}")
                        );
                    };
                    return false
                }
            }
        }
    } else {
        // remove pilot link if valid
        match fs::read_link(app) {
            Ok(link_name) => {
                if link_name.into_os_string() == engine {
                    match fs::remove_file(app) {
                        Ok(_) => {}
                        Err(error) => {
                            if !silent {
                                report(
                                    "Removing failed",
                                    &format!(
                                        "Error removing pilot link: {app}: \
                                        {error}"
                                    )
                                );
                            };
                            return false
                        }
                    }
                } else {
                    if !silent {
                        report(
                            "Invalid registration",
                            &format!("Symlink not pointing to {engine}: {app}")
                        );
                    };
                    return false
                }
            }
            Err(error) => {
                if !silent {
                    report(
                        "Reading failed",
                        &format!("Failed to read as symlink: {app}: {error}")
                    );
                };
                return false
            }
        }
    }
    // remove config file and config directory
    if config_file_exists {
        match fs::remove_file(&config_file) {
            Ok(_) => {}
            Err(error) => {
                if !silent {
                    report(
                        "Removing failed",
                        &format!(
                            "Error removing config file: {config_file}: \
                            {error}"
                        )
                    )
                };
                return false
            }
        }
    }
    // a system wide flake also owns the drop-in directory below
    // /etc/flakes if there is one
    for app_config_dir in registration::config_dirs(&app_basename, usermode) {
        if ! Path::new(&app_config_dir).exists() {
            continue
        }
        match fs::remove_dir_all(&app_config_dir) {
            Ok(_) => {}
            Err(error) => {
                if !silent {
                    report(
                        "Removing failed",
                        &format!(
                            "Error removing config directory: \
                            {app_config_dir}: {error}"
                        )
                    );
                    return false
                }
            }
        }
    }
    true
}

// FlakeRegistration is a registered flake application as it
// is addressed by the remove command
pub struct FlakeRegistration {
    /// Name of the flake, the basename of the application on
    /// the host and the name the instances of the flake are
    /// named after
    pub name: String,
    /// Path of the application on the host
    pub host_app_path: String
}

pub fn image_flakes(
    image: &str, engine: &str, usermode: bool
) -> Vec<FlakeRegistration> {
    /*!
    Provide the flake applications which are registered with the
    given container or VM image
    !*/
    let mut registrations: Vec<FlakeRegistration> = Vec::new();
    for app_name in app_names(usermode) {
        let config_file = registration::config_file(&app_name, usermode);
        let app_conf = match app_config::AppConfig::init_from_file(
            Path::new(&config_file)
        ) {
            Ok(app_conf) => app_conf,
            Err(error) => {
                report(
                    "Invalid data ignored",
                    &format!(
                        "Ignoring error on load or parse flake config \
                        {config_file}: {error}"
                    )
                );
                continue
            }
        };
        let host_app_path = if engine == defaults::PODMAN_ENGINE {
            app_conf.container
                .filter(|container_conf| container_conf.name == image)
                .map(|container_conf| container_conf.host_app_path)
        } else {
            app_conf.vm
                .filter(|vm_conf| vm_conf.name == image)
                .map(|vm_conf| vm_conf.host_app_path)
        };
        if let Some(host_app_path) = host_app_path {
            registrations.push(
                FlakeRegistration {
                    name: basename(&host_app_path), host_app_path
                }
            )
        }
    }
    registrations
}

pub fn remove_allowed(
    app: Option<&String>, image: Option<&String>, engine: &str,
    usermode: bool
) -> bool {
    /*!
    Check if the registration(s) addressed by a remove call
    may be deleted

    A registration which is still in use has to be kept. This is
    the case if one of its instances is still running, the
    instance would stay behind without the configuration it was
    created from. For a VM registration the same applies to the
    TAP devices of the host network setup. They belong to the
    network configuration of the flake and have to be deleted
    with 'flake-ctl firecracker network remove' first
    !*/
    let registrations = match (app, image) {
        (Some(app), _) => vec![
            FlakeRegistration {
                name: basename(app), host_app_path: app.to_string()
            }
        ],
        (None, Some(image)) => image_flakes(image, engine, usermode),
        // Nothing is addressed, there is nothing to protect
        (None, None) => return true
    };
    let mut allowed = true;

    // instances which are still running
    let flakes: Vec<String> = registrations.iter()
        .map(|registration| registration.name.to_string()).collect();
    let running = instance::running_instances(engine, &flakes, usermode);
    if ! running.is_empty() {
        let mut message = String::from(
            "The following instance(s) are still running:"
        );
        for running_instance in &running {
            message.push_str(&format!(
                "\n  {} of user {}",
                running_instance.name, running_instance.user
            ));
        }
        message.push_str("\nPlease stop them before removing the registration");
        report("Instances still running", &message);
        allowed = false
    }

    // TAP devices of the host network setup
    if engine == defaults::FIRECRACKER_ENGINE {
        for registration in &registrations {
            let active_taps = network::get_active_taps(
                &registration.host_app_path, usermode
            );
            if active_taps.is_empty() {
                continue
            }
            let mut message = format!(
                "TAP device(s) of {} are still active:",
                registration.host_app_path
            );
            for active_tap in &active_taps {
                message.push_str(&format!(
                    "\n  {}, delete it with '{}'",
                    active_tap.name,
                    network::get_remove_command(
                        &registration.host_app_path,
                        active_tap.instance.as_deref(),
                        active_tap.uid
                    )
                ));
            }
            report("TAP devices still active", &message);
            allowed = false
        }
    }
    allowed
}

pub fn app_names(usermode: bool) -> Vec<String> {
    /*!
    Read all flake config files

    The name of a flake is the name of its config file without
    the .yaml extension. It may contain dots itself, e.g a flake
    registered for the application python3.11
    !*/
    let mut flakes: Vec<String> = Vec::new();
    for config_file in registration::config_files(usermode) {
        match config_file.file_stem().and_then(|stem| stem.to_str()) {
            Some(value) if ! value.is_empty() => {
                flakes.push(value.to_string())
            },
            _ => report(
                "Invalid data ignored",
                &format!(
                    "Ignoring invalid config_file: {}",
                    config_file.display()
                )
            ),
        }
    }
    flakes
}

pub fn app_details(
    app: &str, usermode: bool
) -> Result<app_config::AppConfig, String> {
    /*!
    Read app config for given app base name
    !*/
    let config_file = registration::config_file(app, usermode);
    app_config::AppConfig::init_from_file(Path::new(&config_file))
        .map_err(|error| {
            format!("Failed reading app config file: {config_file}: {error:?}")
        })
}

// FlakeInfo represents one registered flake application
// as it is presented by the list command
#[derive(Debug, Serialize)]
pub struct FlakeInfo {
    pub name: String,
    pub engine: Option<String>,
    pub target: Option<String>,
    pub host_app_path: Option<String>,
    pub config: String,
    /// The @NAME instance selectors of the flake which belong to
    /// the calling user, see instance::instance_selectors(). The
    /// instance of the application itself has no selector and is
    /// not part of the list. Each selector provides the flags of
    /// its instance
    pub instances: Vec<instance::InstanceSelector>,
    /// The instance of the application itself, named after the
    /// flake, with its flags, see
    /// instance::flake_instances(). None if the flake configuration
    /// cannot be read
    pub app_instance: Option<instance::InstanceSelector>,
    /// The flake has volumes configured, see vm_features()
    pub has_volumes: Option<bool>,
    /// The flake has a storage volume configured, see vm_features()
    pub has_storage: Option<bool>,
    /// The flake has a network configured, see vm_features()
    pub has_network: Option<bool>,
}

// VmFeatures are the setups a VM flake can be configured with
// besides its image
#[derive(Debug, Default, PartialEq)]
struct VmFeatures {
    volumes: bool,
    storage: bool,
    network: bool,
}

fn vm_features(vm_conf: Option<&app_config::AppFireCracker>) -> VmFeatures {
    /*!
    Read the volumes, storage and network setup of the given VM
    flake configuration

    A flake has a setup if the application itself or any of its
    @NAME instances has it. The volumes and the network are read
    from the kernel commandline of the application and of each
    instance which has a section in the flake configuration, the
    same way the pilot merges them. A storage volume is configured
    by the overlay_size and applies to all instances. Flakes of
    other engines have none of these setups
    !*/
    let engine_section = vm_conf
        .and_then(|vm_conf| vm_conf.runtime.as_ref())
        .and_then(|runtime| runtime.firecracker.as_ref());
    let Some(engine_section) = engine_section else {
        return VmFeatures::default()
    };
    let mut features = VmFeatures {
        storage: engine_section.overlay_size.is_some(),
        ..Default::default()
    };
    let instances = engine_section.instance.iter()
        .flat_map(|instances| instances.keys().map(|key| Some(key.as_str())));
    for instance in std::iter::once(None).chain(instances) {
        let boot_args = network::get_effective_boot_args(
            engine_section, instance
        );
        features.volumes |= ! volume::get_volume_info(&boot_args).is_empty();
        features.network |= network::has_network_setup(&boot_args);
    }
    features
}

pub fn app_list(usermode: bool) -> Vec<FlakeInfo> {
    /*!
    Read the details of all registered flakes
    !*/
    let mut flakes: Vec<FlakeInfo> = Vec::new();
    let mut app_names = app_names(usermode);
    app_names.sort();
    for app in app_names {
        let config = registration::config_file(&app, usermode);
        let details = app_details(&app, usermode);
        let mut flake = FlakeInfo {
            name: app, engine: None, target: None,
            host_app_path: None, config, instances: Vec::new(),
            app_instance: None,
            has_volumes: None, has_storage: None, has_network: None
        };
        // A flake whose config cannot be read is still listed,
        // with the values from its config left empty
        let details = match details {
            Ok(details) => details,
            Err(error) => {
                report("Invalid registration", &error.to_string());
                flakes.push(flake);
                continue
            }
        };
        if let Some(ref container_conf) = details.container {
            flake.engine = Some(defaults::PODMAN_ENGINE.to_string());
            flake.target = Some(container_conf.target_app_path.to_string());
            flake.host_app_path = Some(
                container_conf.host_app_path.to_string()
            );
        } else if let Some(ref vm_conf) = details.vm {
            flake.engine = Some(defaults::FIRECRACKER_ENGINE.to_string());
            flake.target = Some(vm_conf.target_app_path.to_string());
            flake.host_app_path = Some(
                vm_conf.host_app_path.to_string()
            );
        } else if let Some(ref sandbox_conf) = details.sandbox {
            flake.engine = Some(defaults::BUBBLEWRAP_ENGINE.to_string());
            flake.target = Some(sandbox_conf.target_app_path.to_string());
            flake.host_app_path = Some(
                sandbox_conf.host_app_path.to_string()
            );
        }
        let instances = instance::flake_instances(
            &flake.name, &details, usermode
        );
        flake.app_instance = Some(instances.app);
        flake.instances = instances.selectors.into_values().collect();
        let features = vm_features(details.vm.as_ref());
        flake.has_volumes = Some(features.volumes);
        flake.has_storage = Some(features.storage);
        flake.has_network = Some(features.network);
        flakes.push(flake);
    }
    flakes
}

pub fn list(usermode: bool, format: ListFormat) {
    /*!
    Print all registered flakes in the requested output format
    !*/
    let flakes = app_list(usermode);
    match format {
        ListFormat::Table => list_as_table(&flakes, usermode),
        ListFormat::Tree => list_as_tree(&flakes, usermode),
        ListFormat::Json => output::print_json(&flakes),
        ListFormat::Csv => list_as_csv(&flakes),
    }
}

fn list_as_table(flakes: &[FlakeInfo], usermode: bool) {
    /*!
    Print flakes as human readable table with a headline
    !*/
    println!(
        "Flake applications registered in {}", get_flakes_dir(usermode)
    );
    println!();
    if flakes.is_empty() {
        println!("No application(s) registered");
        return;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for flake in flakes {
        rows.push(vec![
            flake.name.to_string(),
            output::column_value(flake.engine.as_ref()),
            output::column_value(flake.target.as_ref()),
            output::column_value(flake.host_app_path.as_ref()),
            flake.config.to_string(),
            instance_list(flake, defaults::FLAKE_LIST_NO_VALUE),
            setup_list(flake, defaults::FLAKE_LIST_NO_VALUE),
        ]);
    }
    output::print_table(&defaults::FLAKE_LIST_COLUMNS, &rows);
    if flakes.iter().any(|flake| ! all_instances(flake).is_empty()) {
        println!();
        println!("{}", selector_legend());
    }
}

fn selector_legend() -> String {
    /*!
    Explanation of the markers the @NAME instance selectors are
    shown with in the table format
    !*/
    let markers: Vec<String> = defaults::FLAKE_INSTANCE_FLAGS.iter()
        .map(|(marker, name)| format!("{marker}={name}"))
        .collect();
    format!("INSTANCES: {}", markers.join(", "))
}

fn setup(flake: &FlakeInfo) -> Vec<&'static str> {
    /*!
    Names of the setups the flake is configured with
    !*/
    [
        (flake.has_volumes, "volumes"),
        (flake.has_storage, "storage"),
        (flake.has_network, "network"),
    ].iter()
        .filter(|(flag, _)| *flag == Some(true))
        .map(|(_, name)| *name)
        .collect()
}

fn setup_list(flake: &FlakeInfo, no_value: &str) -> String {
    /*!
    Table representation of the setups of a flake, a comma
    separated list. A flake without setups, or whose setups
    cannot be read from the flake config, is represented by
    the given no_value
    !*/
    let setup = setup(flake);
    if setup.is_empty() {
        return no_value.to_string()
    }
    setup.join(",")
}

fn list_as_tree(flakes: &[FlakeInfo], usermode: bool) {
    /*!
    Print flakes as human readable trees with a headline, one
    tree per flake
    !*/
    println!(
        "Flake applications registered in {}", get_flakes_dir(usermode)
    );
    println!();
    if flakes.is_empty() {
        println!("No application(s) registered");
        return;
    }
    let trees: Vec<output::TreeNode> = flakes.iter().map(flake_tree).collect();
    output::print_tree(&trees);
}

fn flake_tree(flake: &FlakeInfo) -> output::TreeNode {
    /*!
    Tree representation of a flake

    The root is the name of the flake and its engine. Below it
    are the paths of the application, the flake configuration,
    the setups the flake is configured with and the @NAME
    instance selectors of the calling user. The application is
    shown by its path on the host, followed by its path on the
    engine if that is a different one. Setups which are not
    configured and values which cannot be read from the flake
    configuration are left out. A flake whose configuration
    cannot be read has no engine, this is noted at its config
    !*/
    let label = match &flake.engine {
        Some(engine) => format!(
            "{} ({engine})", output::paint(output::Style::Bold, &flake.name)
        ),
        None => output::paint(output::Style::Bold, &flake.name)
    };
    let app = flake.host_app_path.as_ref().map(
        |host_app_path| match &flake.target {
            Some(target) if target != host_app_path => {
                format!("{host_app_path} -> {target}")
            },
            _ => host_app_path.to_string()
        }
    );
    let config = if flake.engine.is_some() {
        flake.config.to_string()
    } else {
        format!(
            "{} {}", flake.config,
            output::paint(output::Style::Red, "(cannot be read)")
        )
    };
    let setup = setup(flake);
    let setup = (! setup.is_empty()).then(|| setup.join(", "));
    let mut children = output::fields(&[
        ("app", app), ("config", Some(config)), ("setup", setup)
    ]);
    let instances = all_instances(flake);
    if ! instances.is_empty() {
        children.push(output::TreeNode::with_children(
            "instances",
            instances.iter()
                .map(|instance| output::TreeNode::new(&instance.described()))
                .collect()
        ));
    }
    output::TreeNode::with_children(&label, children)
}

fn list_as_csv(flakes: &[FlakeInfo]) {
    /*!
    Print flakes as comma separated values, machine readable.
    Values which could not be read from the flake config are
    printed as empty fields
    !*/
    let mut rows: Vec<Vec<String>> = Vec::new();
    for flake in flakes {
        rows.push(vec![
            flake.name.to_string(),
            flake.engine.as_deref().unwrap_or_default().to_string(),
            flake.target.as_deref().unwrap_or_default().to_string(),
            flake.host_app_path.as_deref().unwrap_or_default().to_string(),
            flake.config.to_string(),
            instance_list(flake, ""),
            flag_value(flake.has_volumes, ""),
            flag_value(flake.has_storage, ""),
            flag_value(flake.has_network, ""),
        ]);
    }
    output::print_csv(&rows);
}

fn flag_value(flag: Option<bool>, no_value: &str) -> String {
    /*!
    Table and csv representation of a flag of a flake, true or
    false. A flag which could not be read from the flake config
    is represented by the given no_value
    !*/
    match flag {
        Some(flag) => flag.to_string(),
        None => no_value.to_string()
    }
}

fn all_instances(flake: &FlakeInfo) -> Vec<&instance::InstanceSelector> {
    /*!
    The instances of a flake as the list command shows them: the
    instance of the application itself followed by its @NAME
    instance selectors
    !*/
    flake.app_instance.iter().chain(flake.instances.iter()).collect()
}

fn instance_list(flake: &FlakeInfo, no_value: &str) -> String {
    /*!
    Table and csv representation of the instances of a flake,
    a comma separated list of the application itself and its
    selectors with the markers of their flags, see selector_legend(),
    e.g myapp(RNS),@one(N),@two(-). A flake whose
    instances cannot be read is represented by the given no_value
    !*/
    let instances = all_instances(flake);
    if instances.is_empty() {
        return no_value.to_string()
    }
    instances.iter()
        .map(|instance| instance.marked())
        .collect::<Vec<String>>()
        .join(",")
}

pub fn purge(app: &str, engine: &str, usermode: bool) -> bool {
    /*!
    Iterate over all yaml config files and delete all app
    registrations and its connected resources for the specified app
    !*/
    if engine == defaults::PODMAN_PILOT {
        podman::purge_container(app, usermode)
    }
    if engine == defaults::FIRECRACKER_PILOT {
        return firecracker::purge_vm(app, usermode)
    }
    true
}

pub fn init(app: Option<&String>, usermode: bool) -> bool {
    /*!
    Create required directory structure.

    Symlink references to apps will be stored in get_flakes_dir()
    The init method makes sure to create this directory unless it
    already exists.
    !*/
    let mut status = true;
    if let Some(path) = app {
        if Path::new(&app.unwrap()).exists() {
            report(
                "Already exists",
                &format!("App path {path} already exists")
            );
            return false;
        }
    }
    let mut flake_dir = String::new();
    match fs::read_link(get_flakes_dir(usermode)) {
        Ok(target) => {
            flake_dir.push_str(&target.into_os_string().into_string().unwrap());
        }
        Err(_) => {
            flake_dir.push_str(&get_flakes_dir(usermode));
        }
    }
    fs::create_dir_all(flake_dir).unwrap_or_else(|why| {
        report(
            "Creating failed",
            &format!("Failed creating {}: {}", get_flakes_dir(usermode), why)
        );
        status = false
    });
    status
}

#[cfg(test)]
mod tests {
    use std::fs;
    use tempfile::tempdir;

    use crate::app_config::AppConfig;

    use crate::output::TreeNode;

    use crate::instance::InstanceSelector;

    use super::{
        flag_value, flake_tree, instance_list, selector_legend, setup_list,
        vm_features, FlakeInfo, VmFeatures
    };

    fn flake_info(engine: Option<&str>) -> FlakeInfo {
        FlakeInfo {
            name: "myapp".to_string(),
            engine: engine.map(|engine| engine.to_string()),
            target: engine.map(|_| "/usr/bin/myapp".to_string()),
            host_app_path: engine.map(|_| "/usr/bin/myapp".to_string()),
            config: "/flakes/myapp.yaml".to_string(),
            instances: Vec::new(),
            app_instance: engine.map(|_| InstanceSelector::new("myapp")),
            has_volumes: engine.map(|_| false),
            has_storage: engine.map(|_| false),
            has_network: engine.map(|_| false),
        }
    }

    #[test]
    fn test_setup_list() {
        // config cannot be read
        assert_eq!(setup_list(&flake_info(None), "-"), "-");
        // nothing configured
        assert_eq!(setup_list(&flake_info(Some("podman")), "-"), "-");
        let mut flake = flake_info(Some("firecracker"));
        flake.has_volumes = Some(true);
        flake.has_network = Some(true);
        assert_eq!(setup_list(&flake, "-"), "volumes,network");
        flake.has_storage = Some(true);
        assert_eq!(setup_list(&flake, "-"), "volumes,storage,network");
    }

    #[test]
    fn test_instance_list() {
        // config cannot be read
        assert_eq!(instance_list(&flake_info(None), "-"), "-");
        // the application itself is always listed, also without
        // any flag
        let mut flake = flake_info(Some("firecracker"));
        assert_eq!(instance_list(&flake, "-"), "myapp(-)");
        // the application itself is followed by its selectors
        flake.app_instance = Some(InstanceSelector {
            running: true, network: true, storage: true,
            ..InstanceSelector::new("myapp")
        });
        flake.instances = vec![
            InstanceSelector {
                running: true, ..InstanceSelector::new("@one")
            },
            InstanceSelector {
                network: true, storage: true,
                ..InstanceSelector::new("@two")
            },
            InstanceSelector {
                running: true, network: true, volumes: true,
                ..InstanceSelector::new("@three")
            },
            InstanceSelector::new("@four"),
        ];
        assert_eq!(
            instance_list(&flake, "-"),
            "myapp(RNS),@one(R),@two(NS),@three(RNV),@four(-)"
        );
        assert_eq!(
            selector_legend(),
            "INSTANCES: R=running, N=network, S=storage, V=volumes"
        );
    }

    #[test]
    fn test_flake_tree() {
        // flake without setups and instances
        assert_eq!(
            flake_tree(&flake_info(Some("podman"))),
            TreeNode::with_children("myapp (podman)", vec![
                TreeNode::new("app:    /usr/bin/myapp"),
                TreeNode::new("config: /flakes/myapp.yaml"),
                TreeNode::with_children("instances", vec![
                    TreeNode::new("myapp (-)")
                ]),
            ])
        );
        // flake with setups, instances and a different engine path
        let mut flake = flake_info(Some("firecracker"));
        flake.target = Some("/usr/bin/app".to_string());
        flake.has_volumes = Some(true);
        flake.has_network = Some(true);
        flake.instances = vec![
            InstanceSelector {
                running: true, network: true, ..InstanceSelector::new("@one")
            },
            InstanceSelector {
                storage: true, ..InstanceSelector::new("@two")
            },
        ];
        assert_eq!(
            flake_tree(&flake),
            TreeNode::with_children("myapp (firecracker)", vec![
                TreeNode::new("app:    /usr/bin/myapp -> /usr/bin/app"),
                TreeNode::new("config: /flakes/myapp.yaml"),
                TreeNode::new("setup:  volumes, network"),
                TreeNode::with_children("instances", vec![
                    TreeNode::new("myapp (-)"),
                    TreeNode::new("@one (running, network)"),
                    TreeNode::new("@two (storage)")
                ]),
            ])
        );
        // flake whose config cannot be read
        assert_eq!(
            flake_tree(&flake_info(None)),
            TreeNode::with_children("myapp", vec![
                TreeNode::new("config: /flakes/myapp.yaml (cannot be read)"),
            ])
        );
    }

    fn features(engine_section: &str) -> VmFeatures {
        let tmp = tempdir().unwrap();
        let config_file = tmp.path().join("myapp.yaml");
        fs::write(&config_file, format!(
            "vm:\n  name: myapp\n  target_app_path: /usr/bin/myapp\n  \
            host_app_path: /usr/bin/myapp\n  runtime:\n    \
            firecracker:\n{engine_section}"
        )).unwrap();
        let app_conf = AppConfig::init_from_file(&config_file).unwrap();
        vm_features(app_conf.vm.as_ref())
    }

    #[test]
    fn test_vm_features() {
        // no engine section, e.g a podman flake
        assert_eq!(vm_features(None), VmFeatures::default());
        // nothing configured
        assert_eq!(
            features("      boot_args:\n        - console=ttyS0\n"),
            VmFeatures::default()
        );
        // setup of the application itself
        assert_eq!(
            features(
                "      overlay_size: 10GiB\n      boot_args:\n        \
                - ip=10.0.0.2::10.0.0.1:255.255.255.0::eth0:off\n        \
                - nfs=10.0.0.1:/home:/mnt\n"
            ),
            VmFeatures { volumes: true, storage: true, network: true }
        );
        // a switched off network is no network
        assert_eq!(
            features("      boot_args:\n        - ip=off\n"),
            VmFeatures::default()
        );
        // setup of an instance only
        assert_eq!(
            features(
                "      instance:\n        '@one':\n          boot_args:\n            \
                - ip=10.0.0.2::10.0.0.1:255.255.255.0::eth0:off\n        \
                two:\n          boot_args:\n            \
                - nfs=10.0.0.1:/home:/mnt\n"
            ),
            VmFeatures { volumes: true, storage: false, network: true }
        );
    }

    #[test]
    fn test_flag_value() {
        assert_eq!(flag_value(Some(true), "-"), "true");
        assert_eq!(flag_value(Some(false), "-"), "false");
        assert_eq!(flag_value(None, "-"), "-");
        assert_eq!(flag_value(None, ""), "");
    }
}
