# Linux setup

[Project home](../README.md) · [All guides](../README.md#guides)

Download the `.deb` or `.rpm` for your architecture from the
[latest release](https://github.com/vowstar/ptouch-rs/releases/latest).
The packages install the editor, CLI, desktop entry, icon and udev rule.
Open **P-Touch** in your application menu or run `ptouch-gui`.

For the PT-P900W, use Wi-Fi in the [editor](gui.md#pt-p900w-over-wi-fi) or [CLI](cli.md#pt-p900w-over-wi-fi).
You can skip USB permissions when using Wi-Fi.

In the editor, **Find IP** uses `avahi-browse` and a running `avahi-daemon`
to list local IPv4 addresses advertising `_pdl-datastream._tcp` on port 9100.
Other printer models may appear. Pick your printer’s IP and select **Check printer**
to verify it. If the list is empty or Avahi is unavailable, enter the IP manually.

For Bluetooth, use version 0.17.0 or later and follow the [BlueZ pairing instructions](bluetooth.md#linux).
For NixOS, use the [system package set](building.md#nix-and-nixos).

## Package requirements

The GNU/Linux release binaries target glibc 2.17 or newer on amd64 and arm64.
The package checks install the release builds on Ubuntu 18.04, 24.04 and 26.04,
AlmaLinux 8 and Fedora 44. The raw CLI binary also needs the system's
`libudev.so.1`. The raw GUI needs the system's OpenGL, windowing and input
libraries. The Debian and RPM packages declare these dependencies.

The editor requires OpenGL 2.0 or later. On ARM64 the Debian package uses
`arm64` and the RPM uses `aarch64`.

## USB permissions

The packages install the rule and reload udev. For a manual installation,
run these commands from the source directory.

```sh
sudo cp data/udev/20-usb-ptouch-permissions.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
sudo udevadm trigger
```

## Desktop integration

For a manual installation, put `ptouch-gui` on your `PATH` and install the
desktop entry and icon from the source directory.

```sh
sudo install -Dm644 data/io.github.vowstar.ptouch-gui.desktop \
  /usr/share/applications/io.github.vowstar.ptouch-gui.desktop
sudo install -Dm644 data/io.github.vowstar.ptouch-gui.svg \
  /usr/share/icons/hicolor/scalable/apps/io.github.vowstar.ptouch-gui.svg
sudo gtk-update-icon-cache -f /usr/share/icons/hicolor 2>/dev/null || true
```

If the printer does not appear, check [USB discovery](troubleshooting.md#usb-diagnostics-and-device-selection).
For graphics startup errors on NixOS, see [OpenGL troubleshooting](troubleshooting.md#nixos-and-wayland).
