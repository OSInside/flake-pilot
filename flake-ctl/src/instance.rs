//
// Copyright (c) 2026 Marcus Schäfer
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
use crate::app_config::{AppConfig, AppFireCracker, AppFireCrackerEngine};
use crate::cli::ListFormat;
use crate::network::{
    get_effective_boot_args, get_instance_name, get_network_info,
    has_network_setup, NetworkInfo
};
use crate::volume::{get_volume_info, VolumeInfo};
use crate::{defaults, output};
use glob::glob;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::Path;
use ubyte::ByteUnit;
use flakes::config::{
    get_bubblewrap_ids_dir, get_firecracker_ids_dir,
    get_podman_ids_dir, read_storage_conf
};
use flakes::defaults::{FLAKES_DIR_USER, SYSTEM_META_DIR_PREFIX};
use flakes::lookup::Lookup;
use flakes::podman::{container_ids, is_known_container};
use flakes::firecracker::vm_meta_instance;
use flakes::registration;
use flakes::registration::flake_name;
use uzers::{get_current_uid, get_user_by_uid};
use uzers::os::unix::UserExt;
use flakes::report::report;

// InstanceInfo represents one flake instance as it is
// presented by the show command
#[derive(Debug, Serialize)]
pub struct InstanceInfo {
    pub name: String,
    pub user: String,
    pub id: String,
    pub status: String,
    pub image: Option<String>,
    pub config: Option<String>,
    // The setup of a VM instance is provided along with the
    // information above, a container instance provides none
    #[serde(flatten)]
    pub vm: Option<VmInfo>,
}

// VmInfo is the part of a VM instance which does not exist
// for a container instance
#[derive(Debug, Default, Serialize)]
pub struct VmInfo {
    /// Network the VM is connected to. An instance which is not
    /// connected to a network provides none
    pub network: Option<NetworkInfo>,
    /// NFS volumes attached to the VM, an empty list if the
    /// instance mounts no volume
    pub volumes: Vec<VolumeInfo>,
    /// Storage volume of the VM. An instance which is not
    /// configured with an overlay_size provides none
    pub storage: Option<StorageInfo>,
}

// InstanceSelector is one @NAME instance selector of a flake
// as it is presented by the list command, along with the flags
// of the instance. An instance can have more than one flag, or
// none of them, e.g an instance which only has a section in the
// flake configuration
#[derive(Debug, Default, Clone, PartialEq, Serialize)]
pub struct InstanceSelector {
    /// The @NAME selector
    pub name: String,
    /// The instance runs or exists, it was found through the meta
    /// data file the pilot created for it, see instance_exists()
    pub running: bool,
    /// The instance has a network setup of its own, configured in
    /// the ip= option of its section in the flake configuration
    pub network: bool,
    /// The instance has a storage volume
    pub storage: bool,
    /// The instance has NFS volumes of its own, configured in the
    /// nfs= option of its section in the flake configuration
    pub volumes: bool,
}

// The flags of an instance
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum InstanceFlag {
    Running,
    Network,
    Storage,
    Volumes,
}

impl InstanceSelector {
    pub fn new(name: &str) -> Self {
        Self { name: name.to_string(), ..Default::default() }
    }

    fn set(&mut self, origin: InstanceFlag) {
        match origin {
            InstanceFlag::Running => self.running = true,
            InstanceFlag::Network => self.network = true,
            InstanceFlag::Storage => self.storage = true,
            InstanceFlag::Volumes => self.volumes = true,
        }
    }

    fn flags(&self) -> Vec<(char, &'static str)> {
        /*!
        Provide the marker and the name of each flag of the
        instance, see defaults::FLAKE_INSTANCE_FLAGS
        !*/
        [self.running, self.network, self.storage, self.volumes].iter()
            .zip(defaults::FLAKE_INSTANCE_FLAGS)
            .filter(|(flag, _)| **flag)
            .map(|(_, origin)| origin)
            .collect()
    }

    pub fn marked(&self) -> String {
        /*!
        Short representation of the selector with the markers of
        the flags of the instance, e.g @one(RS) for a running
        instance which has a storage volume, or @one(-) for an
        instance which has none of the flags
        !*/
        let mut markers: String = self.flags().iter()
            .map(|(marker, _)| marker).collect();
        if markers.is_empty() {
            markers = defaults::FLAKE_INSTANCE_NO_FLAGS.to_string();
        }
        format!("{}({markers})", self.name)
    }

    pub fn described(&self) -> String {
        /*!
        Verbose representation of the selector with the names of
        the flags of the instance, e.g @one (running, storage), or
        @one (-) for an instance which has none of the flags
        !*/
        let mut names: Vec<&str> = self.flags().iter()
            .map(|(_, name)| *name).collect();
        if names.is_empty() {
            names.push(defaults::FLAKE_INSTANCE_NO_FLAGS);
        }
        format!("{} ({})", self.name, names.join(", "))
    }
}

// StorageInfo is the storage volume firecracker-pilot creates
// for a VM instance which is configured with an overlay_size
#[derive(Debug, Serialize)]
pub struct StorageInfo {
    /// Path of the storage volume on the host
    pub path: String,
    /// Whether the storage volume exists on the host. The volume
    /// gets created on the first start of the instance
    pub exists: bool,
    /// Size of the storage volume in bytes. An existing volume
    /// provides the size of its file, a volume which does not
    /// exist (yet) the overlay_size it gets created with. A size
    /// which cannot be read is provided as None
    pub size: Option<u64>,
}

pub fn show(engine: &str, usermode: bool, format: ListFormat) {
    /*!
    Print all instances of the given engine in the
    requested output format
    !*/
    let instances = instance_list(engine, usermode);
    match format {
        ListFormat::Table => show_as_table(engine, &instances, usermode),
        ListFormat::Tree => show_as_tree(engine, &instances, usermode),
        ListFormat::Json => output::print_json(&instances),
        ListFormat::Csv => show_as_csv(engine, &instances),
    }
}

pub fn instance_list(engine: &str, usermode: bool) -> Vec<InstanceInfo> {
    /*!
    Read the details of all instances of the given engine

    The instances are found through the meta data files the
    pilots create for them. They are named after the flake and
    stored in the private directory of the user the instance
    belongs to, e.g /tmp/flakes/1000/myapp.vmid
    !*/
    let mut instances: Vec<InstanceInfo> = Vec::new();
    let mut podman_state = PodmanState::new();
    // The instances a user started of system wide podman flakes
    // are kept in a directory of root, see IO::private_dir_name()
    let with_system = engine == defaults::PODMAN_ENGINE;
    for (uid, meta_dir) in meta_dirs(&ids_dir(engine, usermode), with_system) {
        let glob_pattern = format!(
            "{}/*.{}", meta_dir, id_extension(engine)
        );
        let meta_files = match glob(&glob_pattern) {
            Ok(meta_files) => meta_files,
            Err(error) => {
                report(
                    "Reading failed",
                    &format!("Error while traversing {meta_dir}: {error}")
                );
                continue
            }
        };
        let mut meta_file_names: Vec<String> = meta_files
            .flatten().map(|path| path.display().to_string()).collect();
        meta_file_names.sort();
        for meta_file in meta_file_names {
            if let Some(instance) = instance_details(
                &meta_file, uid, engine, usermode, &mut podman_state
            ) {
                instances.push(instance)
            }
        }
    }
    instances
}

