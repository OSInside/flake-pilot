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
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use crate::defaults;
use crate::app;
use crate::app_config;
use crate::network;
use crate::oci;
use flakes::io::IO;
use flakes::lookup::Lookup;
use flakes::podman as engine;
use flakes::report::{report, report_error};

pub fn pull(uri: &String, usermode: bool, use_addon_store: bool) -> i32 {
    /*!
    Call podman pull and prune with the provided uri

    With use_addon_store the image is stored in the additional
    image store of the system wide setup, see store_call
    !*/
    info!("Fetching from registry...");
    info!("podman pull {uri}");
    let mut call = store_call(usermode, use_addon_store);
    call.arg("pull")
        .arg(uri);
    let status = match call.status() {
        Ok(status) => {
            if status.success() {
                status
            } else {
                call.status().unwrap()
            }
        }
        Err(_) => {
            call.status().unwrap()
        }
    };
    let status_code = status.code().unwrap();
    if ! status.success() {
        report("Podman failed", "podman failed, see its error messages above");
    } else {
        prune(usermode, use_addon_store);
    }
    status_code
}

pub fn load(oci: &String, usermode: bool, use_addon_store: bool) -> i32 {
    /*!
    Call podman load with the provided oci tar file

    With use_addon_store the image is stored in the additional
    image store of the system wide setup, see store_call
    !*/
    info!("Loading OCI image...");
    if ! Path::new(oci).is_file() {
        report("Not found", &format!("OCI archive '{oci}' not found"));
        return 1
    }
    info!("podman load -i {oci}");
    let mut call = store_call(usermode, use_addon_store);
    call.arg("load")
        .arg("-i")
        .arg(oci);
    let status = match call.status() {
        Ok(status) => {
            if status.success() {
                status
            } else {
                call.status().unwrap()
            }
        }
        Err(_) => {
            call.status().unwrap()
        }
    };

    let status_code = status.code().unwrap();
    if ! status.success() {
        report("Podman failed", "podman failed, see its error messages above");
    } else {
        prune(usermode, use_addon_store);
    }
    status_code
}

fn store_call(usermode: bool, use_addon_store: bool) -> Command {
    /*!
    Create the podman call for a command which stores an image

    With use_addon_store the image is stored in the additional
    image store of the system wide setup instead of its graphroot.
    The add-on store is read-only for all other podman calls, the
    containers of the flakes are still created in the graphroot
    !*/
    if use_addon_store {
        info!("Storing in add-on store {}", defaults::PODMAN_ADDON_STORE);
        engine::setup_podman_addon_store_call()
    } else {
        engine::setup_podman_call(usermode)
    }
}

fn prune(usermode: bool, use_addon_store: bool) {
    /*!
    Prune old images after an image was stored

    The add-on store is not pruned. A podman call operating on it
    does not know the containers in the graphroot, it would delete
    an old image a container of a flake was created from
    !*/
    if use_addon_store {
        return
    }
    info!("podman prune");
    engine::prune(usermode);
}

pub fn export(
    container: &str, directory: &str, force: bool, usermode: bool
) -> bool {
    /*!
    Export the file system of the given container to a directory
    !*/
    export_to_directory(directory, force, || {
        info!("Exporting container {container} to {directory}...");
        export_container(container, directory, usermode)
    })
}

pub fn export_oci(oci_archive: &str, directory: &str, force: bool) -> bool {
    /*!
    Export the file system of the image in the given OCI tarball
    to a directory. The local podman registry is not used
    !*/
    if ! Path::new(oci_archive).is_file() {
        report("Not found", &format!("OCI archive '{oci_archive}' not found"));
        return false
    }
    export_to_directory(directory, force, || {
        info!("Unpacking OCI archive {oci_archive} to {directory}...");
        oci::unpack(oci_archive, directory)
    })
}

fn export_to_directory(
    directory: &str, force: bool, export: impl FnOnce() -> bool
) -> bool {
    /*!
    Run the given export into directory

    An existing directory is taken as an export which was done
    before and is left untouched. Only with force the export
    is done again, in this case the file system is unpacked
    on top of the contents of that directory
    !*/
    let directory_exists = Path::new(directory).exists();
    if directory_exists && ! force {
        report(
            "Already exists",
            &format!("Directory '{directory}' already exists")
        );
        return false
    }
    if ! directory_exists {
        info!("Creating {directory}");
        if let Err(error) = fs::create_dir_all(directory) {
            report(
                "Creating failed",
                &format!("Failed to create {directory}: {error}")
            );
            return false
        }
    }
    let exported = export();
    if ! exported && ! directory_exists {
        // A directory created for an export which failed must not
        // stay behind. It would let the next call believe the
        // container was exported already
        if let Err(error) = fs::remove_dir_all(directory) {
            report(
                "Removing failed",
                &format!("Failed to delete {directory}: {error}")
            );
        }
    }
    exported
}

