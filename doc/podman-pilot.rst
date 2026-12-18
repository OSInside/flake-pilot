PODMAN-PILOT(8)
===============

NAME
----

**podman-pilot** - Launcher for flake applications

DESCRIPTION
-----------

A flake application is an application which gets called through
a runtime engine. podman-pilot supports OCI containers
called through the podman container engine.

podman-pilot provides the application launcher binary and is not expected
to be called by users. Instead it is being used as the symlink target
at the time an application is registered via **flake-ctl podman register**.

This means podman-pilot is the actual binary called with any application
registration. If the registered application is requested as
`/usr/bin/myapp` there will be a symlink pointing to:

.. code:: bash

   /usr/bin/myapp -> /usr/bin/podman-pilot

Consequently calling **myapp** will effectively call **podman-pilot**.
podman-pilot now reads the calling program basename, which is **myapp**
and looks up all the registration metadata stored in
`/usr/share/flakes`

Below `/usr/share/flakes` each application is registered
with the following layout:

.. code:: bash

   /usr/share/flakes/
       ├── myapp.d
       │   └── other.yaml
       └── myapp.yaml

   /etc/flakes/
       └── myapp.d
           └── local.yaml

All metadata information read by **podman-pilot** uses the YAML
markup. The main configuration `myapp.yaml` is read first
and can be optionally extended with further `*.yaml` files
below the `myapp.d` directory. All files in the
`myapp.d` directory will be read in alpha sort order.
Redundant information will always overwrite the former one.
Thus the last setting in the sequence wins.

For a system wide registration the `myapp.d` directory below
`/etc/flakes` is read last, also in alpha sort order. It allows to
locally adapt a registration which is provided as part of the system
without changing its files. Registrations of a user, see the
rootless mode in **flake-pilot**, do not read it.

A system wide registration can be called by any user. Its container
runs in the system wide podman setup of root. A caller who is not
root hands the call over to the helper, see **flake-pilot-helper**\(8),
which is called through **sudo**. The helper checks that the
application is registered system wide and starts podman-pilot as root
for the caller, with a fresh environment. The container and its
runtime options are taken from the registration, a %VAR reference in
them resolves to the value of the user database for the caller, e.g
%HOME. The meta data of the instances of the caller is kept in a
directory of root, e.g /tmp/flakes/system_1000. What the sudo rule
for the helper grants is described in the reference policy
flake-pilot.sudoers shipped with the flake-pilot package: every user
with the rule can use every system wide podman flake, with what its
registration grants on the host. If there is no system wide
registration for the given application name, the registration of
the calling user in `~/.config/flakes` is used. Such a flake is
called by that user and its container runs in the rootless podman
setup of that user.

From a content perspective the following registration parameters
can be set for the supported container engine:

.. code:: yaml

   container:
     # Mandatory registration setup
     # Name of the container in the local registry
     name: name

     # Path of the program to call inside of the container (target)
     target_app_path: path/to/program/in/container

     # Path of the program to register on the host
     host_app_path: path/to/program/on/host

     # Optional base container to use with a delta 'container: name'
     # If specified the given 'container: name' is expected to be
     # an overlay for the specified base_container. podman-pilot
     # combines the 'container: name' with the base_container into
     # one overlay and starts the result as a container instance
     #
     # Default: not_specified
     base_container: name

     # Optional additional container layers on top of the
     # specified base container
     layers:
       - name_A
       - name_B

     # Optional registration setup
     # Container runtime parameters
     runtime:
       # Resume the container from previous execution.
       # If the container is still running, the app will be
       # executed inside of this container instance.
       #
       # Default: false
       resume: true|false

       # Attach to the container if still running, rather than
       # executing the app again. Only makes sense for interactive
       # sessions like a shell running as app in the container.
       #
       # Default: false
       attach: true|false

       # Optional pilot options in the format:
       # - %name or %name:value
       # Pilot options are not passed to the application call
       # but control the behavior of podman-pilot. An option
       # configured here is always effective and does not have
       # to be given at call time. An option of the same name
       # provided at call time takes precedence over the
       # configured one. As the '%' character is reserved in
       # YAML the option has to be quoted. For the list of
       # available options see the OPTIONS section
       # Example:
       pilot_options:
         - "%ignore_missing_volume_path"

       # Caller arguments for the podman engine in the format:
       # - PODMAN_OPTION_NAME_AND_OPTIONAL_VALUE
       # For details on podman options please consult the
       # podman documentation.
       # Example:
       podman:
         - --storage-opt size=10G
         - --rm
         - -ti