pub fn running_instances(
    engine: &str, flakes: &[String], usermode: bool
) -> Vec<InstanceInfo> {
    /*!
    Provide the instances of the given flakes which are running

    The instances of a flake are the application itself and the
    ones which were started with an @NAME instance selector. An
    instance whose status cannot be read, e.g a rootless
    container of another user, is not reported as running
    !*/
    instance_list(engine, usermode).into_iter()
        .filter(|instance| instance.status == defaults::INSTANCE_RUNNING)
        .filter(
            |instance| flakes.iter().any(
                |flake| flake == flake_name(&instance.name)
            )
        )
        .collect()
}

pub fn remove_vm_meta_data(flake: &str, usermode: bool) -> bool {
    /*!
    Delete the meta data of all instances of the given VM flake

    firecracker-pilot does not delete the meta data of a VM
    instance which is gone, it reuses it on the next start of
    the same instance. The meta data consists of the VM ID file
    and the vsock sockets of the instance and is deleted once
    the flake gets removed. The instances of the flake are the
    application itself and the ones which were started with an
    @NAME instance selector. They are looked up in the meta data
    directories of all users which can be read. The storage
    volumes of the instances are kept
    !*/
    let mut status = true;
    for (_, meta_dir) in meta_dirs(
        &ids_dir(defaults::FIRECRACKER_ENGINE, usermode), false
    ) {
        let entries = match fs::read_dir(&meta_dir) {
            Ok(entries) => entries,
            Err(error) => {
                report(
                    "Reading failed",
                    &format!("Failed to read: {meta_dir}: {error}")
                );
                status = false;
                continue
            }
        };
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().to_string();
            if vm_meta_instance(&file_name).map(flake_name) != Some(flake) {
                continue
            }
            if entry.file_type().map(|kind| kind.is_dir()).unwrap_or(true) {
                // Not a meta data file
                continue
            }
            let meta_file = entry.path();
            info!("Removing instance meta data: {}", meta_file.display());
            if let Err(error) = fs::remove_file(&meta_file) {
                report(
                    "Removing failed",
                    &format!(
                        "Failed to remove: {}: {error}",
                        meta_file.display()
                    )
                );
                status = false
            }
        }
    }
    status
}

pub fn vm_meta_file(name: &str, usermode: bool) -> String {
    /*!
    Provide the VM ID file of the given instance of the calling user

    The instance name is the name of the flake plus the @NAME
    selectors the application is called with. The file is stored
    in the private meta data directory of the calling user, which
    is named by the user ID. It does not exist if the instance was
    never started
    !*/
    format!(
        "{}/{}/{name}.{}",
        ids_dir(defaults::FIRECRACKER_ENGINE, usermode),
        get_current_uid(),
        defaults::FIRECRACKER_ID_EXTENSION
    )
}

pub fn vm_storage_file(name: &str, usermode: bool) -> Option<String> {
    /*!
    Provide the storage volume of the given instance of the
    calling user

    The volume is looked up at the place firecracker-pilot creates
    it and the show command reports it, see storage_dir()
    !*/
    let meta_file = vm_meta_file(name, usermode);
    storage_dir(&meta_file, get_current_uid()).map(
        |storage_dir| format!(
            "{storage_dir}/{name}.{}", defaults::FIRECRACKER_STORAGE_EXTENSION
        )
    )
}

pub fn vm_instance_stopped(name: &str, usermode: bool) -> bool {
    /*!
    Check if the given VM instance of the calling user is known
    not to run

    An instance which was never started has no VM ID file and does
    not run. An instance whose VM ID file cannot be read, or does
    not contain a process ID, is not known to be stopped
    !*/
    let meta_file = vm_meta_file(name, usermode);
    if fs::symlink_metadata(&meta_file).is_err() {
        return true
    }
    match read_meta_file(&meta_file) {
        Some(vmid) => vm_status(&vmid) == defaults::INSTANCE_STOPPED,
        None => false
    }
}

pub fn show_selectors(app: &str, usermode: bool) {
    /*!
    Print the @NAME instance selectors of the given application,
    one per line

    This is the source of the shell completion of the selectors
    an application is called with, see instance_selectors()
    !*/
    for selector in instance_selectors(app, usermode) {
        println!("{selector}");
    }
}

pub fn instance_selectors(app: &str, usermode: bool) -> Vec<String> {
    /*!
    Provide the @NAME instance selectors the calling user can call
    the given application with

    The application is given by its path or its name. Its
    instances are looked up through the meta data files the pilots
    create for them, see instance_exists(). Only the instances the
    calling user has started and which still exist are provided.
    For a VM application these are also the instances which have a
    storage volume and the ones which have a section in the flake
    configuration, e.g from 'flake-ctl firecracker network add
    --instance', see add_vm_selectors(). Only the selectors a
    pilot accepts are provided
    !*/
    let flake = match Path::new(app).file_name() {
        Some(flake) => flake.to_string_lossy().to_string(),
        None => return Vec::new()
    };
    let uid = get_current_uid();
    let config_file = match flake_config_file(&flake, uid, usermode) {
        Some(config_file) => config_file,
        // Not a registered application
        None => return Vec::new()
    };
    let app_conf = match AppConfig::init_from_file(Path::new(&config_file)) {
        Ok(app_conf) => app_conf,
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to load or parse {config_file}: {error}")
            );
            return Vec::new()
        }
    };
    flake_selectors(&flake, &app_conf, usermode)
        .into_iter().map(|selector| selector.name).collect()
}

pub fn flake_selectors(
    flake: &str, app_conf: &AppConfig, usermode: bool
) -> Vec<InstanceSelector> {
    /*!
    Provide the @NAME instance selectors the calling user can call
    the given flake with, read from its given flake configuration,
    see instance_selectors(). Each selector provides the reasons it
    exists for
    !*/
    flake_instances(flake, app_conf, usermode).selectors
        .into_values().collect()
}

// FlakeInstances are the instances of a flake as they are
// presented by the list command, each along with the reasons
// it exists for
#[derive(Debug, Default)]
pub struct FlakeInstances {
    /// The instance of the application itself, which is called
    /// without a selector. It is named after the flake
    pub app: InstanceSelector,
    /// The @NAME instance selectors by their name
    pub selectors: BTreeMap<String, InstanceSelector>,
}

impl FlakeInstances {
    fn new(flake: &str) -> Self {
        /*!
        The instances of the given flake. The application itself
        is always part of them
        !*/
        FlakeInstances {
            app: InstanceSelector::new(flake), selectors: BTreeMap::new()
        }
    }

    fn add(&mut self, flake: &str, name: &str, flag: Option<InstanceFlag>) {
        /*!
        Add the instance of the given instance name with the given
        flag, see add_selector(). The instance name of the
        application itself is the name of the flake
        !*/
        if name == flake {
            if let Some(flag) = flag {
                self.app.set(flag);
            }
        } else {
            add_selector(&mut self.selectors, flake, name, flag);
        }
    }
}

