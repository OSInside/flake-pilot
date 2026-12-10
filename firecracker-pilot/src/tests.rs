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
use crate::config::config_from_str;
use crate::firecracker::get_network_init_command;
use crate::firecracker::get_nfs_server_start_command;
use crate::firecracker::get_nfs_volumes;
use crate::firecracker::{
    get_sci_mode_boot_args, get_sci_user_boot_arg, is_sci_mode_boot_arg
};
use crate::firecracker::get_nfsd_threads;
use crate::firecracker::{
    delete_instance_meta_data, discard_unstarted_instance, instance_meta_files,
    pidfd_pid, wait_for_exit
};
use crate::firecracker::has_network_setup;
use crate::firecracker::nfsd_is_running;
use crate::firecracker::tap_device_exists;
use crate::firecracker::{
    accept_exit_status, exit_status_listener, get_exit_code, read_exit_status,
    get_stderr_port, relay_stderr
};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};
use flakes::network::get_valid_interface_name;

#[test]
fn simple_config() {
    let cfg = config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
"#,
    );
    assert_eq!(cfg.vm.name, "JoJo");
}

#[test]
fn combine_configs() {
    let cfg = config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
vm:
 name: Dio
 host_app_path: /other
"#,
    );
    assert_eq!(cfg.vm.name, "Dio");
}

fn instance_engine_section() -> crate::config::EngineSection<'static> {
    // Leaked to make the borrow of the parsed config static, the
    // same way the config singleton in config.rs is set up
    let config = Box::leak(Box::new(config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
 runtime:
  firecracker:
   rootfs_image_path: /rootfs
   kernel_image_path: /kernel
   boot_args:
     - "init=/usr/sbin/sci"
     - "root=/dev/vda"
     - "ip=dhcp"
     - "quiet"
   instance:
     "@one":
       boot_args:
         - "ip=172.16.0.2::172.16.0.1:255.255.255.0::eth0:off"
         - "nameserver=8.8.8.8"
     "two":
       boot_args:
         - "root=/dev/vdb"
     "@none":
       boot_args: ~
"#,
    )));
    config.runtime().firecracker
}

#[test]
fn test_boot_args_without_instance_are_unchanged() {
    let engine_section = instance_engine_section();
    assert_eq!(
        vec!["init=/usr/sbin/sci", "root=/dev/vda", "ip=dhcp", "quiet"],
        engine_section.get_boot_args("")
    );
}

#[test]
fn test_boot_args_of_unknown_instance_are_unchanged() {
    let engine_section = instance_engine_section();
    assert_eq!(
        engine_section.boot_args, engine_section.get_boot_args("@other")
    );
    assert_eq!(
        engine_section.boot_args, engine_section.get_boot_args("@none")
    );
}

#[test]
fn test_instance_boot_args_replace_and_append() {
    let engine_section = instance_engine_section();
    // ip= takes the place of the global ip=dhcp, the
    // nameserver= option is not set globally and is appended
    assert_eq!(
        vec![
            "init=/usr/sbin/sci",
            "root=/dev/vda",
            "ip=172.16.0.2::172.16.0.1:255.255.255.0::eth0:off",
            "quiet",
            "nameserver=8.8.8.8"
        ],
        engine_section.get_boot_args("@one")
    );
}

#[test]
fn test_instance_nfs_option_takes_the_place_of_global_volumes() {
    // flake-ctl writes an empty nfs= option to the section of an
    // instance which has no volumes of its own, the volumes of
    // the application are not exported to its address
    let config = Box::leak(Box::new(config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
 runtime:
  firecracker:
   rootfs_image_path: /rootfs
   kernel_image_path: /kernel
   boot_args:
     - "init=/usr/sbin/sci"
     - "nfs=172.16.0.1:/host:/guest"
   instance:
     "@one":
       boot_args:
         - "ip=172.16.0.3::172.16.0.1:255.255.255.0::eth0:off"
         - "nfs="
     "@two":
       boot_args:
         - "nfs=172.16.0.1:/srv:/srv"
"#,
    )));
    let engine_section = config.runtime().firecracker;
    assert_eq!(
        vec!["172.16.0.1:/host:/guest"],
        get_nfs_volumes(&engine_section.get_boot_args(""))
    );
    assert!(get_nfs_volumes(&engine_section.get_boot_args("@one")).is_empty());
    assert_eq!(
        vec!["172.16.0.1:/srv:/srv"],
        get_nfs_volumes(&engine_section.get_boot_args("@two"))
    );
}