After reading of the app configuration information the application
will be called using the configured engine. If no podman runtime
arguments exists, the following defaults will apply:

- The instance will be removed after the call
- The instance allows for interactive shell sessions

Before an instance is created, podman-pilot checks that the container
images of the flake are present in the podman storage the flake runs
in. These are the container and, for a delta container, its
base_container and layers. A missing image is pulled. If it cannot
be pulled either, podman-pilot stops with an error naming the image
and the podman storage it was looked up in: the system wide or the
rootless setup, its storage.conf, the graphroot and the additional
image stores.

The podman runtime arguments allows to set environment variable
placeholders starting with '%' and followed by the name of the
environment variable. For example %HOME will be replaced to the
value of $HOME of the calling user. If the given placeholder
cannot be translated into an existing environment variable it
will be turned into the variable name, $HOME in the above
example

All caller arguments will be passed to the program call inside
of the instance except for arguments that starts with the '@'
or '%' sign. Caller arguments of this type are only used for
the podman-pilot startup itself. See the OPTIONS section
for the available runtime options.

All options listed below, except for @NAME, can also be set
permanently for an application through the **pilot_options**
setting of the flake configuration. Such an option is always
effective and does not have to be given at call time. Passing
the option at call time takes precedence over the configured
value.

OPTIONS
-------

@NAME

  This allows users to distribute the exact same program call to different
  instances when using a non resume based flake setup. In an
  interactive bash with bash-completion installed, the selectors
  of the existing instances of the application are completed when
  pressing TAB after the '@', e.g ``myapp @<TAB>``. An existing
  instance is one whose container exists, running or not

%progress

  Show a progress spinner as long as the pilot provisions

%ignore_missing_volume_path

  When provisioning a container with a shared volume setup
  like --volume /host/path:/container/path or -v /host/path:/container/path,
  the default action is to stop with an error when the host path does
  not exist. This option allows to continue even if the host path is
  missing. This can lead to a non functional instance of course, you
  have been warned.

%pull_newer

  Ask the registry for a newer version of the container image each
  time a container instance is created, and pull it if there is one.
  By default an image which is in the local registry is used as it
  is, only an image which is missing is pulled. Updating the image
  is then left to **flake-ctl-podman-pull**\(8).

%prune_images

  Delete the container images which are not used by any container
  anymore each time a container instance is created. This applies to
  all images of the podman setup the flake runs in, not only to the
  ones of this flake, and is therefore not done by default.

%interactive

  Force interactive call style for processes like a shell.
  Usually the pilot automatically detects if called in a
  terminal or not. This options allows to override the
  detection.

%remove

  When running in attach or resume mode, podman-pilot keeps the
  container created such that the call of the same flake can either
  start/attach the container with its entry command or execute
  the command in the resume/running container. If the container
  should be removed at the end of the process execution, pass
  this flake option to the call.

DEBUGGING
---------

podman-pilot provides more inner works details if the following
environment variable is set:

.. code:: bash

   export PILOT_DEBUG=1

FILES
-----

* /usr/share/flakes
* /etc/flakes

AUTHOR
------

Marcus Schäfer

COPYRIGHT
---------

(c) 2022, Elektrobit Automotive GmbH
(c) 2023, Marcus Schäfer
