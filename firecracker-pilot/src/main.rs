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

#[cfg(test)]
pub mod tests;

use std::process::{ExitCode, Termination};

use config::load_config;
use env_logger::Env;
use flakes::error::FlakeError;
use flakes::registration;
use flakes::report::report_error;

pub mod firecracker;
pub mod defaults;
pub mod config;

fn main() -> ExitCode {
    // Called as the watcher of a VM which keeps running after the
    // pilot has ended. The registration is not needed for it
    if let Ok(request) = std::env::var(defaults::VM_WATCH_ENV) {
        return firecracker::watch_vm(&request)
    }
    setup_logger();
    // load config now so we can terminate early if the config is invalid
    if let Err(err) = load_config() {
        report_error(&err);
        return err.report()
    }

    let result = run();

    match result {
        Ok(exit_code) => exit_code,
        Err(err) => {
            report_error(&err);
            err.report()
        },
    }
}

fn run() -> Result<ExitCode, FlakeError> {
    let program_name = registration::program_name();

    let identifier = firecracker::create(&program_name)?;
    let vm_id_file = identifier.1.clone();
    let result = firecracker::start(&program_name, identifier);
    if result.is_err() {
        // A VM which could not be started leaves no meta data behind
        firecracker::discard_unstarted_instance(&vm_id_file);
    }
    result
}

fn setup_logger() {
    let env = Env::default()
        .filter_or("FLAKE_LOG_LEVEL", "debug")
        .write_style_or("FLAKE_LOG_STYLE", "never");

    env_logger::init_from_env(env);
}
