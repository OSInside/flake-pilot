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
use std::fs::{self, File, OpenOptions};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::process::Command;
use ubyte::ByteUnit;
use uzers::get_current_uid;
use flakes::lookup::Lookup;

use crate::defaults;
use crate::instance::{vm_instance_stopped, vm_storage_file};
use crate::network::{get_app_basename, get_instance_name};
use flakes::report::report;

// SizeRequest is the new size of a storage volume as it is given
// to 'firecracker storage resize'
#[derive(Debug, PartialEq)]
pub enum SizeRequest {
    /// The volume gets this size in bytes
    Fixed(u64),
    /// The volume grows by this number of bytes
    Grow(u64),
}

impl SizeRequest {
    pub fn new_size(&self, current_size: u64) -> Option<u64> {
        /*!
        Provide the size in bytes the volume of the given current
        size is resized to. None if it exceeds the possible size
        !*/
        match self {
            SizeRequest::Fixed(size) => Some(*size),
            SizeRequest::Grow(size) => current_size.checked_add(*size)
        }
    }
}

pub fn resize(
    app: &str, instance: Option<&String>, size: &str, usermode: bool
) -> bool {
    /*!
    Resize the storage volume of the given VM instance of the
    calling user and keep its contents

    firecracker-pilot creates the storage volume as an ext4
    filesystem image on the first start of an instance whose
    flake is registered with an overlay_size. The volume is not
    resized by the pilot if the overlay_size changes later. This
    is done here: the filesystem gets checked, the volume file
    extended and the filesystem grown to the new size of the
    file. Shrinking is not supported.

    The instance must not run while its volume is resized. The
    filesystem is checked and grown in any case, even if the
    volume already has the requested size. This completes a
    resize which was interrupted after the file was extended
    !*/
    let size_request = match parse_size(size) {
        Ok(size_request) => size_request,
        Err(error) => {
            report("Invalid size", &format!("Invalid size {size:?}: {error}"));
            return false
        }
    };
    let name = match instance_name(app, instance) {
        Some(name) => name,
        None => return false
    };
    let storage_file = match vm_storage_file(&name, usermode) {
        Some(storage_file) => storage_file,
        None => {
            report(
                "Not found",
                &format!("Failed to find the storage location of {name}")
            );
            return false
        }
    };

    // Sanity check: The filesystem of a running instance is in use
    // and must not be modified from the outside
    if ! vm_instance_stopped(&name, usermode) {
        report(
            "Instance running",
            &format!(
                "The instance {name} is running or its status is unknown\n\
                Please stop the instance before resizing its storage"
            )
        );
        return false
    }

    let storage = match open_storage(&storage_file) {
        Some(storage) => storage,
        None => return false
    };
    let current_size = match storage.metadata() {
        Ok(attributes) => attributes.len(),
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to read: {storage_file}: {error}")
            );
            return false
        }
    };
    let new_size = match size_request.new_size(current_size) {
        Some(new_size) => new_size,
        None => {
            report(
                "Invalid size",
                &format!("The requested size {size} exceeds the possible size")
            );
            return false
        }
    };
    if new_size < current_size {
        report(
            "Invalid size",
            &format!(
                "Shrinking is not supported: the storage of {name} has {} \
                ({current_size} bytes), the requested size is {} \
                ({new_size} bytes)",
                ByteUnit::from(current_size), ByteUnit::from(new_size)
            )
        );
        return false
    }

    // resize2fs refuses to grow a filesystem which was not checked
    // since it was last mounted
    info!("Checking filesystem of {storage_file}");
    if ! check_filesystem(&storage_file) {
        return false
    }
    if new_size > current_size {
        info!(
            "Resizing {storage_file} from {} to {}",
            ByteUnit::from(current_size), ByteUnit::from(new_size)
        );
        // The file is extended sparse, the new space is
        // allocated once the VM writes to it
        if let Err(error) = storage.set_len(new_size) {
            report(
                "Storage resize failed",
                &format!("Failed to resize: {storage_file}: {error}")
            );
            return false
        }
    } else {
        info!(
            "{storage_file} already has the size {}",
            ByteUnit::from(new_size)
        );
    }
    drop(storage);
    info!("Growing filesystem of {storage_file}");
    grow_filesystem(&storage_file)
}