fn export_container(
    container: &str, directory: &str, usermode: bool
) -> bool {
    /*!
    Create a container instance, unpack its file system into
    the given directory and delete the instance afterwards
    !*/
    let instance = format!(
        "{}{}", defaults::PODMAN_EXPORT_NAME_PREFIX, std::process::id()
    );
    if ! create_instance(container, &instance, usermode) {
        return false
    }
    let unpacked = unpack_instance(&instance, directory, usermode);
    // The instance only exists to provide the file system of the
    // container to the export and is deleted in any case
    if let Err(error) = engine::remove_container(&instance, false, usermode) {
        report(
            "Removing failed",
            &format!("Failed to delete container instance {instance}: {error}")
        );
    }
    unpacked
}

fn create_instance(container: &str, instance: &str, usermode: bool) -> bool {
    /*!
    Create the container instance the export reads from

    The instance is not started, it only provides the file
    system of the container
    !*/
    info!("podman create --name {instance} {container}");
    let mut call = engine::setup_podman_call(usermode);
    call.arg("create")
        .arg("--name")
        .arg(instance)
        .arg(container)
        .stdout(Stdio::null());
    match call.status() {
        Ok(status) => {
            if ! status.success() {
                report(
                    "Podman failed",
                    "podman failed, see its error messages above"
                );
                return false
            }
            true
        },
        Err(error) => {
            report(
                "Command failed",
                &format!("Failed to execute podman create: {error}")
            );
            false
        }
    }
}

fn unpack_instance(instance: &str, directory: &str, usermode: bool) -> bool {
    /*!
    Unpack the file system of the given container instance
    into directory

    'podman export' provides the file system as a tar stream
    which is read by tar unpacking it into the directory
    !*/
    let tool = defaults::TAR_TOOL;
    info!("podman export {instance} | {tool} -x -C {directory}");
    let mut call = engine::setup_podman_call(usermode);
    call.arg("export")
        .arg(instance)
        .stdout(Stdio::piped());
    let mut export = match call.spawn() {
        Ok(export) => export,
        Err(error) => {
            report(
                "Command failed",
                &format!("Failed to execute podman export: {error}")
            );
            return false
        }
    };
    // The stream of the export is handed over to tar. Without it
    // there is nothing to unpack
    let export_stream = match export.stdout.take() {
        Some(export_stream) => export_stream,
        None => {
            report(
                "Reading failed",
                "Failed to read the output of podman export"
            );
            let _ = export.wait();
            return false
        }
    };
    let mut unpack = Command::new(tool);
    unpack.arg("-x")
        .arg("-C")
        .arg(directory)
        .stdin(Stdio::from(export_stream));
    let unpack_status = match unpack.status() {
        Ok(unpack_status) => unpack_status,
        Err(error) => {
            report(
                "Command failed",
                &format!("Failed to execute {tool}: {error}")
            );
            // The export writes into a pipe nobody reads anymore,
            // this lets it terminate
            let _ = export.wait();
            return false
        }
    };
    let export_status = match export.wait() {
        Ok(export_status) => export_status,
        Err(error) => {
            report(
                "Command failed",
                &format!("Failed to wait for podman export: {error}")
            );
            return false
        }
    };
    if ! export_status.success() {
        report("Podman failed", "podman failed, see its error messages above");
        return false
    }
    if ! unpack_status.success() {
        report("Command failed", &format!("{tool} failed: {unpack_status}"));
        return false
    }
    true
}

