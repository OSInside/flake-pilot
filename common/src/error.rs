//
// Copyright (c) 2023 Elektrobit Automotive GmbH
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
use std::process::{ExitCode, Output, Termination};
use crate::command::{CommandError, ProcessError};
use thiserror::Error;


#[derive(Debug, Error)]
pub enum FlakeError {
    /// The pilot tried to run a sub command and failed
    #[error("Failed to run {}", .0)]
    CommandError(#[from] CommandError),

    #[error("{kind}: {message}")]
    IOError {
        kind: String,
        message: String
    },

    /// IO operation pass through
    #[error(transparent)]
    IO(#[from] std::io::Error),

    /// MalformedJson pass through
    #[cfg(feature = "json")]
    #[error(transparent)]
    MalformedJson(#[from] serde_json::Error),

    /// Unknown command for resume mode
    #[error("Unknown command for resume mode, specify a target_app_path")]
    UnknownCommand,

    /// This flake instance is already running, the name of the
    /// instance is the name of the flake plus its @NAME selectors
    #[error(
        "Instance {} is already running, consider another @NAME argument", .0
    )]
    AlreadyRunning(String),

    /// A container image the flake needs is not present in the
    /// podman storage the flake runs in and could not be pulled
    #[error(
        "Container image '{image}' not found in the {storage} \
        and pulling it failed: {reason}. Make the image available \
        in this storage, e.g. by calling 'flake-ctl podman pull --uri \
        {image}' as the user the storage belongs to"
    )]
    ContainerImageNotFound {
        image: String,
        storage: String,
        reason: String
    },

    /// The podman storage the flake runs in could not be asked
    /// for a container image the flake needs
    #[error(
        "Looking up container image '{image}' in the {storage} \
        failed: {reason}"
    )]
    ContainerImageLookupFailed {
        image: String,
        storage: String,
        reason: String
    },

    /// Provisioning not support for standard users
    #[error("Provisioning not supported for standard users")]
    ProvisioningNotSupported,

    #[error("Datasync failed, for details recall with PILOT_DEBUG=1")]
    SyncFailed,

    /// The registration of the calling program is missing or invalid
    #[error("{}", .0)]
    InvalidRegistration(String),

    /// OperationError pass through
    #[error("{}", .0)]
    OperationError(#[from] OperationError)
}

#[derive(Debug, Error)]
pub enum OperationError {
    #[error("Max retries exceeded, for details recall with PILOT_DEBUG=1")]
    MaxTriesExceeded
}

impl FlakeError {
    pub fn title(&self) -> String {
        /*!
        Short description of the kind of the error, used as the
        title of the error report, see report::report_error()
        !*/
        match self {
            FlakeError::CommandError(_) => "Command failed".to_string(),
            FlakeError::IOError { kind, .. } => humanize(kind),
            FlakeError::IO(error) => humanize(&format!("{:?}", error.kind())),
            #[cfg(feature = "json")]
            FlakeError::MalformedJson(_) => "Malformed JSON".to_string(),
            FlakeError::UnknownCommand => "Unknown command".to_string(),
            FlakeError::AlreadyRunning(_) => "Already running".to_string(),
            FlakeError::ContainerImageNotFound { .. } =>
                "Container image not found".to_string(),
            FlakeError::ContainerImageLookupFailed { .. } =>
                "Container image lookup failed".to_string(),
            FlakeError::ProvisioningNotSupported =>
                "Provisioning not supported".to_string(),
            FlakeError::SyncFailed => "Data sync failed".to_string(),
            FlakeError::InvalidRegistration(_) =>
                "Invalid registration".to_string(),
            FlakeError::OperationError(_) => "Operation failed".to_string(),
        }
    }

    pub fn message(&self) -> String {
        /*!
        The error message without the kind already in the title
        !*/
        match self {
            FlakeError::IOError { message, .. } => message.clone(),
            _ => self.to_string(),
        }
    }
}

fn humanize(kind: &str) -> String {
    /*!
    Turn an error kind like FileNotFound or "Mkdir failed" into
    a title like "File not found" or "Mkdir failed"
    !*/
    if kind.contains(' ') {
        let mut chars = kind.chars();
        return match chars.next() {
            Some(first) => first.to_uppercase().chain(chars).collect(),
            None => String::new(),
        }
    }
    let chars: Vec<char> = kind.chars().collect();
    let mut title = String::new();
    for (index, char) in chars.iter().enumerate() {
        let previous = index.checked_sub(1).map(|index| chars[index]);
        let next = chars.get(index + 1);
        let next_lower = next.is_some_and(|next| next.is_lowercase());
        let word_start = char.is_uppercase() && previous.is_some_and(
            |previous| previous.is_lowercase()
                || (previous.is_uppercase() && next_lower)
        );
        if word_start {
            title.push(' ');
        }
        // Keep acronyms like NFS, lowercase the start of other words
        if word_start && ! next.is_some_and(|next| next.is_uppercase()) {
            title.extend(char.to_lowercase());
        } else {
            title.push(*char);
        }
    }
    title
}

impl Termination for FlakeError {
    /// A failed sub command will forward its error code
    ///
    /// All other errors are represented as Failure
    fn report(self) -> std::process::ExitCode {
        match self {
            FlakeError::CommandError(
                CommandError {
                    base: ProcessError::ExecutionError(Output { status, .. }),
                    ..
                }
            ) => match status.code() {
                Some(code) => (code as u8).into(),
                None => ExitCode::FAILURE,
            },
            _ => ExitCode::FAILURE,
        }
    }
}


#[cfg(test)]
mod tests {
    use super::{FlakeError, humanize};

    #[test]
    fn test_humanize() {
        assert_eq!(humanize("FileNotFound"), "File not found");
        assert_eq!(humanize("NFSServerNotRunning"), "NFS server not running");
        assert_eq!(humanize("InvalidUserName"), "Invalid user name");
        assert_eq!(humanize("PermissionDenied"), "Permission denied");
        assert_eq!(humanize("call failed"), "Call failed");
        assert_eq!(humanize("Mkdir failed"), "Mkdir failed");
    }

    #[test]
    fn test_io_error_message() {
        let error = FlakeError::IOError {
            kind: "FileNotFound".to_string(),
            message: "firecracker not found".to_string()
        };
        assert_eq!(error.to_string(), "FileNotFound: firecracker not found");
        assert_eq!(error.title(), "File not found");
        assert_eq!(error.message(), "firecracker not found");
    }

    #[test]
    fn test_container_image_not_found_message() {
        let error = FlakeError::ContainerImageNotFound {
            image: "myimage".to_string(),
            storage: "system wide podman storage (storage.conf: \
                /etc/flakes/storage.conf, graphroot: /var/lib/podman/storage, \
                additional image stores: /usr/lib/podman/storage)".to_string(),
            reason: "access denied".to_string()
        };
        assert_eq!(
            "Container image 'myimage' not found in the system wide \
            podman storage (storage.conf: /etc/flakes/storage.conf, \
            graphroot: /var/lib/podman/storage, additional image stores: \
            /usr/lib/podman/storage) and pulling it failed: access denied. \
            Make the image available in this storage, e.g. by calling \
            'flake-ctl podman pull --uri myimage' as the user the storage \
            belongs to",
            error.to_string()
        );
    }
}