#[test]
fn test_instance_name_without_at_sign_is_accepted_as_key() {
    let engine_section = instance_engine_section();
    assert_eq!(
        vec!["init=/usr/sbin/sci", "root=/dev/vdb", "ip=dhcp", "quiet"],
        engine_section.get_boot_args("@two")
    );
}

#[test]
fn test_network_setup_from_boot_args() {
    // a fresh registration and a flake whose setup was deleted
    // are left without an ip= option
    assert!(! has_network_setup(&["init=/usr/sbin/sci", "quiet"]));
    assert!(has_network_setup(&["ip=dhcp"]));
    assert!(has_network_setup(
        &["ip=172.16.0.2::172.16.0.1:255.255.255.0::eth0:off"]
    ));
    // an explicitly switched off network is no network either
    assert!(! has_network_setup(&["ip=off"]));
    assert!(! has_network_setup(&["ip=none"]));
}

#[test]
fn test_network_interfaces_section_is_dropped_when_empty() {
    // the template of the config passed to firecracker, read from
    // the source tree because the installed one may not exist
    let template = std::fs::File::open("template/firecracker.json")
        .expect("Failed to open firecracker template");
    let mut firecracker_config: crate::firecracker::FireCrackerConfig =
        serde_json::from_reader(template).expect("Failed to read template");
    assert!(
        serde_json::to_string(&firecracker_config).unwrap()
            .contains("network-interfaces")
    );
    firecracker_config.network_interfaces.clear();
    assert!(
        ! serde_json::to_string(&firecracker_config).unwrap()
            .contains("network-interfaces")
    );
}

#[test]
fn test_network_setup_of_instance() {
    let engine_section = instance_engine_section();
    // the instance takes the place of the global ip=dhcp
    assert!(has_network_setup(&engine_section.get_boot_args("@one")));
    assert!(has_network_setup(&engine_section.get_boot_args("@two")));
}

#[test]
fn test_nfs_volumes_from_boot_args() {
    // a flake without volumes has no nfs= option
    assert!(get_nfs_volumes(&["ip=dhcp", "quiet"]).is_empty());
    // all volumes of an instance are kept in one option
    assert_eq!(
        vec![
            "172.16.0.1:/host/data:/data",
            "172.16.0.1:/host/more:/more"
        ],
        get_nfs_volumes(&[
            "ip=dhcp",
            "nfs=172.16.0.1:/host/data:/data,172.16.0.1:/host/more:/more"
        ])
    );
    // an option without a volume is no volume setup
    assert!(get_nfs_volumes(&["nfs="]).is_empty());
    // the option of another flake engine is not the volume list
    assert!(get_nfs_volumes(&["nfsroot=/srv/nfs"]).is_empty());
}

#[test]
fn test_nfsd_threads() {
    let nfsd_stat = "rc 0 0 0\nfh 0 0 0 0 0\nio 0 0\nth 8 0\nra 32\n";
    assert_eq!(Some(8), get_nfsd_threads(nfsd_stat));
    // the server is not running if it has no threads
    assert_eq!(Some(0), get_nfsd_threads("th 0 0\n"));
    // a record which does not provide the information
    assert_eq!(None, get_nfsd_threads("rc 0 0 0\n"));
    assert_eq!(None, get_nfsd_threads("th \n"));
    assert_eq!(None, get_nfsd_threads("th all\n"));
}

#[test]
fn test_nfsd_is_running() {
    // the host this test runs on is not expected to serve the
    // volumes of a flake, in that case there is nothing to check
    if std::path::Path::new("/proc/net/rpc/nfsd").exists() {
        return
    }
    assert!(! nfsd_is_running());
}

#[test]
fn test_nfs_server_start_command() {
    assert_eq!(
        "sudo systemctl enable --now nfs-server",
        get_nfs_server_start_command()
    );
}

#[test]
fn test_tap_device_exists() {
    // the loopback device is present on any host, a tap device
    // which was never created by 'flake-ctl firecracker network
    // add' is not
    assert!(tap_device_exists("lo"));
    assert!(! tap_device_exists("tap-does-not-exist"));
}

#[test]
fn test_network_init_command() {
    assert_eq!(
        "flake-ctl firecracker network init --outgoing-interface eth0",
        get_network_init_command("eth0")
    );
}