pub fn parse_size(size: &str) -> Result<SizeRequest, String> {
    /*!
    Parse the given size of a storage volume

    A size with a leading '+' is the number of bytes the volume
    grows by, any other size is the size the volume gets. The size
    is parsed the same way as the overlay_size of a flake, which
    firecracker-pilot creates the volume with. It takes the
    suffixes KiB/MiB/GiB/TiB (1024) or KB/MB/GB/TB (1000). A size
    without a suffix is given in bytes
    !*/
    if size.starts_with('-') {
        return Err("shrinking is not supported".to_string())
    }
    let (grow, value) = match size.strip_prefix('+') {
        Some(value) => (true, value),
        None => (false, size)
    };
    let bytes = value.parse::<ByteUnit>()
        .map_err(
            |error| format!(
                "{error}. Optional suffixes: \
                KiB/MiB/GiB/TiB (1024) or KB/MB/GB/TB (1000)"
            )
        )?
        .as_u64();
    // ByteUnit saturates instead of failing on an overflow
    if bytes == u64::MAX {
        return Err("the size exceeds the possible size".to_string())
    }
    if grow {
        Ok(SizeRequest::Grow(bytes))
    } else if bytes == 0 {
        Err("the size must be greater than zero".to_string())
    } else {
        Ok(SizeRequest::Fixed(bytes))
    }
}

fn instance_name(app: &str, instance: Option<&String>) -> Option<String> {
    /*!
    Provide the name of the given instance of the application

    The instance name is the name of the flake plus the @NAME
    selector the application is called with. It becomes part of
    the file name of the storage volume, therefore the selector
    has to pass the same check the pilot applies to it
    !*/
    let app_basename = get_app_basename(app)?;
    match instance {
        Some(instance) => {
            let instance = get_instance_name(instance);
            if ! Lookup::is_safe_instance_name(&instance) {
                report(
                    "Invalid argument",
                    &format!(
                        "The instance name {instance} contains characters \
                        which are not allowed. Only alphanumeric characters \
                        and the characters '=', '_' and '-' can be used"
                    )
                );
                return None
            }
            Some(format!("{app_basename}{instance}"))
        },
        None => Some(app_basename)
    }
}

fn open_storage(storage_file: &str) -> Option<File> {
    /*!
    Open the given storage volume for writing

    The volume must be a regular file of the calling user. It is
    stored in the home directory of the user and a symbolic link
    placed there is not followed
    !*/
    let storage = match OpenOptions::new()
        .write(true)
        .custom_flags(libc::O_NOFOLLOW)
        .open(storage_file)
    {
        Ok(storage) => storage,
        Err(error) => {
            let attributes = fs::symlink_metadata(storage_file);
            if attributes.is_err() {
                report(
                    "Not found",
                    &format!(
                        "No storage found at {storage_file}\n\
                        The storage is created on the first start of an \
                        instance whose flake is registered with an \
                        overlay_size"
                    )
                );
            } else if attributes.is_ok_and(|a| a.file_type().is_symlink()) {
                report(
                    "Invalid path",
                    &format!(
                        "Storage {storage_file} is a symbolic link, which is \
                        not followed"
                    )
                );
            } else {
                report(
                    "Reading failed",
                    &format!("Failed to open: {storage_file}: {error}")
                );
            }
            return None
        }
    };
    match storage.metadata() {
        Ok(attributes) => {
            if ! attributes.is_file() {
                report(
                    "Invalid path",
                    &format!("Storage {storage_file} is not a regular file")
                );
                return None
            }
            if attributes.uid() != get_current_uid() {
                report(
                    "Permission denied",
                    &format!(
                        "Storage {storage_file} does not belong to the \
                        calling user"
                    )
                );
                return None
            }
        },
        Err(error) => {
            report(
                "Reading failed",
                &format!("Failed to read: {storage_file}: {error}")
            );
            return None
        }
    }
    Some(storage)
}

fn check_filesystem(storage_file: &str) -> bool {
    /*!
    Check the filesystem of the given storage volume

    Problems which can be fixed without a question are fixed. This
    is reported by e2fsck with the exit code 1 and is not an error.
    Any other problem has to be fixed by an e2fsck call of the user
    !*/
    let mut e2fsck = Command::new(defaults::E2FSCK_TOOL);
    e2fsck.arg("-f").arg("-p").arg(storage_file);
    debug!("{:?} {:?}", e2fsck.get_program(), e2fsck.get_args());
    let output = match e2fsck.output() {
        Ok(output) => output,
        Err(error) => {
            report(
                "Command failed",
                &format!("Failed to call {}: {error}", defaults::E2FSCK_TOOL)
            );
            return false
        }
    };
    match output.status.code() {
        Some(0) => true,
        Some(1) => {
            info!("Filesystem errors were corrected");
            true
        },
        _ => {
            report(
                "Filesystem check failed",
                &format!(
                    "Filesystem check of {storage_file} has failed: {}\n\
                    {}Please check the filesystem with: {} -f {storage_file}",
                    output.status, tool_output(&output), defaults::E2FSCK_TOOL
                )
            );
            false
        }
    }
}