pub fn flake_instances(
    flake: &str, app_conf: &AppConfig, usermode: bool
) -> FlakeInstances {
    /*!
    Provide the instances of the given flake which belong to the
    calling user, read from its given flake configuration: the
    instance of the application itself and the @NAME instance
    selectors the flake can be called with, see
    instance_selectors(). Each instance provides the reasons it
    exists for. For the application itself these are the same
    reasons, applied to the settings of the application: its
    instance runs, it has a storage volume, the application has
    NFS volumes. It always has its flake configuration
    !*/
    let mut instances = FlakeInstances::new(flake);
    let mut podman_state = PodmanState::new();
    let uid = get_current_uid();
    let engine = if app_conf.vm.is_some() {
        defaults::FIRECRACKER_ENGINE
    } else if app_conf.sandbox.is_some() {
        defaults::BUBBLEWRAP_ENGINE
    } else {
        defaults::PODMAN_ENGINE
    };
    // A flake registered by a user runs in the rootless podman
    // setup of that user, a system wide flake in the system wide
    // setup
    let podman_usermode = flake_config_file(flake, uid, usermode)
        .is_some_and(|config_file| is_user_registration(&config_file, flake));
    // The instances a user started of system wide podman flakes
    // are kept in a directory of root, see IO::private_dir_name()
    let with_system = engine == defaults::PODMAN_ENGINE;
    for (meta_uid, meta_dir) in meta_dirs(&ids_dir(engine, usermode), with_system) {
        if meta_uid != uid {
            continue
        }
        if let Ok(entries) = fs::read_dir(&meta_dir) {
            for entry in entries.flatten() {
                let file_name = entry.file_name().to_string_lossy().to_string();
                let Some(name) = instance_name(&file_name, engine) else {
                    continue
                };
                if name != flake && name.strip_prefix(flake).is_none_or(
                    |selector| ! selector.starts_with('@')
                ) {
                    // Not an instance of this flake
                    continue
                }
                let meta_file = entry.path().display().to_string();
                if instance_exists(
                    &meta_file, engine, podman_usermode, &mut podman_state
                ) {
                    instances.add(flake, &name, Some(InstanceFlag::Running));
                }
            }
        }
    }
    if let Some(vm_conf) = &app_conf.vm {
        let storage_dir = storage_dir(&vm_meta_file(flake, usermode), uid);
        add_vm_selectors(
            &mut instances, flake, vm_conf, storage_dir.as_deref()
        );
    }
    instances
}

// The @NAME instance selectors of a flake by their name
type Selectors = BTreeMap<String, InstanceSelector>;

fn add_vm_selectors(
    instances: &mut FlakeInstances, flake: &str, vm_conf: &AppFireCracker,
    storage_dir: Option<&str>
) {
    /*!
    Add the @NAME selectors of the instances of the given VM flake
    which keep their storage or setup when they do not run

    These are the instances which have a storage volume in the
    given storage_dir and the ones which have a section in the
    flake configuration. They get their storage and setup again
    when they are called with their selector. An instance whose
    section provides a network setup or NFS volumes of its own is
    flagged as such, see add_config_flags(). The empty nfs= option
    which keeps the volumes of the application away from an
    instance provides none, see volume::isolate_instance_volumes().
    The application itself is flagged the same way for its storage
    volume, its network setup and its volumes
    !*/
    let runtime = vm_conf.runtime.as_ref();
    // A storage volume outlives the meta data of its instance
    if let Some(Ok(entries)) = storage_dir.map(fs::read_dir) {
        let extension = format!(
            ".{}", defaults::FIRECRACKER_STORAGE_EXTENSION
        );
        for entry in entries.flatten() {
            let file_name = entry.file_name().to_string_lossy().to_string();
            if let Some(name) = file_name.strip_suffix(&extension) {
                instances.add(flake, name, Some(InstanceFlag::Storage));
            }
        }
    }
    let engine_section = runtime
        .and_then(|runtime| runtime.firecracker.as_ref());
    let boot_args = engine_section
        .and_then(|engine_section| engine_section.boot_args.as_deref())
        .unwrap_or_default();
    add_config_flags(instances, flake, flake, boot_args);
    let instance_sections = engine_section
        .and_then(|engine_section| engine_section.instance.as_ref());
    for (instance, instance_section) in instance_sections.into_iter().flatten() {
        let name = format!("{flake}{}", get_instance_name(instance));
        instances.add(flake, &name, None);
        let boot_args = instance_section.boot_args.as_deref()
            .unwrap_or_default();
        add_config_flags(instances, flake, &name, boot_args);
    }
}

fn add_config_flags(
    instances: &mut FlakeInstances, flake: &str, name: &str,
    boot_args: &[String]
) {
    /*!
    Add the flags of the given instance which are configured in
    its given boot_args: a network setup of its own and NFS volumes
    of its own. An ip= option which switches the network off is no
    network setup, an empty nfs= option provides no volumes
    !*/
    if has_network_setup(boot_args) {
        instances.add(flake, name, Some(InstanceFlag::Network));
    }
    if ! get_volume_info(boot_args).is_empty() {
        instances.add(flake, name, Some(InstanceFlag::Volumes));
    }
}

fn instance_exists(
    meta_file: &str, engine: &str, podman_usermode: bool,
    podman_state: &mut PodmanState
) -> bool {
    /*!
    Check if the instance of the given meta data file still exists

    The meta data of an instance can be left behind, e.g if its VM
    got killed, it is cleaned up on the next call of the instance.
    A VM or sandbox instance exists as long as it runs. A container
    instance exists as long as podman knows its container, which
    can be a stopped container of a resume or attach flake. If the
    containers cannot be looked up, the instance is assumed to
    exist
    !*/
    let Some(id) = read_meta_file(meta_file) else {
        return false
    };
    if engine == defaults::PODMAN_ENGINE {
        podman_state.exists(&id, podman_usermode)
    } else if engine == defaults::BUBBLEWRAP_ENGINE {
        sandbox_status(&id) == defaults::INSTANCE_RUNNING
    } else {
        vm_status(&id) == defaults::INSTANCE_RUNNING
    }
}

fn add_selector(
    selectors: &mut Selectors, flake: &str, name: &str,
    flag: Option<InstanceFlag>
) {
    /*!
    Add the @NAME selector of the given instance name if the
    instance belongs to the given flake. The given flag is added
    to the flags of the instance, also if its selector was already
    added

    The instance name is the name of the flake plus the selectors
    the application was called with. The selectors are provided as
    one word, the pilot concatenates the ones it is called with in
    the same way. A selector the pilot would reject is skipped, so
    is a selector without a name
    !*/
    if let Some(selector) = name.strip_prefix(flake) {
        if selector.starts_with('@') && selector.len() > 1
            && Lookup::is_safe_instance_name(selector)
        {
            let instance = selectors.entry(selector.to_string())
                .or_insert_with(|| InstanceSelector::new(selector));
            if let Some(flag) = flag {
                instance.set(flag);
            }
        }
    }
}

fn instance_details(
    meta_file: &str, uid: u32, engine: &str, usermode: bool,
    podman_state: &mut PodmanState
) -> Option<InstanceInfo> {
    /*!
    Read the details of the instance the given meta data
    file belongs to
    !*/
    let name = instance_name(meta_file, engine)?;
    let id = read_meta_file(meta_file)?;
    let config = flake_config_file(&name, uid, usermode);
    let storage_dir = if engine == defaults::FIRECRACKER_ENGINE {
        storage_dir(meta_file, uid)
    } else {
        None
    };
    let FlakeDetails { image, vm } = match config {
        Some(ref config_file) => flake_details(
            config_file, engine, uid, &name, storage_dir.as_deref()
        ),
        None => FlakeDetails::default()
    };
    let status = if engine == defaults::PODMAN_ENGINE {
        // A flake registered by a user runs in the rootless podman
        // setup of that user, a system wide flake in the system
        // wide setup
        let podman_usermode = config.as_deref().is_some_and(
            |config_file| is_user_registration(config_file, &name)
        );
        podman_state.status(&id, uid, podman_usermode, config.is_some())
    } else if engine == defaults::BUBBLEWRAP_ENGINE {
        sandbox_status(&id)
    } else {
        vm_status(&id)
    };
    // Every VM instance provides a setup, no matter if its flake
    // configuration could be read or not
    let vm = if engine == defaults::FIRECRACKER_ENGINE {
        Some(vm.unwrap_or_default())
    } else {
        None
    };
    Some(
        InstanceInfo {
            name, user: user_name(uid), id, status, image, config, vm
        }
    )
}