pub fn reset(
    app: &str, instance: Option<&String>, usermode: bool
) -> bool {
    /*!
    Stop and delete the container instance of a resume flake

    An application registered with the resume option keeps its
    container instance in running state such that the next call
    of the application is done inside of that instance. This
    command deletes the instance which lets the next call start
    from a freshly created container.

    Called without an instance selector the container of the
    application itself is deleted. Instances started with a
    '@NAME' selector each run in their own container and are
    addressed by providing that selector
    !*/
    let config_file = match network::get_flake_config_file(app, usermode) {
        Some(config_file) => config_file,
        None => return false
    };
    // Only a resume flake keeps a container instance behind which
    // could be reset. A flake registered by a user runs in the
    // rootless podman setup of that user, a system wide flake in
    // the system wide setup. Its instances live in the podman
    // storage of that setup
    if ! is_resume_flake(&config_file) {
        return false
    }
    let podman_usermode = usermode;

    let cid_file = match get_cid_file(app, instance, usermode) {
        Some(cid_file) => cid_file,
        None => return false
    };
    if fs::symlink_metadata(&cid_file).is_err() {
        info!(
            "No container instance of {} found",
            network::get_app_text(app, instance.map(String::as_str))
        );
        return true
    }
    let cid = match read_cid_file(&cid_file) {
        Some(cid) => cid,
        None => return false
    };
    match engine::container_exists(&cid, podman_usermode) {
        Ok(true) => {
            if ! stop_instance(&cid, podman_usermode) {
                return false
            }
            info!("podman rm --force {cid}");
            if let Err(error) = engine::remove_container(
                &cid, true, podman_usermode
            ) {
                report(
                    "Removing failed",
                    &format!(
                        "Failed to delete container instance {cid}: {error}"
                    )
                );
                return false
            }
        },
        Ok(false) => {
            info!("Container {cid} does not exist (anymore)");
        },
        // The state of the container could not be read, deleting
        // the meta data of an instance which might still be
        // around would orphan it
        Err(error) => {
            report("Reading container state failed", &error.to_string());
            return false
        }
    }
    // The meta data file is only valid along with the instance
    // it was written for
    info!("Deleting {cid_file}");
    if let Err(error) = fs::remove_file(&cid_file) {
        report(
            "Removing failed",
            &format!("Failed to delete {cid_file}: {error}")
        );
        return false
    }
    true
}

fn is_resume_flake(config_file: &str) -> bool {
    /*!
    Check if the given flake keeps its container instance

    The flake is required to be a container application which is
    registered with the resume option. Only such a flake keeps
    its container instance running after the application ended
    !*/
    let app_conf = match app_config::AppConfig::init_from_file(
        Path::new(config_file)
    ) {
        Ok(app_conf) => app_conf,
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to load or parse {config_file}: {error}")
            );
            return false
        }
    };
    let container_conf = match app_conf.container {
        Some(container_conf) => container_conf,
        None => {
            report(
                "Invalid argument",
                &format!("{config_file} is not a container registration")
            );
            return false
        }
    };
    let runtime_conf = container_conf.runtime;
    if runtime_conf.as_ref()
        .and_then(|runtime_conf| runtime_conf.resume) != Some(true)
    {
        report(
            "Invalid argument",
            &format!(
                "{config_file} is not registered with 'resume: true'\n\
                Only a resume flake keeps a container instance running"
            )
        );
        return false
    }
    true
}

fn get_cid_file(
    app: &str, instance: Option<&String>, usermode: bool
) -> Option<String> {
    /*!
    Provide the path of the container ID file which podman-pilot
    wrote for the given flake instance

    The file is named after the application plus the '@NAME'
    instance selector it was called with and is stored in the
    private meta data directory of the calling user
    !*/
    let mut meta_name = network::get_app_basename(app)?;
    if let Some(instance) = instance {
        let instance = network::get_instance_name(instance);
        if ! Lookup::is_safe_instance_name(&instance) {
            report(
                "Invalid argument",
                &format!(
                    "The instance name {instance} contains characters which \
                    are not allowed"
                )
            );
            return None
        }
        meta_name.push_str(&instance);
    }
    Some(engine::cid_file(&engine::cid_dir(usermode), &meta_name))
}

fn read_cid_file(cid_file: &str) -> Option<String> {
    /*!
    Read the container ID from the given container ID file

    The file is stored in a directory which is shared with the
    other users of the system. A symbolic link placed there by
    somebody else is not followed, it would cause the read of
    an unexpected target
    !*/
    if let Err(error) = IO::no_symlink(cid_file) {
        report_error(&error);
        return None
    }
    let cid = match fs::read_to_string(cid_file) {
        Ok(cid) => cid.trim().to_string(),
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to read {cid_file}: {error}")
            );
            return None
        }
    };
    if cid.is_empty() {
        report("Not found", &format!("No container ID found in {cid_file}"));
        return None
    }
    Some(cid)
}