#[test]
fn test_configured_pilot_options() {
    let cfg = config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
 runtime:
  pilot_options:
    - "%port:2000"
  firecracker:
   rootfs_image_path: /rootfs
   kernel_image_path: /kernel
   boot_args:
     - "init=/usr/sbin/sci"
"#,
    );
    assert_eq!(vec!["%port:2000"], cfg.pilot_options());
    let pilot_options = flakes::lookup::Lookup::get_pilot_run_options(
        cfg.pilot_options()
    );
    assert_eq!(Some(&"2000".to_string()), pilot_options.get("%port"));
}

#[test]
fn test_no_pilot_options_configured() {
    let cfg = config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
"#,
    );
    assert!(cfg.pilot_options().is_empty());
}

fn is_valid_interface_name(name: &str) -> bool {
    // conditions taken from dev_valid_name() in the kernel,
    // extended by the '@' character which iproute2 uses to
    // report the parent of an interface
    ! name.is_empty()
        && name.len() < flakes::defaults::IFNAMSIZ
        && name != "."
        && name != ".."
        && ! name.chars().any(
            |letter| letter == '/'
                || letter == ':'
                || letter == '@'
                || letter.is_whitespace()
        )
}

#[test]
fn test_tap_name_is_kept_if_valid() {
    assert_eq!("tap-app", get_valid_interface_name("tap-", "app"));
}

#[test]
fn test_tap_name_replaces_invalid_characters() {
    assert_eq!("tap-app_id", get_valid_interface_name("tap-", "app@id"));
    assert_eq!("tap-a_b_c_d", get_valid_interface_name("tap-", "a/b:c d"));
}

#[test]
fn test_tap_name_is_shortened() {
    let name = get_valid_interface_name(
        "tap-", "some-very-long-application-name"
    );
    assert_eq!("tap-some_bbb9de", name);
    assert!(is_valid_interface_name(&name));
}

#[test]
fn test_tap_name_of_long_names_stays_unique() {
    let name_a = get_valid_interface_name(
        "tap-", "some-very-long-application-name@a"
    );
    let name_b = get_valid_interface_name(
        "tap-", "some-very-long-application-name@b"
    );
    assert_ne!(name_a, name_b);
}

#[test]
fn test_tap_name_of_empty_name_is_valid() {
    assert!(is_valid_interface_name(&get_valid_interface_name("tap-", "")));
}

#[test]
fn test_tap_name_is_valid_for_arbitrary_names() {
    for name in [
        "", ".", "..", "app", "app@id", "/usr/bin/app", "sömé äpp",
        "abcdefghijkl", "@", "0123456789012345678901234567890123456789"
    ] {
        let interface_name = get_valid_interface_name("tap-", name);
        assert!(
            is_valid_interface_name(&interface_name),
            "invalid interface name {} from {}", interface_name, name
        );
    }
}

#[test]
fn test_sci_mode_boot_args() {
    assert!(get_sci_mode_boot_args(false, false).is_empty());
    assert_eq!(get_sci_mode_boot_args(false, true), vec!["sci_force_vsock=1"]);
    assert_eq!(get_sci_mode_boot_args(true, false), vec!["sci_resume=1"]);
    assert_eq!(
        get_sci_mode_boot_args(true, true),
        vec!["sci_resume=1", "sci_force_vsock=1"]
    );
}

#[test]
fn test_sci_user_boot_arg() {
    assert_eq!(get_sci_user_boot_arg("john").unwrap(), "sci_user=john");
    for user in ["", "john doe", "john\"", "1john"] {
        assert!(get_sci_user_boot_arg(user).is_err(), "{}", user);
    }
}

#[test]
fn test_configured_user() {
    let cfg = config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
 runtime:
  user: john
  firecracker:
   rootfs_image_path: /rootfs
   kernel_image_path: /kernel
   boot_args:
     - "init=/usr/sbin/sci"
"#,
    );
    assert_eq!(Some("john"), cfg.runtime().user);
}

#[test]
fn test_no_user_configured() {
    let cfg = config_from_str(
            r#"vm:
 name: JoJo
 host_app_path: /myapp
"#,
    );
    assert_eq!(None, cfg.runtime().user);
}