fn meta_dirs(ids_dir: &str, with_system: bool) -> Vec<(u32, String)> {
    /*!
    Provide the per user meta data directories below ids_dir

    Each user stores the meta data of its instances in a private
    directory named by the user ID. Directories which cannot be
    read, e.g because they belong to another user, are skipped.
    With with_system the directories which keep the instances a
    user started of system wide flakes are provided as well, they
    are named by the user ID and SYSTEM_META_DIR_PREFIX and belong
    to root
    !*/
    let mut meta_dirs: Vec<(u32, String)> = Vec::new();
    if ! Path::new(ids_dir).is_dir() {
        // No instance was ever created on this system
        return meta_dirs
    }
    let entries = match fs::read_dir(ids_dir) {
        Ok(entries) => entries,
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to read: {ids_dir}: {error}")
            );
            return meta_dirs
        }
    };
    for entry in entries.flatten() {
        let dir_name = entry.file_name().to_string_lossy().to_string();
        let uid_name = match dir_name.strip_prefix(SYSTEM_META_DIR_PREFIX) {
            Some(uid_name) if with_system => uid_name,
            Some(_) => continue,
            None => dir_name.as_str()
        };
        match uid_name.parse::<u32>() {
            Ok(uid) => {
                let meta_dir = entry.path();
                if meta_dir.is_dir() {
                    meta_dirs.push((uid, meta_dir.display().to_string()));
                }
            },
            // Not a per user directory
            Err(_) => continue
        }
    }
    meta_dirs.sort();
    meta_dirs
}

fn instance_name(meta_file: &str, engine: &str) -> Option<String> {
    /*!
    Provide the instance name from the given meta data file name

    The instance name is the name of the flake plus an optional
    @NAME suffix which allows to run more than one instance of
    the same flake
    !*/
    let meta_basename = Path::new(meta_file).file_name()?.to_str()?;
    meta_basename
        .strip_suffix(&format!(".{}", id_extension(engine)))
        .map(|name| name.to_string())
}

fn read_meta_file(meta_file: &str) -> Option<String> {
    /*!
    Read the instance ID from the given meta data file

    The meta data file is expected to be a regular file. A
    symbolic link placed there by somebody else would cause
    the read of an unexpected target and is not followed
    !*/
    match fs::symlink_metadata(meta_file) {
        Ok(attributes) => {
            if attributes.file_type().is_symlink() {
                report(
                    "Invalid data ignored",
                    &format!("Ignoring symbolic link: {meta_file}")
                );
                return None
            }
        },
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to read: {meta_file}: {error}")
            );
            return None
        }
    }
    match fs::read_to_string(meta_file) {
        Ok(id) => Some(id.trim().to_string()),
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to read: {meta_file}: {error}")
            );
            None
        }
    }
}

fn flake_config_file(
    name: &str, uid: u32, usermode: bool
) -> Option<String> {
    /*!
    Provide the flake config file for the given instance name

    The instance name refers to the flake it was created from.
    The flake is either registered system wide or in the flakes
    directory of the user the instance belongs to
    !*/
    let flake = flake_name(name);
    let config_file = registration::config_file(flake, usermode);
    if Path::new(&config_file).exists() {
        return Some(config_file)
    }
    if let Some(home) = user_home(uid) {
        let user_config_file = format!(
            "{home}/{FLAKES_DIR_USER}/{flake}.yaml"
        );
        if Path::new(&user_config_file).exists() {
            return Some(user_config_file)
        }
    }
    None
}

fn is_user_registration(config_file: &str, name: &str) -> bool {
    /*!
    Check if the given flake config is the registration of a user

    Any flake config which is not the system wide registration of
    the flake the given instance belongs to is a registration of
    a user
    !*/
    config_file != registration::config_file(flake_name(name), false)
}

// FlakeDetails is the information the show command reads
// from the configuration of a flake
#[derive(Default)]
struct FlakeDetails {
    /// Name of the image the instance was created from
    image: Option<String>,
    /// Setup of a VM instance, None for a container instance
    vm: Option<VmInfo>,
}

fn flake_details(
    config_file: &str, engine: &str, uid: u32, name: &str,
    storage_dir: Option<&str>
) -> FlakeDetails {
    /*!
    Read the details of the flake the given instance belongs to

    This is the name of the image the instance was created from.
    A VM instance also provides
    the network, the volumes and the storage volume attached to
    it. The storage volume is looked up in the given storage_dir
    !*/
    let mut details = FlakeDetails::default();
    let app_conf = match AppConfig::init_from_file(
        Path::new(config_file)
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
            return details
        }
    };
    if engine == defaults::PODMAN_ENGINE {
        if let Some(container_conf) = app_conf.container {
            details.image = Some(container_conf.name);
        }
        return details
    }
    if engine == defaults::BUBBLEWRAP_ENGINE {
        if let Some(sandbox_conf) = app_conf.sandbox {
            details.image = Some(sandbox_conf.name);
        }
        return details
    }
    if let Some(vm_conf) = app_conf.vm {
        details.image = Some(vm_conf.name);
        let mut engine_section = None;
        if let Some(runtime) = vm_conf.runtime {
            engine_section = runtime.firecracker;
        }
        details.vm = Some(
            vm_details(engine_section.as_ref(), uid, name, storage_dir)
        );
    }
    details
}

fn vm_details(
    engine_section: Option<&AppFireCrackerEngine>, uid: u32, name: &str,
    storage_dir: Option<&str>
) -> VmInfo {
    /*!
    Read the network, the volumes and the storage volume attached
    to the given VM instance

    The network and the volumes are configured as options of the
    kernel commandline of the VM. The options which are in effect
    for the instance are read the same way the pilot does when it
    creates the VM
    !*/
    let engine_section = match engine_section {
        Some(engine_section) => engine_section,
        None => return VmInfo::default()
    };
    let boot_args = get_effective_boot_args(
        engine_section, instance_selector(name)
    );
    VmInfo {
        network: get_network_info(&boot_args, uid, name),
        volumes: get_volume_info(&boot_args),
        storage: storage_dir.and_then(
            |storage_dir| storage_info(engine_section, name, storage_dir)
        )
    }
}

fn storage_info(
    engine_section: &AppFireCrackerEngine, name: &str, storage_dir: &str
) -> Option<StorageInfo> {
    /*!
    Provide the storage volume of the given VM instance

    firecracker-pilot creates the volume on the first start of an
    instance which is configured with an overlay_size. The volume
    is named after the instance and is reused on every further
    start, it is not resized if the overlay_size changes later.
    Therefore the size is read from the volume if it exists
    !*/
    let overlay_size = engine_section.overlay_size.as_ref()?;
    let path = format!(
        "{storage_dir}/{name}.{}", defaults::FIRECRACKER_STORAGE_EXTENSION
    );
    let metadata = fs::metadata(&path);
    let exists = metadata.is_ok();
    let size = match metadata {
        Ok(attributes) => Some(attributes.len()),
        Err(_) => match overlay_size.parse::<ByteUnit>() {
            Ok(size) => Some(size.as_u64()),
            Err(error) => {
                report(
                    "Invalid size",
                    &format!("Invalid overlay_size {overlay_size}: {error}")
                );
                None
            }
        }
    };
    Some(StorageInfo { path, exists, size })
}

