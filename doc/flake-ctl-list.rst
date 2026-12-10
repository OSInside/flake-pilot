FLAKE-CTL-LIST(8)
=================

NAME
----

**flake-ctl list** - List registered flake applications

SYNOPSIS
--------

.. code:: bash

   USAGE:
       flake-ctl list [OPTIONS]

   OPTIONS:
       --format <FORMAT>
       --help


DESCRIPTION
-----------

List registered flake applications.

The registry to read is detected from the caller. Called as the
root user the system wide registry is listed. Called as any other
user the flake registry of that user is listed.

By default the list is rendered as a table with a headline
which is meant to be read by humans. The ``tree`` format is meant
to be read by humans as well, it shows one tree per flake with its
information below it, which needs less space in width than the
table. For processing the list in scripts and other programs the
machine readable formats ``json`` and ``csv`` are provided.

The following information is listed for each flake:

name
  Name of the flake application

engine
  Engine used to run the flake application, either
  ``podman``, ``firecracker`` or ``bubblewrap``

target_app_path
  Path of the application as it is called on the engine

host_app_path
  Path of the application as it is called on the host

config
  Path of the flake configuration file.

instances
  The instance of the flake application itself, which is called
  without a selector and is shown by the name of the flake,
  followed by the **@NAME** instance selectors of the flake
  application which belong to the calling user. These are the
  instances the user has started which still exist, see the
  **@NAME** option of the pilot of the engine. A firecracker or
  bubblewrap instance exists as long as its VM or sandbox is
  running, a podman instance as long as its container exists,
  which can be a stopped container of a resume or attach flake.
  For a firecracker flake these are also the instances which have
  a storage volume and the ones which have a section in the flake
  configuration, e.g from **flake-ctl-firecracker-network-add**\(8).

  The application itself is always listed. Each instance is shown
  with its flags, an instance can have more than one of them:

  * ``R``, ``running``: the instance runs or, for podman, its
    container exists. It was found by the meta data the pilot
    keeps for it below ``/tmp/flakes``
  * ``N``, ``network``: the instance has a network setup of its
    own, configured in the ``ip=`` option of its section in the
    flake configuration, see
    **flake-ctl-firecracker-network-add**\(8). An ``ip=off`` or
    ``ip=none`` option does not count. For the application itself
    this is the ``ip=`` option of the application
  * ``S``, ``storage``: the instance has a storage volume
  * ``V``, ``volumes``: the instance has NFS volumes of its own,
    configured in the ``nfs=`` option of its section in the flake
    configuration, see **flake-ctl-firecracker-volume-add**\(8).
    The empty ``nfs=`` option which keeps the volumes of the
    application away from an instance does not count. For the
    application itself these are the volumes configured in the
    ``nfs=`` option of the application

  An instance can also have none of the flags, e.g an instance
  which only has a section in the flake configuration, or the
  application itself if none of its setups apply. It is shown
  with ``-`` in place of the flags.

  In the table and the csv format the instances are provided as a
  comma separated list with the markers of their flags appended,
  e.g ``myapp(RNSV),@one(RS),@two(NV),@three(-)``. The table format
  explains the markers below the table. The tree format lists the
  instances below an ``instances`` entry with the names of their
  flags, e.g ``@one (running, storage)`` or ``@three (-)``. The
  json format provides the application itself as the
  ``app_instance`` record and the selectors as the ``instances``
  list of records, each with the ``name`` and the ``running``,
  ``network``, ``storage`` and ``volumes`` flags. The shell
  completion of the selectors only completes the **@NAME**
  selectors. If the flake configuration cannot be read, its
  instances are shown as ``-`` in the table format, without an
  ``instances`` entry in the tree format, as an empty list and an
  ``app_instance`` of ``null`` in the json format and as an empty
  field in the csv format

has_volumes
  ``true`` if volumes are configured for the firecracker flake
  application or any of its instances, e.g by
  **flake-ctl-firecracker-volume-add**\(8), otherwise ``false``

has_storage
  ``true`` if a storage volume is configured for the instances of
  the firecracker flake application by its ``overlay_size``,
  otherwise ``false``. The storage volume of an instance is
  created on its first start

has_network
  ``true`` if a network is configured for the firecracker flake
  application or any of its instances, e.g by
  **flake-ctl-firecracker-network-add**\(8), otherwise ``false``.
  A network switched off with ``ip=off`` or ``ip=none`` is not
  counted

Flakes of the podman and bubblewrap engine have none of these
setups and are shown with ``false``. The table format shows the
three setups as one ``SETUP`` column which names the setups that
are configured as a comma separated list, e.g ``volumes,network``,
it shows ``-`` if none is configured. The tree format shows them
as one ``setup`` entry which names the setups that are configured,
it is left out if none is configured. The json and csv formats
provide the three flags.

Information which cannot be read from the flake configuration
is shown as ``-`` in the table format, is left out in the tree
format, is shown as ``null`` in the json format and as an empty
field in the csv format.

The tree format shows the host_app_path and the target_app_path
as one ``app`` entry, ``HOST_APP_PATH -> TARGET_APP_PATH``. If
both paths are the same, the path is shown only once. The tree
branches are drawn with line drawing characters if the output is
a terminal and with ASCII characters otherwise.

OPTIONS
-------

--format <FORMAT>

  Format of the output. Supported formats are:

  * ``table``: human readable table with a headline. Default
  * ``tree``: human readable tree with a headline, one tree per
    flake
  * ``json``: machine readable list of flake records
  * ``csv``: machine readable comma separated values without
    a header line

FILES
-----

* /usr/share/flakes
* $HOME/.config/flakes

EXAMPLE
-------

.. code:: bash

   $ flake-ctl list

   $ flake-ctl list --format tree

   $ flake-ctl list --format json

   $ flake-ctl list --format csv

AUTHOR
------

Marcus Schäfer

COPYRIGHT
---------

(c) 2022, Elektrobit Automotive GmbH
(c) 2023, Marcus Schäfer
