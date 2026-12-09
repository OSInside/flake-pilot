FLAKE-CTL-FIRECRACKER-STORAGE-RESIZE(8)
=======================================

NAME
----

**flake-ctl firecracker storage resize** - Resize the storage of a firecracker VM application

SYNOPSIS
--------

.. code:: bash

   USAGE:
       flake-ctl firecracker storage resize [OPTIONS] --app <APP> --size <SIZE>

   OPTIONS:
       --app <APP>
       --instance <INSTANCE>
       --size <SIZE>
       --help

DESCRIPTION
-----------

Resize the storage volume of an instance of the given firecracker
flake application and keep its contents.

**firecracker-pilot**\(8) creates the storage volume as an ext4
filesystem image on the first start of an instance whose flake is
registered with an **overlay_size**, see
**flake-ctl-firecracker-register**\(8). The volume is kept after
the instance is gone and reused on its next start. It is not
resized if the overlay_size of the flake changes later. This
command resizes an existing volume, the contents of the volume
are kept.

The volume is named after the instance and is stored below
`.config/flakes/firecracker/storage` in the home directory of the
calling user, e.g `myapp@one.ext4`. Only the volumes of the
calling user are resized. The volume must be a regular file which
belongs to the calling user, a symbolic link is not followed.

Resizing a volume means to:

1. check that the instance is not running. The filesystem of a
   running instance is in use and must not be modified from the
   outside. An instance whose status cannot be read is not
   resized either
2. check the filesystem of the volume via **e2fsck -f -p**.
   Problems which can be fixed without a question are fixed. For
   any other problem the command exits with an error and the
   filesystem has to be checked by calling **e2fsck -f** on the
   volume
3. extend the volume file to the new size. The file is extended
   sparse, the space gets allocated once the VM writes to it
4. grow the filesystem of the volume to the new size of the file
   via **resize2fs**

Shrinking a volume is not supported. A size which is smaller than
the current size of the volume is an error. If the volume already
has the requested size, the filesystem is still checked and grown
to the size of the file. This completes a resize which was
interrupted after the file was extended.

Please note, the overlay_size of the flake configuration is not
changed. It only applies to a volume which gets created.

OPTIONS
-------

--app <APP>

  An absolute path to the application on the host. The storage
  of the instance of this application which belongs to the
  calling user is resized

--instance <INSTANCE>

  The **@NAME** instance selector the application is called
  with. Every instance has a storage volume of its own, therefore
  the command has to be called for each of them. Without this
  option the volume of the application itself is resized. For
  convenience the selector is also accepted without its leading
  **@** marker

--size <SIZE>

  The new size of the volume in bytes, e.g ``100GiB``. With a
  leading **+** the volume grows by the given size, e.g
  ``+10GiB``. The size is given in the same units as the
  overlay_size of the flake, optional suffixes:
  KiB/MiB/GiB/TiB (1024) or KB/MB/GB/TB (1000). The filesystem
  is grown in units of its block size, a size which is not a
  multiple of it is rounded down to the next multiple, e.g
  ``100MB`` results in a volume of 99999744 bytes on a
  filesystem with 4KiB blocks

FILES
-----

* $HOME/.config/flakes/firecracker/storage
* /tmp/flakes

EXAMPLE
-------

.. code:: bash

   $ flake-ctl firecracker storage resize --app /usr/bin/mybash --size +20GiB

   $ flake-ctl firecracker storage resize --app /usr/bin/mybash --instance one --size 100GiB

SEE ALSO
--------

flake-ctl-firecracker-register(8), flake-ctl-firecracker-show(8), firecracker-pilot(8), e2fsck(8), resize2fs(8)

AUTHOR
------

Marcus Schäfer

COPYRIGHT
---------

(c) 2026, Marcus Schäfer