fn storage_dir(meta_file: &str, uid: u32) -> Option<String> {
    /*!
    Provide the directory firecracker-pilot stores the storage
    volumes of the instances of the given user in

    This is a directory below the home directory of the user the
    instance belongs to. Without a home directory the pilot uses
    the private meta data directory of that user, which is the
    directory the given meta data file is stored in
    !*/
    match user_home(uid) {
        Some(home) => Some(
            format!("{home}/{}", defaults::FIRECRACKER_OVERLAY_DIR)
        ),
        None => Path::new(meta_file).parent().map(
            |meta_dir| format!(
                "{}/{}", meta_dir.display(), defaults::FIRECRACKER_STORAGE_DIR
            )
        )
    }
}

fn instance_selector(name: &str) -> Option<&str> {
    /*!
    Provide the @NAME selector the given instance was started with

    The instance name is the name of the flake plus the selectors
    the application was called with. An instance of the
    application itself provides none
    !*/
    name.find('@').map(|position| &name[position..])
}

fn vm_status(vmid: &str) -> String {
    /*!
    Provide the status of the VM with the given VM ID

    The VM ID file contains the process ID of the firecracker
    process
    !*/
    process_status(vmid, &[defaults::FIRECRACKER_PROCESS_NAME])
}

fn sandbox_status(sandbox_id: &str) -> String {
    /*!
    Provide the status of the sandbox with the given sandbox ID

    The sandbox ID file contains the process ID of the bwrap
    process, or of the sudo process the helper runs in for a
    sandbox it creates, or of the helper itself for a sandbox of
    root whose mounts persist on the host
    !*/
    process_status(
        sandbox_id,
        &[
            defaults::BUBBLEWRAP_PROCESS_NAME, defaults::SUDO_PROCESS_NAME,
            defaults::HELPER_PROCESS_NAME
        ]
    )
}

fn process_status(id: &str, process_names: &[&str]) -> String {
    /*!
    Provide the status of the instance with the given ID

    The ID is expected to be the process ID of the instance.
    A process ID of zero indicates an instance which was
    created but never started. The name of the process is
    checked too, to not report a process which just reuses the
    ID of an already terminated instance as running
    !*/
    let pid = match id.parse::<u32>() {
        Ok(pid) => pid,
        Err(_) => return defaults::INSTANCE_UNKNOWN.to_string()
    };
    if pid == 0 {
        return defaults::INSTANCE_STOPPED.to_string()
    }
    let process_name_file = format!("{}/{}/comm", defaults::PROC_DIR, pid);
    match fs::read_to_string(process_name_file) {
        Ok(process_name) => {
            if process_names.contains(&process_name.trim()) {
                defaults::INSTANCE_RUNNING.to_string()
            } else {
                defaults::INSTANCE_STOPPED.to_string()
            }
        },
        Err(_) => defaults::INSTANCE_STOPPED.to_string()
    }
}

// PodmanState provides the container IDs podman reports as
// running. The information is read from podman only once per
// storage setup, the system wide one and the rootless one of
// the calling user
struct PodmanState {
    running: HashMap<bool, Option<Vec<String>>>,
    all: HashMap<bool, Option<Vec<String>>>
}

impl PodmanState {
    fn new() -> Self {
        PodmanState { running: HashMap::new(), all: HashMap::new() }
    }

    fn exists(&mut self, cid: &str, usermode: bool) -> bool {
        /*!
        Check if podman knows the container with the given cid,
        no matter if it runs or not

        If the containers cannot be looked up, the container is
        assumed to exist
        !*/
        match self.containers(usermode, true) {
            Some(cids) => is_known_container(cid, cids),
            None => true
        }
    }

    fn status(
        &mut self, cid: &str, uid: u32, usermode: bool, has_config: bool
    ) -> String {
        /*!
        Provide the status of the container with the given cid

        The container is looked up in the podman storage the
        flake uses. Without a flake config this storage is
        unknown. A rootless container of another user cannot be
        looked up either because its storage belongs to that
        user. In both cases the status stays unknown
        !*/
        if ! has_config {
            return defaults::INSTANCE_UNKNOWN.to_string()
        }
        if usermode && uid != get_current_uid() {
            return defaults::INSTANCE_UNKNOWN.to_string()
        }
        match self.containers(usermode, false) {
            Some(running_cids) => {
                if is_known_container(cid, running_cids) {
                    defaults::INSTANCE_RUNNING.to_string()
                } else {
                    defaults::INSTANCE_STOPPED.to_string()
                }
            },
            None => defaults::INSTANCE_UNKNOWN.to_string()
        }
    }

    fn containers(
        &mut self, usermode: bool, all: bool
    ) -> Option<&Vec<String>> {
        /*!
        Ask podman for the IDs of the running containers, or with
        all for the IDs of all containers

        Reading the podman storage setup can fail, e.g if there
        is no rootless setup for the calling user. In this case
        the containers cannot be looked up
        !*/
        let cache = if all { &mut self.all } else { &mut self.running };
        cache.entry(usermode).or_insert_with(|| {
            if let Err(error) = read_storage_conf(usermode) {
                report(
                    "Reading failed",
                    &format!("Failed to read podman storage setup: {error}")
                );
                return None
            }
            match container_ids(usermode, all) {
                Ok(container_ids) => Some(container_ids),
                Err(error) => {
                    report(
                        "Reading failed",
                        &format!("Failed to read containers: {error}")
                    );
                    None
                }
            }
        }).as_ref()
    }
}

fn ids_dir(engine: &str, usermode: bool) -> String {
    /*!
    Provide the directory the meta data files of the
    given engine are stored below
    !*/
    if engine == defaults::PODMAN_ENGINE {
        get_podman_ids_dir(usermode)
    } else if engine == defaults::BUBBLEWRAP_ENGINE {
        get_bubblewrap_ids_dir(usermode)
    } else {
        get_firecracker_ids_dir(usermode)
    }
}

fn id_extension(engine: &str) -> &'static str {
    /*!
    Provide the file name extension of the meta data
    files of the given engine
    !*/
    if engine == defaults::PODMAN_ENGINE {
        defaults::PODMAN_ID_EXTENSION
    } else if engine == defaults::BUBBLEWRAP_ENGINE {
        defaults::BUBBLEWRAP_ID_EXTENSION
    } else {
        defaults::FIRECRACKER_ID_EXTENSION
    }
}

fn user_name(uid: u32) -> String {
    /*!
    Name of the user with the given user ID
    !*/
    match get_user_by_uid(uid) {
        Some(user) => user.name().to_string_lossy().to_string(),
        None => uid.to_string()
    }
}

fn user_home(uid: u32) -> Option<String> {
    /*!
    Home directory of the user with the given user ID
    !*/
    get_user_by_uid(uid).map(
        |user| user.home_dir().to_string_lossy().to_string()
    )
}