fn stop_instance(cid: &str, usermode: bool) -> bool {
    /*!
    Stop the container instance of a resume flake

    The instance is kept in running state by a sleep process
    which podman-pilot starts as the entry point of the
    container. As long as this process is alive the container
    stays up, it is therefore killed before podman is asked to
    stop the instance
    !*/
    for pid in get_resume_pids(cid, usermode) {
        kill_process(cid, &pid, usermode);
    }
    info!("podman stop {cid}");
    let mut call = engine::setup_podman_call(usermode);
    call.arg("stop")
        .arg(cid)
        .stdout(Stdio::null());
    match call.status() {
        Ok(status) => {
            if ! status.success() {
                report(
                    "Stopping failed",
                    &format!("Failed to stop container instance {cid}")
                );
                return false
            }
            true
        },
        Err(error) => {
            report(
                "Command failed",
                &format!("Failed to execute podman stop: {error}")
            );
            false
        }
    }
}

fn get_resume_pids(cid: &str, usermode: bool) -> Vec<String> {
    /*!
    Provide the IDs of the sleep processes which keep the given
    container instance in running state

    The IDs are the ones inside of the container because this is
    where the processes are killed. A container which provides
    no such process, e.g because it is not running anymore,
    provides an empty list
    !*/
    let sleep_process = defaults::PODMAN_RESUME_PROCESS_NAME;
    info!("podman top {cid} pid comm");
    let mut call = engine::setup_podman_call(usermode);
    call.arg("top")
        .arg(cid)
        .arg("pid")
        .arg("comm");
    let output = match call.output() {
        Ok(output) => output,
        Err(error) => {
            report(
                "Command failed",
                &format!("Failed to execute podman top: {error}")
            );
            return Vec::new()
        }
    };
    if ! output.status.success() {
        report(
            "Reading failed",
            &format!(
                "Failed to read the processes of {cid}: {}",
                String::from_utf8_lossy(&output.stderr)
            )
        );
        return Vec::new()
    }
    let pids = get_pids_of_process(
        &String::from_utf8_lossy(&output.stdout), sleep_process
    );
    if pids.is_empty() {
        warn!("No {sleep_process} process found in {cid}");
    }
    pids
}

fn get_pids_of_process(top_output: &str, process_name: &str) -> Vec<String> {
    /*!
    Read the IDs of the given process from the output of a
    'podman top CID pid comm' call

    The output is a table of the processes of the container with
    the process ID in its first and the process name in its
    second column
    !*/
    let mut pids: Vec<String> = Vec::new();
    // The first line of the output is the header of the table
    for process in top_output.lines().skip(1) {
        let mut columns = process.split_whitespace();
        if let (Some(pid), Some(command)) = (columns.next(), columns.next()) {
            if command == process_name {
                pids.push(pid.to_string())
            }
        }
    }
    pids
}

fn kill_process(cid: &str, pid: &str, usermode: bool) -> bool {
    /*!
    Kill the process with the given ID inside of the container

    Killing the process which keeps the container alive lets the
    container terminate. The call is therefore allowed to fail,
    this happens if the container is gone before podman could
    report the result of the exec
    !*/
    let kill = defaults::KILL_TOOL;
    info!("podman exec {cid} {kill} -9 {pid}");
    let mut call = engine::setup_podman_call(usermode);
    call.arg("exec")
        .arg(cid)
        .arg(kill)
        .arg("-9")
        .arg(pid)
        .stdout(Stdio::null());
    match call.status() {
        Ok(status) => {
            if ! status.success() {
                warn!("Failed to kill process {pid} in {cid}");
                return false
            }
            true
        },
        Err(error) => {
            warn!("Failed to execute podman exec: {error:?}");
            false
        }
    }
}

pub fn rm(container: &String, usermode: bool) {
    /*!
    Call podman image rm with force option to remove all running containers
    !*/
    info!("Removing image and all running containers...");
    info!("podman rm -f {container}");

    let mut call = engine::setup_podman_call(usermode);
    call.arg("image")
        .arg("rm")
        .arg("-f")
        .arg(container);
    let status = match call.status() {
        Ok(status) => {
            if ! status.success() {
                status
            } else {
                call.status().unwrap()
            }
        }
        Err(_) => {
            call.status().unwrap()
        }
    };
    if ! status.success() {
        report("Podman failed", "podman failed, see its error messages above");
    }
}

