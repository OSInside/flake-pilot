//
// Copyright (c) 2023 SUSE Software Solutions Germany GmbH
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
use serde::Deserialize;

use std::path::Path;
use std::collections::HashMap;
use std::process::exit;
use crate::report::report;

use lazy_static::lazy_static;

use uzers::{get_current_username, get_user_by_name};
use uzers::os::unix::UserExt;

use ini::Ini;

use crate::defaults;
use crate::error::FlakeError;
use crate::lookup::{Lookup};

lazy_static! {
    static ref FLAKES_CONFIG_SYSTEM: FlakesConfig = read_flakes_config_system();
}

lazy_static! {
    static ref FLAKES_CONFIG_USER: FlakesConfig = read_flakes_config_user();
}

pub fn get_flakes_dir(user: bool) -> String {
    /*!
    Provide the directory the flake registrations are stored in

    If the directory is not configured the system wide default
    location is used. In user mode the registrations belong to
    the calling user and are stored in its home directory
    !*/
    let GenericData { flakes_dir, .. } = &flakes_config(user).generic;
    match flakes_dir {
        Some(flakes_dir) => flakes_dir.clone(),
        None => {
            if ! user {
                defaults::FLAKES_DIR.to_string()
            } else {
                report(
                    "Missing configuration",
                    &format!(
                        "No flakes_dir configured. Please check {}. \
                        Run 'flake-ctl init' to create the setup. More \
                        details on rootless mode in 'man flake-pilot'.",
                        get_user_flakes_config()
                    )
                );
                exit(1);
            }
        }
    }
}

pub fn get_podman_storage_conf(user: bool) -> String {
    let GenericData { podman_storage_conf, .. } = &flakes_config(user).generic;
    if podman_storage_conf.is_none() {
        if ! user {
            defaults::PODMAN_STORAGE_CONF.to_string()
        } else {
            report(
                "Missing configuration",
                &format!(
                    "No podman_storage_conf configured. Please check {}. \
                    Run 'flake-ctl init' to create the setup.",
                    get_user_flakes_config()
                )
            );
            exit(1);
        }
    } else {
        podman_storage_conf.clone().unwrap()
    }
}

pub fn get_podman_ids_dir(user: bool) -> String {
    let GenericData { podman_ids_dir, .. } = &flakes_config(user).generic;
    if podman_ids_dir.is_none() {
        if ! user {
            defaults::PODMAN_IDS_DIR.to_string()
        } else {
            report(
                "Missing configuration",
                &format!(
                    "No podman_ids_dir configured. Please check {}. \
                    Run 'flake-ctl init' to create the setup.",
                    get_user_flakes_config()
                )
            );
            exit(1);
        }
    } else {
        podman_ids_dir.clone().unwrap()
    }
}

pub fn get_firecracker_ids_dir(user: bool) -> String {
    let GenericData { firecracker_ids_dir, .. } = &flakes_config(user).generic;
    if firecracker_ids_dir.is_none() {
        if ! user {
            defaults::FIRECRACKER_IDS_DIR.to_string()
        } else {
            report(
                "Missing configuration",
                &format!(
                    "No firecracker_ids_dir configured. Please check {}. \
                    Run 'flake-ctl init' to create the setup.",
                    get_user_flakes_config()
                )
            );
            exit(1);
        }
    } else {
        firecracker_ids_dir.clone().unwrap()
    }
}

pub fn get_bubblewrap_ids_dir(user: bool) -> String {
    let GenericData { bubblewrap_ids_dir, .. } = &flakes_config(user).generic;
    if bubblewrap_ids_dir.is_none() {
        if ! user {
            defaults::BUBBLEWRAP_IDS_DIR.to_string()
        } else {
            report(
                "Missing configuration",
                &format!(
                    "No bubblewrap_ids_dir configured. Please check {}. \
                    Run 'flake-ctl init' to create the setup.",
                    get_user_flakes_config()
                )
            );
            exit(1);
        }
    } else {
        bubblewrap_ids_dir.clone().unwrap()
    }
}

pub fn get_sandbox_tmpfs_size() -> Option<String> {
    /*!
    Provide the size limit of the tmpfs which keeps the writable
    layer of a bubblewrap sandbox

    The limit is only read from the system wide configuration,
    which belongs to root. It is the default size of the tmpfs and
    the maximum size a flake may request, applied by bubblewrap-pilot
    or the helper, whichever mounts the tmpfs in the namespace of the
    sandbox, see crate::tmpfs. Without a limit the tmpfs gets the
    default size of the kernel, half of the memory of the host
    !*/
    let GenericData { sandbox_tmpfs_size, .. } = &flakes_config(false).generic;
    sandbox_tmpfs_size.clone()
}

pub fn get_kiwi_container() -> String {
    /*!
    Provide the container which runs kiwi to build images

    The container is only read from the system wide configuration,
    which belongs to root. Without it defaults::KIWI_CONTAINER
    is used
    !*/
    let GenericData { kiwi_container, .. } = &flakes_config(false).generic;
    kiwi_container.clone()
        .unwrap_or_else(|| defaults::KIWI_CONTAINER.to_string())
}

fn flakes_config(user: bool) -> &'static FlakesConfig {
    if user {
        &FLAKES_CONFIG_USER
    } else {
        &FLAKES_CONFIG_SYSTEM
    }
}

pub fn get_user_home() -> String {
    /*!
    Home directory of the user calling the program
    !*/
    let current_user = get_current_username().unwrap();
    match get_user_by_name(&current_user) {
        Some(user) => user.home_dir().to_string_lossy().to_string(),
        None => format!("/home/{}", current_user.to_string_lossy())
    }
}