fn show_as_table(engine: &str, instances: &[InstanceInfo], usermode: bool) {
    /*!
    Print instances as human readable table with a headline
    !*/
    println!(
        "Flake {} instances in {}", engine, ids_dir(engine, usermode)
    );
    println!();
    if instances.is_empty() {
        println!("No instance(s) found");
        return;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for instance in instances {
        let mut row = vec![
            instance.name.to_string(),
            instance.user.to_string(),
            short_id(&instance.id),
            instance.status.to_string(),
            output::column_value(instance.image.as_ref()),
            output::column_value(instance.config.as_ref()),
        ];
        if engine == defaults::FIRECRACKER_ENGINE {
            row.extend(
                vm_values(instance.vm.as_ref(), true).iter()
                    .map(|value| output::column_value(value.as_ref()))
            );
        }
        rows.push(row);
    }
    let columns: &[&str] = if engine == defaults::FIRECRACKER_ENGINE {
        &defaults::FLAKE_SHOW_VM_COLUMNS
    } else {
        &defaults::FLAKE_SHOW_COLUMNS
    };
    output::print_table(columns, &rows);
}

fn show_as_tree(engine: &str, instances: &[InstanceInfo], usermode: bool) {
    /*!
    Print instances as human readable trees with a headline, one
    tree per flake
    !*/
    println!(
        "Flake {} instances in {}", engine, ids_dir(engine, usermode)
    );
    println!();
    if instances.is_empty() {
        println!("No instance(s) found");
        return;
    }
    output::print_tree(&instance_trees(instances));
}

fn instance_trees(instances: &[InstanceInfo]) -> Vec<output::TreeNode> {
    /*!
    Tree representation of the given instances

    The instances are grouped by the flake they belong to, the
    flakes are sorted by name. Below each flake are its instances
    in the given order, see instance_tree()
    !*/
    let mut flakes: BTreeMap<&str, Vec<output::TreeNode>> = BTreeMap::new();
    for instance in instances {
        flakes.entry(flake_name(&instance.name))
            .or_default()
            .push(instance_tree(instance));
    }
    flakes.into_iter()
        .map(|(flake, children)| output::TreeNode::with_children(
            &output::paint(output::Style::Bold, flake), children
        ))
        .collect()
}

fn instance_tree(instance: &InstanceInfo) -> output::TreeNode {
    /*!
    Tree representation of an instance

    The node is the name of the instance and its status. Below it
    are the details of the instance as the table format shows
    them. Values which are not configured or cannot be read are
    left out. The volumes of a VM are listed below a node of their
    own, one per volume
    !*/
    let mut values = vec![
        ("user", Some(instance.user.to_string())),
        ("id", Some(short_id(&instance.id))),
        ("image", instance.image.clone()),
        ("config", instance.config.clone()),
    ];
    let vm = instance.vm.as_ref();
    let network = vm.and_then(|vm| vm.network.as_ref()).map(
        |network| match network.address {
            Some(address) => format!("{address} ({})", network.tap),
            None => network.tap.to_string()
        }
    );
    let storage = vm.and_then(|vm| vm.storage.as_ref()).map(|storage| {
        let size = storage.size.map(|size| ByteUnit::from(size).to_string());
        match (size, storage.exists) {
            (Some(size), true) => format!("{} ({size})", storage.path),
            (Some(size), false) => {
                format!("{} ({size}, not created yet)", storage.path)
            },
            (None, true) => storage.path.to_string(),
            (None, false) => format!("{} (not created yet)", storage.path)
        }
    });
    values.push(("network", network));
    values.push(("storage", storage));
    let mut children = output::fields(&values);
    let volumes = vm.map(|vm| vm.volumes.as_slice()).unwrap_or_default();
    if ! volumes.is_empty() {
        children.push(output::TreeNode::with_children(
            "volumes",
            volumes.iter()
                .map(|volume| output::TreeNode::new(&volume.to_string()))
                .collect()
        ));
    }
    output::TreeNode::with_children(
        &format!(
            "{} ({})", instance.name,
            output::paint(output::status_style(&instance.status), &instance.status)
        ),
        children
    )
}

fn vm_values(vm: Option<&VmInfo>, human_readable: bool) -> Vec<Option<String>> {
    /*!
    Provide the address, the TAP device, the volumes and the
    storage volume of a VM instance in the order of the columns
    of the show command. A value which is not configured is
    provided as None, as well as the path of a storage volume
    which does not exist (yet). The size of the storage volume is provided
    in bytes, or in a unit that suits the size if human_readable
    is set
    !*/
    let network = vm.and_then(|vm| vm.network.as_ref());
    let storage = vm.and_then(|vm| vm.storage.as_ref());
    vec![
        network.and_then(|network| network.address)
            .map(|address| address.to_string()),
        network.map(|network| network.tap.to_string()),
        vm.and_then(|vm| volume_list(&vm.volumes)),
        storage.filter(|storage| storage.exists)
            .map(|storage| storage.path.to_string()),
        storage.and_then(|storage| storage.size).map(
            |size| if human_readable {
                ByteUnit::from(size).to_string()
            } else {
                size.to_string()
            }
        )
    ]
}

fn volume_list(volumes: &[VolumeInfo]) -> Option<String> {
    /*!
    Table representation of the volumes attached to a VM. The
    volumes are listed the way they are configured, an instance
    without a volume provides no value
    !*/
    if volumes.is_empty() {
        return None
    }
    Some(
        volumes.iter()
            .map(VolumeInfo::to_string)
            .collect::<Vec<String>>()
            .join(&defaults::NFS_VOLUME_DELIMITER.to_string())
    )
}

fn short_id(id: &str) -> String {
    /*!
    Table representation of an instance ID. Like podman does,
    the container ID is shown abbreviated
    !*/
    if id.is_empty() {
        return defaults::FLAKE_LIST_NO_VALUE.to_string()
    }
    match id.char_indices().nth(defaults::FLAKE_SHOW_ID_LEN) {
        Some((offset, _)) => id[..offset].to_string(),
        None => id.to_string()
    }
}

fn show_as_csv(engine: &str, instances: &[InstanceInfo]) {
    /*!
    Print instances as comma separated values, machine readable.
    Values which could not be read from the flake config are
    printed as empty fields
    !*/
    let mut rows: Vec<Vec<String>> = Vec::new();
    for instance in instances {
        let mut row = vec![
            instance.name.to_string(),
            instance.user.to_string(),
            instance.id.to_string(),
            instance.status.to_string(),
            instance.image.as_deref().unwrap_or_default().to_string(),
            instance.config.as_deref().unwrap_or_default().to_string(),
        ];
        if engine == defaults::FIRECRACKER_ENGINE {
            row.extend(
                vm_values(instance.vm.as_ref(), false).into_iter()
                    .map(|value| value.unwrap_or_default())
            );
        }
        rows.push(row);
    }
    output::print_csv(&rows);
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use tempfile::tempdir;

    use crate::app_config::{AppConfig, AppFireCrackerEngine};
    use crate::network::NetworkInfo;
    use crate::volume::VolumeInfo;

    use super::{
        add_selector, add_vm_selectors, instance_exists, FlakeInstances,
        InstanceSelector, InstanceFlag,
        instance_selector, instance_trees, meta_dirs,
        storage_dir, storage_info, vm_values, InstanceInfo, PodmanState,
        StorageInfo, VmInfo
    };
    use crate::defaults;
    use crate::output::TreeNode;

    #[test]
    fn test_meta_dirs() {
        let ids_dir = tempdir().unwrap();
        let base = ids_dir.path().to_str().unwrap();
        for name in ["1000", "system_1001", "other", "system_x"] {
            fs::create_dir(format!("{base}/{name}")).unwrap();
        }
        // only the private directories of the users
        assert_eq!(
            vec![(1000, format!("{base}/1000"))], meta_dirs(base, false)
        );
        // along with the ones of root for the system wide flakes the
        // users started
        assert_eq!(
            vec![
                (1000, format!("{base}/1000")),
                (1001, format!("{base}/system_1001"))
            ],
            meta_dirs(base, true)
        );
    }

    fn volume(server: &str, host_path: &str, guest_path: &str) -> VolumeInfo {
        VolumeInfo {
            server: server.to_string(),
            host_path: host_path.to_string(),
            guest_path: guest_path.to_string()
        }
    }

    fn engine_section(overlay_size: Option<&str>) -> AppFireCrackerEngine {
        AppFireCrackerEngine {
            boot_args: None,
            overlay_size: overlay_size.map(|size| size.to_string()),
            rootfs_image_path: None,
            kernel_image_path: None,
            initrd_path: None,
            mem_size_mib: None,
            vcpu_count: None,
            cache_type: None,
            instance: None
        }
    }

    fn instance_info(vm: Option<VmInfo>) -> InstanceInfo {
        InstanceInfo {
            name: "myapp".to_string(),
            user: "root".to_string(),
            id: "42".to_string(),
            status: "running".to_string(),
            image: Some("leap".to_string()),
            config: Some("/usr/share/flakes/myapp.yaml".to_string()),
            vm
        }
    }

    #[test]
    fn test_instance_exists() {
        let tmp = tempdir().unwrap();
        let mut podman_state = PodmanState::new();
        let meta_file = tmp.path().join("myapp@one.vmid");
        let meta_file_name = meta_file.display().to_string();
        let exists = |podman_state: &mut PodmanState| instance_exists(
            &meta_file_name, defaults::FIRECRACKER_ENGINE, false, podman_state
        );
        // no meta data file
        assert!(! exists(&mut podman_state));
        // instance which is being created
        fs::write(&meta_file, "0").unwrap();
        assert!(! exists(&mut podman_state));
        // process which is not a VM
        fs::write(&meta_file, std::process::id().to_string()).unwrap();
        assert!(! exists(&mut podman_state));
        // running VM, a process named like the firecracker binary.
        // The process name is the name of the path it is executed
        // from, a symlink is used for it. A copy of the binary can
        // fail to execute with ETXTBSY while another test spawns a
        // process, which inherits the file descriptor the copy was
        // written with until it executes itself
        let firecracker = tmp.path().join(defaults::FIRECRACKER_PROCESS_NAME);
        std::os::unix::fs::symlink("/usr/bin/sleep", &firecracker).unwrap();
        let mut vm = std::process::Command::new(&firecracker)
            .arg("60").spawn().unwrap();
        fs::write(&meta_file, vm.id().to_string()).unwrap();
        // wait for the exec, the process name is set by it
        let comm = format!("/proc/{}/comm", vm.id());
        for _ in 0..100 {
            if fs::read_to_string(&comm).unwrap_or_default().trim()
                == defaults::FIRECRACKER_PROCESS_NAME
            {
                break
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(exists(&mut podman_state));
        // VM which has ended, its meta data was left behind
        vm.kill().unwrap();
        vm.wait().unwrap();
        assert!(! exists(&mut podman_state));
    }

    #[test]
    fn test_add_vm_selectors() {
        const IP_APP: &str = "172.16.0.2::172.16.0.1:255.255.255.0::eth0:off";
        const IP_THREE: &str = "172.16.0.3::172.16.0.1:255.255.255.0::eth0:off";
        let tmp = tempdir().unwrap();
        let config_file = tmp.path().join("myapp.yaml");
        let storage_dir = tmp.path().join("storage");
        fs::create_dir(&storage_dir).unwrap();
        for name in ["myapp@two.ext4", "myapp.ext4", "other@three.ext4"] {
            fs::write(storage_dir.join(name), "").unwrap();
        }
        let selectors = |resume: bool| {
            fs::write(&config_file, format!(
                "vm:\n  name: myapp\n  target_app_path: /usr/bin/myapp\n  \
                host_app_path: /usr/bin/myapp\n  runtime:\n    \
                resume: {resume}\n    firecracker:\n      \
                boot_args:\n        - ip={IP_APP}\n        \
                - nfs=172.16.0.1:/host:/guest\n      \
                instance:\n        \
                '@one':\n          boot_args: []\n        \
                '@three':\n          boot_args:\n            \
                - ip={IP_THREE}\n            \
                - nfs=172.16.0.1:/srv:/srv\n        \
                four:\n          boot_args:\n            - nfs=\n        \
                '@five':\n          boot_args:\n            - ip=off\n"
            )).unwrap();
            let app_conf = AppConfig::init_from_file(&config_file).unwrap();
            let mut instances = FlakeInstances::new("myapp");
            add_vm_selectors(
                &mut instances, "myapp", app_conf.vm.as_ref().unwrap(),
                storage_dir.to_str()
            );
            (
                instances.app,
                instances.selectors.into_values()
                    .collect::<Vec<InstanceSelector>>()
            )
        };
        // the instances with a section in the flake configuration
        // and the ones with a storage volume, no matter if the
        // flake is a resume flake or not. Only an instance with a
        // network setup or volumes of its own is flagged as such,
        // neither a network switched off, the empty nfs= option nor
        // the setup of the application count. An instance can have
        // none of the flags
        let expected_selectors = vec![
            InstanceSelector::new("@five"),
            InstanceSelector::new("@four"),
            InstanceSelector::new("@one"),
            InstanceSelector {
                network: true, volumes: true,
                ..InstanceSelector::new("@three")
            },
            InstanceSelector {
                storage: true, ..InstanceSelector::new("@two")
            },
        ];
        // the application itself has its storage volume, its
        // network setup and its volumes
        let expected = (
            InstanceSelector {
                network: true, storage: true, volumes: true,
                ..InstanceSelector::new("myapp")
            },
            expected_selectors
        );
        assert_eq!(selectors(true), expected);
        assert_eq!(selectors(false), expected);
    }

    #[test]
    fn test_instance_selector() {
        assert_eq!(None, instance_selector("myapp"));
        assert_eq!(Some("@one"), instance_selector("myapp@one"));
        // more than one selector is passed on as it was given
        assert_eq!(Some("@one@two"), instance_selector("myapp@one@two"));
    }


    #[test]
    fn test_add_selector() {
        let mut selectors = BTreeMap::new();
        for name in [
            "myapp@one", "myapp@one", "myapp@one@two", "myapp@a=b_c-d",
            // the instance of the application itself has no selector
            "myapp",
            // instances of other flakes
            "myapp2@one", "other@one", "mya@one",
            // selectors the pilot rejects
            "myapp@bad$name", "myapp@../one", "myapp@one two", "myapp@"
        ] {
            add_selector(
                &mut selectors, "myapp", name, Some(InstanceFlag::Running)
            );
        }
        assert_eq!(
            vec!["@a=b_c-d", "@one", "@one@two"],
            selectors.keys().cloned().collect::<Vec<String>>()
        );
        // the flags of an instance add up
        add_selector(
            &mut selectors, "myapp", "myapp@one", Some(InstanceFlag::Storage)
        );
        // an instance without a flag
        add_selector(&mut selectors, "myapp", "myapp@none", None);
        assert_eq!(selectors["@none"], InstanceSelector::new("@none"));
        assert_eq!(
            selectors["@one"],
            InstanceSelector {
                running: true, storage: true, ..InstanceSelector::new("@one")
            }
        );
        assert!(! selectors["@one@two"].storage);
    }

    #[test]
    fn test_instance_selector_representation() {
        let selector = InstanceSelector {
            running: true, storage: true, ..InstanceSelector::new("@one")
        };
        assert_eq!(selector.marked(), "@one(RS)");
        assert_eq!(selector.described(), "@one (running, storage)");
        let selector = InstanceSelector {
            running: true, network: true, storage: true, volumes: true,
            ..InstanceSelector::new("@two")
        };
        assert_eq!(selector.marked(), "@two(RNSV)");
        assert_eq!(
            selector.described(), "@two (running, network, storage, volumes)"
        );
        // an instance without any flag
        let selector = InstanceSelector::new("@some");
        assert_eq!(selector.marked(), "@some(-)");
        assert_eq!(selector.described(), "@some (-)");
    }


    #[test]
    fn test_instance_trees() {
        let mut vm_instance = instance_info(Some(VmInfo {
            network: Some(
                NetworkInfo {
                    address: Some("172.16.0.2".parse().unwrap()),
                    tap: "tap-myapp".to_string()
                }
            ),
            volumes: vec![
                volume("172.16.0.1", "/host", "/guest"),
                volume("172.16.0.1", "/other", "/mnt")
            ],
            storage: Some(
                StorageInfo {
                    path: "/storage/myapp@one.ext4".to_string(),
                    exists: false,
                    size: Some(10737418240)
                }
            )
        }));
        vm_instance.name = "myapp@one".to_string();
        vm_instance.status = "stopped".to_string();
        let mut other = instance_info(None);
        other.name = "abc".to_string();
        other.id = "0123456789abcdef".to_string();
        other.image = None;
        assert_eq!(
            instance_trees(&[instance_info(None), vm_instance, other]),
            vec![
                // flakes are sorted, the long ID is abbreviated, a
                // value which cannot be read is left out
                TreeNode::with_children("abc", vec![
                    TreeNode::with_children("abc (running)", vec![
                        TreeNode::new("user:   root"),
                        TreeNode::new("id:     0123456789ab"),
                        TreeNode::new(
                            "config: /usr/share/flakes/myapp.yaml"
                        ),
                    ]),
                ]),
                // instances of the same flake are grouped
                TreeNode::with_children("myapp", vec![
                    TreeNode::with_children("myapp (running)", vec![
                        TreeNode::new("user:   root"),
                        TreeNode::new("id:     42"),
                        TreeNode::new("image:  leap"),
                        TreeNode::new(
                            "config: /usr/share/flakes/myapp.yaml"
                        ),
                    ]),
                    TreeNode::with_children("myapp@one (stopped)", vec![
                        TreeNode::new("user:    root"),
                        TreeNode::new("id:      42"),
                        TreeNode::new("image:   leap"),
                        TreeNode::new(
                            "config:  /usr/share/flakes/myapp.yaml"
                        ),
                        TreeNode::new("network: 172.16.0.2 (tap-myapp)"),
                        TreeNode::new(
                            "storage: /storage/myapp@one.ext4 \
                            (10GiB, not created yet)"
                        ),
                        TreeNode::with_children("volumes", vec![
                            TreeNode::new("172.16.0.1:/host:/guest"),
                            TreeNode::new("172.16.0.1:/other:/mnt"),
                        ]),
                    ]),
                ]),
            ]
        );
    }

    #[test]
    fn test_vm_values() {
        let vm = VmInfo {
            network: Some(
                NetworkInfo {
                    address: Some("172.16.0.2".parse().unwrap()),
                    tap: "tap-myapp".to_string()
                }
            ),
            volumes: vec![
                volume("172.16.0.1", "/host", "/guest"),
                volume("172.16.0.1", "/other", "/mnt")
            ],
            storage: Some(
                StorageInfo {
                    path: "/root/.config/flakes/firecracker/storage/myapp.ext4"
                        .to_string(),
                    exists: true,
                    size: Some(21474836480)
                }
            )
        };
        let values = |size: &str| vec![
            Some("172.16.0.2".to_string()),
            Some("tap-myapp".to_string()),
            Some(
                "172.16.0.1:/host:/guest,172.16.0.1:/other:/mnt".to_string()
            ),
            Some(
                "/root/.config/flakes/firecracker/storage/myapp.ext4"
                    .to_string()
            ),
            Some(size.to_string())
        ];
        // the table shows the size in a unit that suits it, the
        // machine readable format provides it in bytes
        assert_eq!(values("20GiB"), vm_values(Some(&vm), true));
        assert_eq!(values("21474836480"), vm_values(Some(&vm), false));
        // a VM without a network, volumes and storage provides no
        // value, the same as an instance without a config
        assert_eq!(vec![None; 5], vm_values(Some(&VmInfo::default()), true));
        assert_eq!(vec![None; 5], vm_values(None, true));
        // the path of a storage volume which does not exist yet is
        // not shown, only the size it gets created with
        let vm = VmInfo {
            storage: Some(
                StorageInfo {
                    path: "/root/.config/flakes/firecracker/storage/myapp.ext4"
                        .to_string(),
                    exists: false,
                    size: Some(21474836480)
                }
            ),
            ..Default::default()
        };
        assert_eq!(
            vec![None, None, None, None, Some("20GiB".to_string())],
            vm_values(Some(&vm), true)
        );
    }

    #[test]
    fn test_storage_info() {
        let storage_dir = tempdir().unwrap();
        let storage_dir = storage_dir.path().to_str().unwrap();
        let path = format!("{storage_dir}/myapp@one.ext4");
        // an instance without an overlay_size has no storage volume
        assert!(
            storage_info(&engine_section(None), "myapp@one", storage_dir)
                .is_none()
        );
        // a volume which does not exist yet provides the size it
        // gets created with
        let storage = storage_info(
            &engine_section(Some("20GiB")), "myapp@one", storage_dir
        ).unwrap();
        assert_eq!(path, storage.path);
        assert!(! storage.exists);
        assert_eq!(Some(21474836480), storage.size);
        // an overlay_size which cannot be parsed provides no size
        let storage = storage_info(
            &engine_section(Some("twenty")), "myapp@one", storage_dir
        ).unwrap();
        assert_eq!(path, storage.path);
        assert_eq!(None, storage.size);
        // an existing volume provides the size of its file, no
        // matter what the overlay_size is set to
        fs::write(&path, [0; 42]).unwrap();
        let storage = storage_info(
            &engine_section(Some("20GiB")), "myapp@one", storage_dir
        ).unwrap();
        assert!(storage.exists);
        assert_eq!(Some(42), storage.size);
    }

    #[test]
    fn test_storage_dir() {
        // the volumes of a user with a home directory are stored
        // below that home directory
        assert_eq!(
            Some("/root/.config/flakes/firecracker/storage".to_string()),
            storage_dir("/tmp/flakes/0/myapp.vmid", 0)
        );
        // without a home directory the private meta data directory
        // of the user is used
        assert_eq!(
            Some("/tmp/flakes/4294967294/storage".to_string()),
            storage_dir("/tmp/flakes/4294967294/myapp.vmid", 4294967294)
        );
    }

    #[test]
    fn test_serialize_instance() {
        // the setup of a VM instance is provided along with the
        // information all instances provide
        let json = serde_json::to_string(
            &instance_info(Some(VmInfo::default()))
        ).unwrap();
        assert!(json.contains(r#""network":null"#));
        assert!(json.contains(r#""volumes":[]"#));
        assert!(json.contains(r#""storage":null"#));
        let json = serde_json::to_string(
            &instance_info(
                Some(
                    VmInfo {
                        storage: Some(
                            StorageInfo {
                                path: "/storage/myapp.ext4".to_string(),
                                exists: true,
                                size: Some(42)
                            }
                        ),
                        ..Default::default()
                    }
                )
            )
        ).unwrap();
        assert!(
            json.contains(
                r#""storage":{"path":"/storage/myapp.ext4","exists":true,"size":42}"#
            )
        );
        // a container instance provides none of it
        let json = serde_json::to_string(&instance_info(None)).unwrap();
        assert!(! json.contains("network"));
        assert!(! json.contains("volumes"));
        assert!(! json.contains("storage"));
    }
}