#[test]
fn test_is_sci_mode_boot_arg() {
    for boot_arg in [
        "sci_resume=1", "sci_resume", "sci_force_vsock=1", "sci_force_vsock=0"
    ] {
        assert!(is_sci_mode_boot_arg(boot_arg), "{}", boot_arg);
    }
    for boot_arg in [
        "init=/usr/sbin/sci", "console=ttyS0", "sci_resume_x=1", "nfs="
    ] {
        assert!(! is_sci_mode_boot_arg(boot_arg), "{}", boot_arg);
    }
}

#[test]
fn test_get_exit_code() {
    assert_eq!(get_exit_code(Some(0)), ExitCode::from(0));
    assert_eq!(get_exit_code(Some(3)), ExitCode::from(3));
    // only the lower 8 bits are used
    assert_eq!(get_exit_code(Some(258)), ExitCode::from(2));
    // no exit status reported
    assert_eq!(get_exit_code(None), ExitCode::SUCCESS);
}

#[test]
fn test_read_exit_status() {
    let read = |message: &[u8]| {
        let (mut sci, mut pilot) = UnixStream::pair().unwrap();
        sci.write_all(message).unwrap();
        sci.shutdown(Shutdown::Write).unwrap();
        read_exit_status(&mut pilot)
    };
    assert_eq!(read(b"0\n"), Some(0));
    assert_eq!(read(b"137\n"), Some(137));
    assert_eq!(read(b""), None);
    assert_eq!(read(b"failed\n"), None);
    // through firecracker the connection stays open until the
    // pilot closes it, the exit status line must be enough
    let (mut sci, mut pilot) = UnixStream::pair().unwrap();
    sci.write_all(b"3\n").unwrap();
    assert_eq!(read_exit_status(&mut pilot), Some(3));
}

