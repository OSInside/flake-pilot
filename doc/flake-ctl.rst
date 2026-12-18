FLAKE-CTL(8)
============

NAME
----

**flake-ctl** - Load and Register flake applications

SYNOPSIS
--------

.. code:: bash

   USAGE:
       flake-ctl [OPTIONS] <SUBCOMMAND>

   OPTIONS:
       --color <WHEN>   When to color the output [default: auto]
                        [possible values: auto, always, never]
       -h, --help       Print help information
       -V, --version    Print version information

   SUBCOMMANDS:
       help         Print this message or the help of the given subcommand(s)
       init         Create the setup to run flake applications
       list         List registered container applications
       podman       Load and register OCI applications
       firecracker  Load and register VM applications
       bubblewrap   Register applications running in a bubblewrap sandbox

DESCRIPTION
-----------

flake-ctl is the control program to register and manage flake applications
which actually runs inside of an instance created by a runtime engine.
Currently supported runtime engines are:

* podman
* firecracker
* bubblewrap

An application registered via flake-ctl can be called on the host like a
native application just by calling the name used in the
registration process.

USER MODE
---------

flake-ctl detects from the caller which setup to operate on. There
is no option to select the mode:

* Called as the root user the command manages the system wide setup.
  Flakes are registered below /usr/share/flakes and the images are
  stored in the system wide registries of the engines

* Called as any other user the command manages the setup of that
  user. Flakes are registered below $HOME/.config/flakes and the
  images are stored in the registries of that user, rootless mode.
  The user specific setup has to exist and is created once by
  calling **flake-ctl init**

COLORS
------

The human readable output of flake-ctl, e.g the table and tree
formats of **flake-ctl-list**\(8) and the show commands, and its
log messages can be colored. The global ``--color`` option, which
can be given before or after the subcommand, selects when:

* ``auto``: the output is colored if it is written to a terminal.
  This is decided for the output and the log messages separately,
  e.g the output written to a pipe is not colored while the log
  messages on the terminal are. The ``NO_COLOR`` environment
  variable, set to any value but the empty one, and a ``TERM`` of
  ``dumb`` switch color off, see https://no-color.org. Default

* ``always``: the output is always colored, e.g to keep the colors
  when the output is passed to a pager like ``less -R``

* ``never``: the output is never colored

The ``FLAKE_LOG_STYLE`` environment variable takes precedence for
the log messages, it accepts ``auto``, ``always`` and ``never``.
The machine readable json and csv formats are never colored.

SEE ALSO
--------

podman-pilot(8), flake-ctl-init(8), flake-ctl-list(8), flake-ctl-podman-build(8), flake-ctl-podman-load(8), flake-ctl-podman-export(8), flake-ctl-podman-images(8), flake-ctl-podman-register(8), flake-ctl-podman-remove(8), flake-ctl-podman-reset(8), flake-ctl-podman-show(8), firecracker-pilot(8), flake-ctl-firecracker-load(8), flake-ctl-firecracker-build(8), flake-ctl-firecracker-register(8), flake-ctl-firecracker-remove(8), flake-ctl-firecracker-show(8), flake-ctl-firecracker-network-init(8), flake-ctl-firecracker-network-add(8), flake-ctl-firecracker-network-remove(8), flake-ctl-firecracker-network-cleanup(8), flake-ctl-firecracker-volume-export(8), flake-ctl-firecracker-volume-release(8), flake-ctl-firecracker-volume-add(8), flake-ctl-firecracker-volume-remove(8), flake-ctl-firecracker-storage-resize(8), bubblewrap-pilot(8), flake-ctl-bubblewrap-register(8), flake-ctl-bubblewrap-remove(8), flake-ctl-bubblewrap-show(8)

AUTHOR
------

Marcus Schäfer

COPYRIGHT
---------

(c) 2022, Elektrobit Automotive GmbH
(c) 2023, Marcus Schäfer