fn grow_filesystem(storage_file: &str) -> bool {
    /*!
    Grow the filesystem of the given storage volume to the size
    of the volume file
    !*/
    let mut resize2fs = Command::new(defaults::RESIZE2FS_TOOL);
    resize2fs.arg(storage_file);
    debug!("{:?} {:?}", resize2fs.get_program(), resize2fs.get_args());
    match resize2fs.output() {
        Ok(output) => {
            if output.status.success() {
                return true
            }
            report(
                "Growing filesystem failed",
                &format!(
                    "Growing the filesystem of {storage_file} has failed: \
                    {}\n{}",
                    output.status, tool_output(&output)
                )
            );
            false
        },
        Err(error) => {
            report(
                "Command failed",
                &format!(
                    "Failed to call {}: {error}",
                    defaults::RESIZE2FS_TOOL
                )
            );
            false
        }
    }
}

fn tool_output(output: &std::process::Output) -> String {
    /*!
    Provide what a failed tool call has written, indented and one
    line per line of the output, to be part of an error report
    !*/
    let mut text = String::new();
    for stream in [&output.stdout, &output.stderr] {
        for line in String::from_utf8_lossy(stream).lines() {
            if ! line.trim().is_empty() {
                text.push_str(&format!("  {}\n", line.trim_end()));
            }
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_size() {
        // a size without a leading '+' is the size the volume gets
        assert_eq!(Ok(SizeRequest::Fixed(100 << 30)), parse_size("100GiB"));
        assert_eq!(Ok(SizeRequest::Fixed(100 << 30)), parse_size("100gib"));
        assert_eq!(
            Ok(SizeRequest::Fixed(100_000_000_000)), parse_size("100GB")
        );
        assert_eq!(Ok(SizeRequest::Fixed(4096)), parse_size("4096"));
        // a size with a leading '+' is the space the volume grows by
        assert_eq!(Ok(SizeRequest::Grow(10 << 30)), parse_size("+10GiB"));
        assert_eq!(Ok(SizeRequest::Grow(512 << 20)), parse_size("+512MiB"));
        assert_eq!(Ok(SizeRequest::Grow(1 << 40)), parse_size("+1TiB"));
        assert_eq!(Ok(SizeRequest::Grow(3 << 29)), parse_size("+1.5GiB"));
        assert_eq!(
            Ok(SizeRequest::Grow(10_000_000_000)), parse_size("+10GB")
        );
        assert_eq!(Ok(SizeRequest::Grow(0)), parse_size("+0"));
        // shrinking is not supported
        assert!(parse_size("-10GiB").is_err());
        // invalid sizes
        assert!(parse_size("").is_err());
        assert!(parse_size("+").is_err());
        assert!(parse_size("GiB").is_err());
        // the units are the ones the overlay_size is given with,
        // a single letter suffix is not one of them
        assert!(parse_size("100G").is_err());
        assert!(parse_size("+10G").is_err());
        assert!(parse_size("0").is_err());
        assert!(parse_size("10X").is_err());
        assert!(parse_size("++10GiB").is_err());
        assert!(parse_size("+-10GiB").is_err());
        assert!(parse_size("99999999999EiB").is_err());
    }

    #[test]
    fn test_new_size() {
        assert_eq!(Some(100), SizeRequest::Fixed(100).new_size(200));
        assert_eq!(Some(300), SizeRequest::Grow(100).new_size(200));
        assert_eq!(None, SizeRequest::Grow(u64::MAX).new_size(1));
    }

    #[test]
    fn test_instance_name() {
        assert_eq!(
            Some("myapp".to_string()), instance_name("/usr/bin/myapp", None)
        );
        assert_eq!(
            Some("myapp@one".to_string()),
            instance_name("/usr/bin/myapp", Some(&"one".to_string()))
        );
        assert_eq!(
            Some("myapp@one".to_string()),
            instance_name("/usr/bin/myapp", Some(&"@one".to_string()))
        );
        // the instance name becomes part of a file name
        assert_eq!(
            None, instance_name("/usr/bin/myapp", Some(&"../one".to_string()))
        );
        // the application has to be given with an absolute path
        assert_eq!(None, instance_name("myapp", None));
    }
}