#[test]
fn test_accept_exit_status() {
    let tmp = tempfile::tempdir().unwrap();
    let socket_path = tmp.path().join("exit_status.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    // nobody sends an exit status
    assert_eq!(accept_exit_status(&listener), None);
    let mut sci = UnixStream::connect(&socket_path).unwrap();
    sci.write_all(b"42\n").unwrap();
    sci.shutdown(Shutdown::Write).unwrap();
    assert_eq!(accept_exit_status(&listener), Some(42));
}

#[test]
fn test_exit_status_listener() {
    let tmp = tempfile::tempdir().unwrap();
    let socket_path = tmp.path().join("exit_status.sock");
    // a left over socket from a former call is replaced
    std::fs::write(&socket_path, "").unwrap();
    let receiver = exit_status_listener(socket_path.to_str().unwrap()).unwrap();
    let mut sci = UnixStream::connect(&socket_path).unwrap();
    sci.write_all(b"5\n").unwrap();
    sci.shutdown(Shutdown::Write).unwrap();
    // like sci, wait for the pilot to close the connection
    let mut answer = Vec::new();
    sci.read_to_end(&mut answer).unwrap();
    assert_eq!(receiver.try_recv(), Ok(5));
}

#[test]
fn test_get_stderr_port() {
    // the console session
    assert_eq!(get_stderr_port(0), Some(0x8000_0000));
    assert_eq!(get_stderr_port(49200), Some(0x8000_c030));
    // a session port with the flag set gets no channel
    assert_eq!(get_stderr_port(0x8000_0001), None);
}

#[test]
fn test_relay_stderr() {
    let tmp = tempfile::tempdir().unwrap();
    let socket_path = tmp.path().join("stderr.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    listener.set_nonblocking(true).unwrap();
    // sci connects before the command runs and the channel ends
    // with the command, which is before the session got over
    let mut sci = UnixStream::connect(&socket_path).unwrap();
    sci.write_all(b"error\n").unwrap();
    drop(sci);
    let mut output = Vec::new();
    relay_stderr(&listener, &AtomicBool::new(true), &mut output);
    assert_eq!(output, b"error\n");
}

#[test]
fn test_relay_stderr_without_connection() {
    let tmp = tempfile::tempdir().unwrap();
    let socket_path = tmp.path().join("stderr.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    listener.set_nonblocking(true).unwrap();
    // an sci which does not support the channel never connects
    let mut output = Vec::new();
    relay_stderr(&listener, &AtomicBool::new(true), &mut output);
    assert!(output.is_empty());
}

#[test]
fn test_relay_stderr_kept_open() {
    let tmp = tempfile::tempdir().unwrap();
    let socket_path = tmp.path().join("stderr.sock");
    let listener = UnixListener::bind(&socket_path).unwrap();
    listener.set_nonblocking(true).unwrap();
    // a background process in the instance keeps the channel open
    let mut sci = UnixStream::connect(&socket_path).unwrap();
    sci.write_all(b"error\n").unwrap();
    let start = Instant::now();
    let mut output = Vec::new();
    relay_stderr(&listener, &AtomicBool::new(true), &mut output);
    assert_eq!(output, b"error\n");
    assert!(start.elapsed() < Duration::from_secs(5));
}

fn meta_names(names: &[&str]) -> Vec<String> {
    names.iter().map(ToString::to_string).collect()
}

#[test]
fn test_instance_meta_files() {
    let file_names = meta_names(&[
        "myapp@one.vmid", "sci_cmd_myapp@one.sock_52",
        "sci_cmd_myapp@one.sock", "myapp.vmid", "sci_cmd_myapp.sock",
        "myapp@one@two.vmid", "other"
    ]);
    // the sockets of the instance first, its VM ID file last
    assert_eq!(
        meta_names(&[
            "sci_cmd_myapp@one.sock", "sci_cmd_myapp@one.sock_52",
            "myapp@one.vmid"
        ]),
        instance_meta_files(&file_names, "myapp@one")
    );
    assert_eq!(
        meta_names(&["sci_cmd_myapp.sock", "myapp.vmid"]),
        instance_meta_files(&file_names, "myapp")
    );
    assert!(instance_meta_files(&file_names, "gone").is_empty());
}

fn write_meta_files(ids_dir: &std::path::Path, files: &[(&str, &str)]) {
    for (name, content) in files {
        std::fs::write(ids_dir.join(name), content).unwrap();
    }
}

fn existing(ids_dir: &std::path::Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(ids_dir).unwrap()
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn test_delete_instance_meta_data() {
    let tmp = tempfile::tempdir().unwrap();
    let ids_dir = tmp.path();
    let files = [
        ("myapp@one.vmid", "4711"), ("sci_cmd_myapp@one.sock", ""),
        ("sci_cmd_myapp@one.sock_52", ""), ("myapp.vmid", "4712"),
        ("sci_cmd_myapp.sock", "")
    ];
    write_meta_files(ids_dir, &files);
    let ids_dir_name = ids_dir.to_str().unwrap();
    // a VM which is not the one of the instance does not delete it
    assert!(! delete_instance_meta_data(ids_dir_name, "myapp@one", "999"));
    assert_eq!(5, existing(ids_dir).len());
    // the VM of the instance deletes its meta data only
    assert!(delete_instance_meta_data(ids_dir_name, "myapp@one", "4711"));
    assert_eq!(
        meta_names(&["myapp.vmid", "sci_cmd_myapp.sock"]), existing(ids_dir)
    );
    // an instance which is being started again is not touched
    write_meta_files(ids_dir, &[("myapp.vmid", "0")]);
    assert!(! delete_instance_meta_data(ids_dir_name, "myapp", "4712"));
    assert_eq!(2, existing(ids_dir).len());
}

#[test]
fn test_discard_unstarted_instance() {
    let tmp = tempfile::tempdir().unwrap();
    let ids_dir = tmp.path();
    write_meta_files(ids_dir, &[("myapp.vmid", "0"), ("other.vmid", "4711")]);
    for name in ["myapp.vmid", "other.vmid", "missing.vmid"] {
        discard_unstarted_instance(ids_dir.join(name).to_str().unwrap());
    }
    // only the VM ID file of the VM which was not started is deleted
    assert_eq!(meta_names(&["other.vmid"]), existing(ids_dir));
}

#[test]
fn test_wait_for_exit() {
    // a pidfd refers to the process and signals its end
    let mut child = std::process::Command::new("sleep")
        .arg("30").spawn().unwrap();
    let pid = child.id();
    let pidfd = unsafe {
        libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0)
    } as std::os::fd::RawFd;
    assert!(pidfd >= 0);
    assert_eq!(Some(i64::from(pid)), pidfd_pid(pidfd));
    let waiter = std::thread::spawn(move || wait_for_exit(pidfd));
    std::thread::sleep(Duration::from_millis(100));
    assert!(! waiter.is_finished());
    child.kill().unwrap();
    assert!(waiter.join().unwrap());
    // once the process is reaped the pidfd tells it has ended
    let _ = child.wait();
    assert_eq!(Some(-1), pidfd_pid(pidfd));
    assert!(wait_for_exit(pidfd));
    unsafe { libc::close(pidfd); }
}
