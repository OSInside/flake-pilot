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
#[macro_use]
extern crate log;

use env_logger::Env;
use std::process::{exit, ExitCode};

pub mod cli;
pub mod podman;
pub mod firecracker;
pub mod app;
pub mod app_config;
pub mod build;
pub mod defaults;
pub mod fetch;
pub mod image;
pub mod instance;
pub mod network;
pub mod oci;
pub mod output;
pub mod setup;
pub mod storage;
pub mod volume;

use flakes::config::get_flakes_dir;
use flakes::error::FlakeError;
use flakes::report::{report, report_error};
use flakes::terminal::{self, Stream};
use flakes::lookup::Lookup;
use flakes::registration::basename;
use flakes::user::{User, mkdir};
use uzers::get_current_uid;
use std::fs;

#[tokio::main]
async fn main() -> ExitCode {
    let args = cli::parse_args();

    output::init_color(args.color);
    setup_logger();

    match run(args).await {
        Ok(exit_code) => exit_code,
        Err(error) => {
            report_error(&error);
            ExitCode::FAILURE
        }
    }
}

async fn run(args: cli::Cli) -> Result<ExitCode, FlakeError> {
    // In user mode only resources of the calling user are touched
    let user = usermode();

    match &args.command {
        // init
        cli::Commands::Init { force } => {
            // The setup this command creates is a precondition
            // for the other commands. It is therefore created
            // before the flake registry directory is expected
            // to exist
            if ! setup::init(user, *force) {
                return Ok(ExitCode::FAILURE)
            }
        },
        // instance selectors for the shell completion. Called on
        // every completion, therefore nothing is created here
        cli::Commands::Selectors { app } => {
            instance::show_selectors(app, user);
        },
        // list
        cli::Commands::List { format } => {
            init_flakes_dir(user)?;
            app::list(user, *format);
        },
        // firecracker engine
        cli::Commands::Firecracker { command } => {
            // Building an image does not touch the registry
            if ! matches!(command, cli::Firecracker::Build { .. }) {
                init_flakes_dir(user)?;
            }
            match &command {
                // pull
                cli::Firecracker::Pull {
                    name, kis_image, rootfs, kernel, initrd, force
                } => {
                    if ! kis_image.is_none() {
                        exit(
                            firecracker::pull_kis_image(
                                name, kis_image.as_ref(), *force, user
                            ).await
                        );
                    } else {
                        exit(
                            firecracker::pull_component_image(
                                name, rootfs.as_ref(), kernel.as_ref(),
                                initrd.as_ref(), *force, user
                            ).await
                        );
                    }
                },
                // build
                cli::Firecracker::Build {
                    kiwi_image, outfile, boxbuild
                } => {
                    exit(
                        build::build_image(
                            &build::KIS_IMAGE,
                            kiwi_image, outfile, boxbuild, user
                        )
                    );
                },
                // register
                cli::Firecracker::Register {
                    vm, app, target, overlay_size, resume,
                    force_vsock, user: guest_user, pilot_option, force
                } => {
                    // Sanity check: Registering requires the pilot
                    // of this engine and its registration template
                    if ! app_config::template_exists(
                        defaults::FLAKE_TEMPLATE_FIRECRACKER,
                        defaults::FLAKE_PACKAGE_FIRECRACKER
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                    // Sanity check: The user name is passed to the
                    // guest on the kernel commandline of the VM
                    if let Some(guest_user) = guest_user {
                        if ! Lookup::is_safe_user_name(guest_user) {
                            report(
                                "Invalid argument",
                                &format!(
                                    "Invalid user name '{guest_user}': \
                                    expected up to 32 characters out of \
                                    [A-Za-z0-9._-], starting with [A-Za-z_]"
                                )
                            );
                            return Ok(ExitCode::FAILURE)
                        }
                    }
                    if *force {
                        app::remove(
                            app,
                            defaults::FIRECRACKER_PILOT,
                            user,
                            true,
                            *force
                        );
                    }
                    if app::init(Some(app), user) {
                        let mut ok = app::register(
                            Some(app), target.as_ref(),
                            defaults::FIRECRACKER_PILOT,
                            user
                        );
                        if ok {
                            ok = app::create_vm_config(
                                vm,
                                Some(app),
                                target.as_ref(),
                                overlay_size.as_ref(),
                                *resume,
                                *force_vsock,
                                guest_user.as_ref(),
                                pilot_option.as_ref().cloned(),
                                user,
                            );
                        }
                        if ! ok {
                            app::remove(
                                app, defaults::FIRECRACKER_PILOT,
                                user,
                                true,
                                *force
                            );
                            return Ok(ExitCode::FAILURE)
                        }
                    } else {
                        return Ok(ExitCode::FAILURE)
                    }
                },
                // show
                cli::Firecracker::Show { format } => {
                    instance::show(
                        defaults::FIRECRACKER_ENGINE, user, *format
                    );
                },
                // network
                cli::Firecracker::Network { command } => {
                    match &command {
                        // init
                        cli::Network::Init {
                            outgoing_interface, host_resolver, host_dhcp,
                            egress_deny, egress_allow
                        } => {
                            if ! network::init(
                                outgoing_interface.as_deref(),
                                flakes::network::HostServices {
                                    resolver: *host_resolver,
                                    dhcp: *host_dhcp
                                },
                                egress_deny,
                                egress_allow,
                                user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        },
                        // add
                        cli::Network::Add {
                            app, instance, user: tap_user
                        } => {
                            if ! network::add(
                                app, instance.as_ref(), tap_user.as_ref(), user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        },
                        // remove
                        cli::Network::Remove {
                            app, instance, user: tap_user
                        } => {
                            if ! network::remove(
                                app, instance.as_ref(), tap_user.as_ref(), user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        },
                        // cleanup
                        cli::Network::Cleanup => {
                            if ! network::cleanup() {
                                return Ok(ExitCode::FAILURE)
                            }
                        }
                    }
                },
                // volume
                cli::Firecracker::Volume { command } => {
                    match &command {
                        cli::Volume::Export { path, app, instance } => {
                            if ! firecracker::export_volume(
                                path, app, instance.as_ref(), user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        },
                        cli::Volume::Release { path, app, instance } => {
                            if ! firecracker::release_volume(
                                path, app.as_ref(), instance.as_ref(), user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        },
                        cli::Volume::Add { app, volume, instance } => {
                            if ! volume::add(
                                app, volume, instance.as_ref(), user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        },
                        cli::Volume::Remove { app, volume, instance } => {
                            if ! volume::remove(
                                app, volume, instance.as_ref(), user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        }
                    }
                },
                // storage
                cli::Firecracker::Storage { command } => {
                    match &command {
                        cli::Storage::Resize { app, instance, size } => {
                            if ! storage::resize(
                                app, instance.as_ref(), size, user
                            ) {
                                return Ok(ExitCode::FAILURE)
                            }
                        }
                    }
                },
                // remove
                cli::Firecracker::Remove { vm, app, force } => {
                    // Sanity check: A registration which is still
                    // in use must not be removed
                    if ! app::remove_allowed(
                        app.as_ref(), vm.as_ref(),
                        defaults::FIRECRACKER_ENGINE, user
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                    if let Some(app) = app {
                        if ! app::remove(
                            app,
                            defaults::FIRECRACKER_PILOT,
                            user,
                            false,
                            *force
                        ) {
                            return Ok(ExitCode::FAILURE)
                        }
                        // The meta data of the instances of the
                        // flake is only deleted along with it
                        if ! instance::remove_vm_meta_data(
                            &basename(app), user
                        ) {
                            return Ok(ExitCode::FAILURE)
                        }
                    }
                    if ! vm.is_none() && ! app::purge(
                        vm.as_ref().map(String::as_str).unwrap(),
                        defaults::FIRECRACKER_PILOT,
                        user
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                }
            }
        },
        // bubblewrap engine
        cli::Commands::Bubblewrap { command } => {
            init_flakes_dir(user)?;
            match &command {
                // register
                cli::Bubblewrap::Register {
                    rootfs, app, target, opt, no_opt, pilot_option, force
                } => {
                    // Sanity check: Registering requires the pilot
                    // of this engine and its registration template
                    if ! app_config::template_exists(
                        defaults::FLAKE_TEMPLATE_BUBBLEWRAP,
                        defaults::FLAKE_PACKAGE_BUBBLEWRAP
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                    if *force {
                        app::remove(
                            app,
                            defaults::BUBBLEWRAP_PILOT,
                            user,
                            true,
                            *force
                        );
                    }
                    if app::init(Some(app), user) {
                        let mut ok = app::register(
                            Some(app), target.as_ref(),
                            defaults::BUBBLEWRAP_PILOT,
                            user
                        );
                        if ok {
                            ok = app::create_sandbox_config(
                                rootfs,
                                Some(app),
                                target.as_ref(),
                                opt.as_ref().cloned(),
                                no_opt.as_ref().cloned(),
                                pilot_option.as_ref().cloned(),
                                user,
                            );
                        }
                        if ! ok {
                            app::remove(
                                app, defaults::BUBBLEWRAP_PILOT,
                                user,
                                true,
                                *force
                            );
                            return Ok(ExitCode::FAILURE)
                        }
                    } else {
                        return Ok(ExitCode::FAILURE)
                    }
                },
                // show
                cli::Bubblewrap::Show { format } => {
                    instance::show(defaults::BUBBLEWRAP_ENGINE, user, *format);
                },
                // remove
                cli::Bubblewrap::Remove { app, force } => {
                    // Sanity check: A registration which is still
                    // in use must not be removed
                    if ! app::remove_allowed(
                        Some(app), None,
                        defaults::BUBBLEWRAP_ENGINE, user
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                    if ! app::remove(
                        app,
                        defaults::BUBBLEWRAP_PILOT,
                        user,
                        false,
                        *force
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                }
            }
        },
        // podman engine
        cli::Commands::Podman { command } => {
            // Building an image does not touch the registry
            if ! matches!(command, cli::Podman::Build { .. }) {
                init_flakes_dir(user)?;
            }
            match &command {
                // build
                cli::Podman::Build {
                    kiwi_image, outfile, boxbuild
                } => {
                    exit(
                        build::build_image(
                            &build::CONTAINER_IMAGE,
                            kiwi_image, outfile, boxbuild, user
                        )
                    );
                },
                // pull
                cli::Podman::Pull { uri, use_addon_store } => {
                    if ! addon_store_allowed(*use_addon_store, user) {
                        return Ok(ExitCode::FAILURE)
                    }
                    exit(podman::pull(uri, user, *use_addon_store));
                },
                // load
                cli::Podman::Load { oci, use_addon_store } => {
                    if ! addon_store_allowed(*use_addon_store, user) {
                        return Ok(ExitCode::FAILURE)
                    }
                    exit(podman::load(oci, user, *use_addon_store));
                },
                // export
                cli::Podman::Export { container, oci, directory, force } => {
                    // The arguments are mutually exclusive and one
                    // of them is required
                    let exported = match (container, oci) {
                        (Some(container), _) => podman::export(
                            container, directory, *force, user
                        ),
                        (_, Some(oci)) => podman::export_oci(
                            oci, directory, *force
                        ),
                        (None, None) => false
                    };
                    if ! exported {
                        return Ok(ExitCode::FAILURE)
                    }
                },
                // reset
                cli::Podman::Reset { app, instance } => {
                    if ! podman::reset(app, instance.as_ref(), user) {
                        return Ok(ExitCode::FAILURE)
                    }
                },
                // register
                cli::Podman::Register {
                    container, app, target, base,
                    layer, resume, attach,
                    opt, pilot_option, info, force
                } => {
                    if *info {
                        podman::print_container_info(container);
                    } else {
                        // Sanity check: Registering requires the pilot
                        // of this engine and its registration template
                        if ! app_config::template_exists(
                            defaults::FLAKE_TEMPLATE_CONTAINER,
                            defaults::FLAKE_PACKAGE_CONTAINER
                        ) {
                            return Ok(ExitCode::FAILURE)
                        }
                        if *force {
                            app::remove(
                                app.as_ref().map(String::as_str).unwrap(),
                                defaults::PODMAN_PILOT,
                                user,
                                true,
                                *force
                            );
                        }
                        if app::init(app.as_ref(), user) {
                            let mut ok = app::register(
                                app.as_ref(), target.as_ref(),
                                defaults::PODMAN_PILOT,
                                user
                            );
                            if ok {
                                ok = app::create_container_config(
                                    container,
                                    app.as_ref(),
                                    target.as_ref(),
                                    base.as_ref(),
                                    layer.as_ref().cloned(),
                                    *resume,
                                    *attach,
                                    user,
                                    opt.as_ref().cloned(),
                                    pilot_option.as_ref().cloned(),
                                );
                            }
                            if ! ok {
                                app::remove(
                                    app.as_ref().map(String::as_str).unwrap(),
                                    defaults::PODMAN_PILOT,
                                    user,
                                    true,
                                    *force
                                );
                                return Ok(ExitCode::FAILURE)
                            }
                        } else {
                            return Ok(ExitCode::FAILURE)
                        }
                    }
                },
                // images
                cli::Podman::Images { format } => {
                    if ! image::images(user, *format) {
                        return Ok(ExitCode::FAILURE)
                    }
                },
                // show
                cli::Podman::Show { format } => {
                    instance::show(defaults::PODMAN_ENGINE, user, *format);
                },
                // remove
                cli::Podman::Remove { container, app, force } => {
                    // Sanity check: A registration which is still
                    // in use must not be removed
                    if ! app::remove_allowed(
                        app.as_ref(), container.as_ref(),
                        defaults::PODMAN_ENGINE, user
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                    if ! app.is_none() && ! app::remove(
                        app.as_ref().map(String::as_str).unwrap(),
                        defaults::PODMAN_PILOT,
                        user,
                        false,
                        *force
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                    if ! container.is_none() && ! app::purge(
                        container.as_ref().map(String::as_str).unwrap(),
                        defaults::PODMAN_PILOT,
                        user
                    ) {
                        return Ok(ExitCode::FAILURE)
                    }
                }
            }
        },
    }
    Ok(ExitCode::SUCCESS)
}

fn usermode() -> bool {
    /*!
    Check if the command should operate on the resources of the
    calling user only. The mode is detected from the caller. Only
    the root user manages the system wide setup, every other user
    operates on its own registry in rootless mode
    !*/
    get_current_uid() != 0
}

fn addon_store_allowed(use_addon_store: bool, usermode: bool) -> bool {
    /*!
    Check if the add-on store can be used. It is the additional
    image store of the system wide podman setup and belongs to root
    !*/
    if use_addon_store && usermode {
        report(
            "Permission denied",
            "The add-on store can only be used as root"
        );
        return false
    }
    true
}

fn init_flakes_dir(usermode: bool) -> Result<(), FlakeError> {
    /*!
    Create the directory the flake registrations are stored in
    !*/
    let flakes_dir = get_flakes_dir(usermode);
    let created = if usermode {
        // The user flake registry belongs to the calling user and
        // is therefore created with the privileges of that user
        fs::create_dir_all(&flakes_dir).map_err(|error| error.to_string())
    } else {
        // The flake registry is read by the pilots to learn how to
        // run an application. It is therefore only writable by root
        mkdir(&flakes_dir, "755", User::ROOT)
            .map_err(|error| error.message())
    };
    created.map_err(|reason| FlakeError::IOError {
        kind: "Mkdir failed".to_string(),
        message: format!(
            "Failed to create the flake registry {flakes_dir}: {reason}"
        )
    })
}

fn setup_logger() {
    /*!
    Set up the log messages, which are written to stderr

    The messages are colored the same way the output is, decided
    for stderr, see terminal::is_colored(). The FLAKE_LOG_STYLE
    environment variable takes precedence, it accepts the auto,
    always and never styles of env_logger
    !*/
    let style = if terminal::is_colored(Stream::Stderr) {
        "always"
    } else {
        "never"
    };
    let env = Env::default()
        .filter_or("FLAKE_LOG_LEVEL", "info")
        .write_style_or("FLAKE_LOG_STYLE", style);

    env_logger::init_from_env(env);
}