pub fn purge_container(container: &str, usermode: bool) {
    /*!
    Iterate over all yaml config files and find those connected
    to the container. Delete all app registrations for this
    container and also delete the container from the local
    registry
    !*/
    for registration in app::image_flakes(
        container, defaults::PODMAN_ENGINE, usermode
    ) {
        app::remove(
            &registration.host_app_path,
            defaults::PODMAN_PILOT,
            usermode,
            false,
            false
        );
    }
    rm(&container.to_string(), usermode);
}

pub fn print_container_info(container: &str) {
    /*!
    Print app info file

    Lookup container_base_name.yaml file in the root of the
    specified container and print the file if it is present
    !*/
    let container_basename = Path::new(
        container
    ).file_name().unwrap().to_str().unwrap();
    // The image is looked up in the system wide registry,
    // mounting it requires root permissions
    let image_mount_point = match engine::mount_container(
        container, true, false
    ) {
        Ok(image_mount_point) => image_mount_point,
        Err(error) => {
            report(
                "Mount failed",
                &format!("Failed to mount container image: {error}")
            );
            return
        }
    };
    let info_file = format!(
        "{image_mount_point}/{container_basename}.yaml"
    );
    if Path::new(&info_file).exists() {
        match fs::read_to_string(&info_file) {
            Ok(data) => {
                println!(
                    "{}", String::from_utf8_lossy(data.as_bytes())
                );
            },
            Err(error) => {
                // info_file file exists but could not be read
                report(
                    "Reading failed",
                    &format!("Error reading {info_file}: {error}")
                );
            }
        }
    } else {
        report(
            "Not found",
            &format!(
                "No info file {container_basename}.yaml found in container: \
                {container}"
            )
        );
    }
    if let Err(error) = engine::umount_container(container, true, false) {
        report(
            "Mount failed",
            &format!("Failed to umount container image: {error}")
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn test_export_into_existing_directory() {
        // The export of a directory which exists is refused
        // unless it is forced. No container is touched in
        // this case
        let directory = tempdir().unwrap();
        assert!(! export(
            "name", directory.path().to_str().unwrap(), false, true
        ));
    }

    #[test]
    fn test_export_oci_of_missing_archive() {
        // Nothing is created for an archive which does not exist
        let work = tempdir().unwrap();
        let directory = work.path().join("rootfs");
        assert!(! export_oci(
            "/no/such/archive.tar", directory.to_str().unwrap(), false
        ));
        assert!(! directory.exists());
    }

    #[test]
    fn test_export_oci_failed_leaves_no_directory() {
        // An archive which is not an OCI image does not leave
        // the created directory behind
        let work = tempdir().unwrap();
        let archive = work.path().join("broken.tar");
        fs::write(&archive, "no tar archive").unwrap();
        let directory = work.path().join("rootfs");
        assert!(! export_oci(
            archive.to_str().unwrap(), directory.to_str().unwrap(), false
        ));
        assert!(! directory.exists());
    }

    #[test]
    fn test_get_cid_file() {
        let meta_dir = format!("/tmp/flakes/{}", uzers::get_current_uid());
        // the instance of the application itself
        assert_eq!(
            Some(format!("{meta_dir}/myapp.cid")),
            get_cid_file("/usr/bin/myapp", None, false)
        );
        // an instance started with a '@NAME' selector. For
        // convenience the selector is accepted without its
        // leading '@' marker
        assert_eq!(
            Some(format!("{meta_dir}/myapp@one.cid")),
            get_cid_file("/usr/bin/myapp", Some(&"one".to_string()), false)
        );
        assert_eq!(
            Some(format!("{meta_dir}/myapp@one.cid")),
            get_cid_file("/usr/bin/myapp", Some(&"@one".to_string()), false)
        );
    }

    #[test]
    fn test_get_cid_file_of_invalid_app() {
        // the application has to be given as an absolute path
        assert_eq!(None, get_cid_file("myapp", None, false));
        // an instance name which is not safe to be used in a
        // file name is refused
        assert_eq!(
            None,
            get_cid_file("/usr/bin/myapp", Some(&"../one".to_string()), false)
        );
    }

    #[test]
    fn test_get_pids_of_process() {
        let top_output = "\
PID         COMMAND
1           catatonit
7           sleep
21          bash
";
        assert_eq!(
            vec!["7".to_string()], get_pids_of_process(top_output, "sleep")
        );
        // a container without the process provides no ID, the
        // same applies to output which carries no process at all
        assert!(get_pids_of_process(top_output, "sleepy").is_empty());
        assert!(get_pids_of_process("PID         COMMAND\n", "sleep")
            .is_empty());
    }
}
