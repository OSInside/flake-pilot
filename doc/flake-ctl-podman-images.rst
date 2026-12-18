FLAKE-CTL-PODMAN-IMAGES(8)
==========================

NAME
----

**flake-ctl podman images** - List the available container images

SYNOPSIS
--------

.. code:: bash

   USAGE:
       flake-ctl podman images [OPTIONS]

   OPTIONS:
       --format <FORMAT>
       --help

DESCRIPTION
-----------

List the container images which are available to the flake
applications, along with the flakes registered with them.

The podman setup to read the images from is detected from the
caller. Called as root the images of the system wide podman
storage are listed, which includes the read-only add-on store
/usr/lib/podman/storage. Called as any other user the images of
the rootless podman storage of that user are listed. The headline
of the human readable formats names the storage along with its
storage.conf, its graphroot and its additional image stores.

By default the information is rendered as a table with a headline
which is meant to be read by humans. The ``tree`` format is meant
to be read by humans as well, it shows the information of each
image below its name, which needs less space in width than the
table. For processing it in scripts and other programs the
machine readable formats ``json`` and ``csv`` are provided.

An image with more than one name is listed once per name, like
**podman images** does. The images are sorted by name, images
without a name are listed last.

The following information is shown for each image:

name
  Name of the image, e.g docker.io/library/alpine:latest

id
  Image ID as it is reported by podman. In the table and the tree
  format the ID is shown abbreviated to its first 12 characters
  like **podman images** does

created
  Creation time of the image. The table and the tree format show
  it as UTC date and time in the format YYYY-MM-DD HH:MM, the
  machine readable formats as seconds since the epoch

size
  Size of the image. The table and the tree format show it in a
  unit that suits it, the machine readable formats in bytes

store
  ``local`` for an image in the graphroot of the podman storage,
  ``read-only`` for an image in an additional read-only image
  store like the add-on store, see **flake-ctl-podman-pull**\(8).
  The json format provides it as the read_only flag

flakes
  Names of the flake applications registered with the image as
  their container, base container or layer. The name an image is
  registered with is resolved by podman, the registration of a
  short name therefore matches the image podman uses for it

Information which is not set is shown as ``-`` in the table
format, is left out in the tree format, is shown as ``null`` or an
empty list in the json format and as an empty field in the csv
format.

OPTIONS
-------

--format <FORMAT>

  Format of the output. Supported formats are:

  * ``table``: human readable table with a headline. Default
  * ``tree``: human readable tree with a headline, one tree per
    image name with its information below it
  * ``json``: machine readable list of image records
  * ``csv``: machine readable comma separated values without
    a header line

FILES
-----

* /etc/flakes/storage.conf
* /usr/share/flakes
* $HOME/.config/flakes
* /etc/flakes.yml

EXAMPLE
-------

.. code:: bash

   $ flake-ctl podman images

   $ flake-ctl podman images --format tree

   $ flake-ctl podman images --format json

SEE ALSO
--------

flake-ctl-podman-pull(8), flake-ctl-podman-load(8),
flake-ctl-podman-register(8), flake-ctl-podman-remove(8),
flake-ctl-podman-show(8)

AUTHOR
------

Marcus Schäfer

COPYRIGHT
---------

(c) 2026, Marcus Schäfer
