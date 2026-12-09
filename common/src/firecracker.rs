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
use crate::defaults;

pub fn vm_meta_instance(file_name: &str) -> Option<&str> {
    /*!
    Provide the name of the instance the given file of a meta
    data directory belongs to

    This is either the VM ID file NAME.vmid, the vsock socket
    PREFIXNAME.sock of the instance or the socket of a command
    called in the instance PREFIXNAME.sock_PORT. Any other file
    does not belong to an instance and provides None
    !*/
    let vmid_extension = format!(".{}", defaults::FIRECRACKER_ID_EXTENSION);
    if let Some(instance) = file_name.strip_suffix(&vmid_extension) {
        return Some(instance)
    }
    let socket = file_name.strip_prefix(defaults::FIRECRACKER_VSOCK_PREFIX)?;
    if let Some(instance) = socket.strip_suffix(".sock") {
        return Some(instance)
    }
    let (socket, port) = socket.rsplit_once('_')?;
    if port.is_empty() || ! port.chars().all(|char| char.is_ascii_digit()) {
        return None
    }
    socket.strip_suffix(".sock")
}

#[cfg(test)]
mod tests {
    use super::vm_meta_instance;

    #[test]
    fn test_vm_meta_instance() {
        assert_eq!(Some("myapp"), vm_meta_instance("myapp.vmid"));
        assert_eq!(Some("myapp@one"), vm_meta_instance("myapp@one.vmid"));
        assert_eq!(Some("myapp"), vm_meta_instance("sci_cmd_myapp.sock"));
        assert_eq!(
            Some("myapp@one"), vm_meta_instance("sci_cmd_myapp@one.sock")
        );
        assert_eq!(
            Some("my_app"), vm_meta_instance("sci_cmd_my_app.sock_49200")
        );
        // files which do not belong to an instance
        assert_eq!(None, vm_meta_instance("storage"));
        assert_eq!(None, vm_meta_instance("myapp.cid"));
        assert_eq!(None, vm_meta_instance("myapp.sock"));
        assert_eq!(None, vm_meta_instance("sci_cmd_myapp.sock_"));
        assert_eq!(None, vm_meta_instance("sci_cmd_myapp.sock_port"));
        assert_eq!(None, vm_meta_instance("sci_cmd_myapp"));
    }
}