fn get_user_flakes_config() -> String {
    format!("{}/{}", get_user_home(), defaults::FLAKES_CONFIG_USER)
}

fn read_flakes_config_user() -> FlakesConfig {
    /*!
    Read user specific flakes configuration file
    !*/
    read_flakes_config(&get_user_flakes_config())
}

fn read_flakes_config_system() -> FlakesConfig {
    /*!
    Read systemwide flakes configuration file
    !*/
    read_flakes_config(defaults::FLAKES_CONFIG)
}

fn read_flakes_config(flake_config_path: &str) -> FlakesConfig {
    /*!
    Read flakes configuration file

    generic:
        flakes_dir: ~
        podman_ids_dir: ~
        firecracker_ids_dir: ~
        bubblewrap_ids_dir: ~
        podman_storage_conf: ~
        sandbox_tmpfs_size: ~
        kiwi_container: ~
    !*/
    if Path::new(&flake_config_path).exists() {
        if Lookup::is_debug() {
            debug!("Reading flakes config file: {flake_config_path}");
        }
        let flakes_file = std::fs::File::open(flake_config_path)
            .unwrap_or_else(|_| panic!("Failed to open {flake_config_path}"));
        serde_saphyr::from_reader(flakes_file)
            .unwrap_or_else(
                |error| panic!(
                    "Failed to import {flake_config_path}: {error}"
                    )
                )
    } else {
        FlakesConfig {
            generic: GenericData {
                flakes_dir: None::<String>,
                podman_ids_dir: None::<String>,
                firecracker_ids_dir: None::<String>,
                bubblewrap_ids_dir: None::<String>,
                podman_storage_conf: None::<String>,
                sandbox_tmpfs_size: None::<String>,
                kiwi_container: None::<String>
            }
        }
    }
}

pub fn read_storage_conf(
    usermode: bool
) -> Result<HashMap<&'static str, String>, FlakeError> {
    /*!
    Read configured podman storage conf

    Provides graphroot, runroot and additionalimagestores. The
    latter is the comma separated list of the read-only image
    stores, empty if none is configured
    !*/
    let podman_storage_conf = get_podman_storage_conf(usermode);
    let mut result = HashMap::new();
    match Ini::load_from_file(&podman_storage_conf) {
        Ok(storage) => {
            let section = storage.section(Some("storage")).unwrap();
            result.insert(
                "graphroot", section.get("graphroot").unwrap_or("").to_string()
            );
            result.insert(
                "runroot", section.get("runroot").unwrap_or("").to_string()
            );
            result.insert(
                "additionalimagestores",
                parse_storage_list(
                    storage.section(Some("storage.options"))
                        .and_then(|options| options.get("additionalimagestores"))
                        .unwrap_or("")
                )
            );
            Ok(result)
        },
        Err(error) => {
            Err(FlakeError::IOError {
                kind: "Reading INI file failed".to_string(),
                message: format!(
                    "Ini::load_from_file failed for {podman_storage_conf}: {error}"
                )
            })
        }
    }
}

fn parse_storage_list(value: &str) -> String {
    /*!
    Turn a list value of the storage conf, e.g
    [ "/usr/lib/podman/storage" ], into a comma separated list
    !*/
    value.trim().trim_start_matches('[').trim_end_matches(']')
        .split(',')
        .map(|item| item.trim().trim_matches('"').trim_matches('\''))
        .filter(|item| ! item.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

#[derive(Deserialize)]
struct FlakesConfig {
    generic: GenericData,
}

#[derive(Deserialize)]
struct GenericData {
    /// Flakes directory to store registrations
    flakes_dir: Option<String>,

    /// ID files directory for podman registrations
    podman_ids_dir: Option<String>,

    /// ID files directory for firecracker registrations
    firecracker_ids_dir: Option<String>,

    /// ID files directory for bubblewrap registrations
    bubblewrap_ids_dir: Option<String>,

    /// Container storage conf for podman pilot
    podman_storage_conf: Option<String>,

    /// Size limit of the tmpfs which keeps the writable layer of a
    /// bubblewrap sandbox, in the notation of the tmpfs size option
    sandbox_tmpfs_size: Option<String>,

    /// Container which runs kiwi system boxbuild to build images
    kiwi_container: Option<String>
}

#[cfg(test)]
mod tests {
    use super::parse_storage_list;
    use ini::Ini;

    #[test]
    fn test_parse_storage_list() {
        assert_eq!(
            "/usr/lib/podman/storage",
            parse_storage_list(r#"[ "/usr/lib/podman/storage" ]"#)
        );
        assert_eq!("/a, /b", parse_storage_list(r#"["/a", '/b',]"#));
        assert_eq!("", parse_storage_list("[]"));
        assert_eq!("", parse_storage_list(""));
    }

    #[test]
    fn test_read_additional_image_stores() {
        // layout of the storage conf of the system wide setup
        let storage = Ini::load_from_str(r#"
[storage]
driver = "overlay"
graphroot = "/var/lib/podman/storage"
runroot = "/run/flakes/root"

[storage.options]
additionalimagestores = [ "/usr/lib/podman/storage" ]
"#).unwrap();
        let stores = storage.section(Some("storage.options"))
            .and_then(|options| options.get("additionalimagestores"))
            .unwrap();
        assert_eq!("/usr/lib/podman/storage", parse_storage_list(stores));
    }
}
