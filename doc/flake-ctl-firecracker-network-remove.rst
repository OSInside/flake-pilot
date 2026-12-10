FLAKE-CTL-FIRECRACKER-NETWORK-REMOVE(8)
=======================================

NAME
----

**flake-ctl firecracker network remove** - Disconnect a VM application from the host network

SYNOPSIS
--------

.. code:: bash

   USAGE:
       flake-ctl firecracker network remove [OPTIONS] --app <APP>

   OPTIONS:
       --app <APP>
       --instance <INSTANCE>
       --user <USER>
       --help

DESCRIPTION
-----------

Delete the network setup of the given firecracker flake
application. All of the setup created with
**flake-ctl-firecracker-network-add**\(8) is reverted. The host side
is deleted by the helper, see **flake-pilot-helper**\(8):

1. The rules which allow the VM the services of the host. All rules
   of the ``FLAKE_PILOT_INPUT`` chain which match the TAP device of
   the application are deleted

   .. code:: bash

      /usr/sbin/iptables -D FLAKE_PILOT_INPUT -i tap-<UID>_<APP> ...

2. The TAP device of the application

   .. code:: bash

      /usr/sbin/ip tuntap del tap-<UID>_<APP> mode tap

   The address of the device, its link state and the host route
   to the address of the application are deleted along with it

3. The address allocation in the network state file

The command then deletes the network setup from the flake
configuration, with the privileges of the calling user. The ``ip=``,
``rd.route=`` and ``nameserver=`` options are deleted from the kernel
commandline of the VM and ``rd.neednet=1`` is reset to
``rd.neednet=0``, such that the initrd no longer waits for the
network. Sections which became empty are dropped such that the
configuration is the same as it was before the setup was created.

The address of the application becomes available again and is
handed out to the next application which is connected. The
application itself is left without an ``ip=`` option, which is
the same state a fresh registration creates.

The helper is called through **sudo**, see the chapter "Privileges
and Trust" of the flake-pilot user guide for the rule it needs. Only
root can delete the setup of another user, see ``--user``.

A device or rule which is not present is not deleted. This allows
to call the command more than once and also covers the case that
the setup on the host was already flushed, e.g by a reboot.

The firewall setup of the host is shared by all VM applications and
is therefore not touched. It is deleted as a whole by
**flake-ctl-firecracker-network-cleanup**\(8).

**NOTE:** The command does not check whether the application is
running. Deleting the network setup of a running instance cuts
its connection to the outside world.

INSTANCES
---------

Every instance of an application has its own address and its own
TAP device. Called with the ``--instance`` option only the setup
of that instance is deleted, all other instances stay connected.
The setup which is shared by them, the route to the gateway and
the name server, is deleted with the last one. The instance section
is dropped if it provides nothing else, this includes the empty
``nfs=`` option which kept the volumes of the application away from
the instance, see **flake-ctl-firecracker-volume-add**\(8).

OPTIONS
-------

--app <APP>

  Absolute path of the application on the host

--instance <INSTANCE>

  The ``@NAME`` instance selector the network setup was created
  for. For convenience the plain name without the ``@`` prefix is
  accepted as well

--user <USER>

  Name of the user the network setup was created for, see
  **flake-ctl-firecracker-network-add**\(8). Defaults to the calling
  user

FILES
-----

* /usr/share/flakes
* $HOME/.config/flakes
* /etc/flakes/network.yaml
* $HOME/.config/flakes/firecracker/network.yaml
* /var/lib/firecracker/network-state.yaml
* /var/lib/firecracker/network-state.lock

EXAMPLE
-------

.. code:: bash

   $ flake-ctl firecracker network remove --app $HOME/bin/claude

   $ flake-ctl firecracker network remove --app $HOME/bin/claude --instance @id1

SEE ALSO
--------

flake-ctl-firecracker-network-add(8), flake-ctl-firecracker-network-init(8), flake-ctl-firecracker-network-cleanup(8), firecracker-pilot(8)

AUTHOR
------

Marcus Schäfer

COPYRIGHT
---------

(c) 2026, Marcus Schäfer
