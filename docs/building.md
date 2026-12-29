# Build from source

[Project home](../README.md) · [All guides](../README.md#guides)

Use stable Rust. Run the commands from the repository root.

## Dependencies

| Platform | Install |
| --- | --- |
| Debian or Ubuntu | `sudo apt install libusb-1.0-0-dev libudev-dev` |
| Arch Linux | `sudo pacman -S libusb` |
| Gentoo | `sudo emerge dev-libs/libusb` |
| macOS | Xcode command-line tools |
| Windows | MSVC C++ build tools and Windows SDK. Include the ARM64 C++ tools for ARM64 builds. |

Linux builds use udev. The Linux Bluetooth integration tests also need
`dbus-daemon` on `PATH` to start a private bus. The tests simulate a printer.
The binaries include libusb through the `rusb` vendored feature.

## Build and install

```sh
cargo build --release --workspace --locked
```

The binaries are `target/release/ptouch` and `target/release/ptouch-gui`.
On Windows, both have the `.exe` extension. To install them in Cargo's bin
directory (`~/.cargo/bin` by default), run these commands.

```sh
cargo install --path crates/ptouch-cli --locked
cargo install --path crates/ptouch-gui --locked
```

## Run from source

For example, list paired Bluetooth devices on Linux or macOS.
Use your printer's address in the status query.

```sh
cargo run -p ptouch-cli -- bluetooth-list
cargo run -p ptouch-cli -- info --bluetooth AA:BB:CC:DD:EE:FF
```

See [Bluetooth printing](bluetooth.md) for pairing and model restrictions.

## Nix and NixOS

```sh
nix build          # build ptouch-gui
nix run .#ptouch -- --help
nix develop        # dev shell
nix flake check    # cargo fmt, clippy and the workspace tests
```

On NixOS, build with your system's package set so the GUI and the system's
OpenGL drivers use compatible libraries. Add ptouch-rs to your flake inputs.

```nix
inputs.ptouch-rs.url = "github:vowstar/ptouch-rs";
inputs.ptouch-rs.inputs.nixpkgs.follows = "nixpkgs";
```

Apply the overlay in your NixOS configuration. Pass `inputs` through
`specialArgs` or capture it from the flake's `outputs`.

```nix
{ pkgs, inputs, ... }:
{
  nixpkgs.overlays = [ inputs.ptouch-rs.overlays.default ];
  environment.systemPackages = [ pkgs.ptouch-gui pkgs.ptouch-cli ];
  services.udev.packages = [ pkgs.ptouch-cli ];
  hardware.graphics.enable = true;
}
```

The overlay uses your system's `pkgs` and overrides. Standalone `nix build`
and `nix run` use this repository's lock file. A newer system Mesa can
require a newer glibc. See [NixOS troubleshooting](troubleshooting.md#nixos-and-wayland).
Keep your lock file for reproducible builds. Updating nixpkgs can change the build.

## Application icon

Edit `data/io.github.vowstar.ptouch-gui.svg`, then run `scripts/gen-icons.sh`.
The script requires `rsvg-convert`, `magick` and `python3`. Commit the generated
files so users can build without a rasterizer.

- `crates/ptouch-gui/assets/icon.png` embedded as the runtime window icon
- `data/windows/ptouch-gui.ico` embedded into the `.exe` by `build.rs`
- `data/macos/ptouch-gui.icns` copied into the macOS app by `scripts/macos-package.py`

CI checks that the generated icons match the SVG.

## Platforms and hardware tests

Windows and Linux ARM64 downloads start with v0.8.4. macOS ARM64 downloads
are also available for v0.8.3. See the [release history](https://github.com/vowstar/ptouch-rs/releases)
for the files included in each version.

The Windows GUI uses Direct3D 12 with automatic software fallback. Linux and
macOS use OpenGL 2.0 or later. Native CI rendering does not validate a physical
host's GPU driver.

| Platform | Rust target | Native CI runner | Hardware validation |
| --- | --- | --- | --- |
| Linux x64 | `x86_64-unknown-linux-gnu` | `ubuntu-latest` | PT-P710BT and PT-D610BT verified over USB. The [contributor](https://github.com/vowstar/ptouch-rs/pull/86) confirmed Bluetooth discovery, editor status, CLI single-label printing and final cut on both. |
| Linux ARM64 | `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm` | PT-P710BT acceptance pending |
| Windows x64 | `x86_64-pc-windows-msvc` | `windows-latest` | Separate from CI |
| Windows ARM64 | `aarch64-pc-windows-msvc` | `windows-11-arm` | PT-P710BT single-label printing confirmed |
| macOS ARM64 | `aarch64-apple-darwin` | `macos-26` | PT-P300BT Bluetooth verified. PT-E720BT USB and cutting confirmed |

CI builds and tests each target natively, validates binary architecture, and
runs CLI startup and GUI rendering checks. These checks do not exercise a printer.
CI verifies the macOS app ZIP on the macOS 26 build runner and downloads the
same ZIP on a fresh macOS 15 runner. Releases use separate installation
runners for both versions.

Linux installation tests run in a fresh container for each distribution and
display protocol. Expand the installation log for each architecture to see
individual results. The Linux ARM64 packages use Debian `arm64` and RPM `aarch64` metadata.
Nix checks cover both Linux architectures.

## ARM64 USB hardware acceptance

Run the following on actual Linux ARM64, Windows ARM64, and macOS ARM64 hosts.
Record the commit, binary checksum, OS version, model, tape, connection type,
driver binding, result, and relevant diagnostic output for each case.

| Case | Required observation |
| --- | --- |
| Architecture and GUI | Native ARM64 executable starts and renders a label preview |
| Discovery and access | `doctor` identifies the device. Explicit selection opens the intended printer |
| Status | Tape width and printer errors match the physical printer |
| Single label | Text orientation, margins, output, and cut match the preview |
| Chained labels | Multiple labels finish in order without duplicate or missing output |
| Long label | Printing survives transient silence within the configured job limit |
| Missing confirmation | UI reports an unknown outcome. No automatic retry or later batch page |
| Cancel | Further transmission stops. UI recovers after the current bounded transfer |
| Unplug and reconnect | Error is preserved. Refreshed device selection reconnects successfully |
| Multiple devices | Automatic selection refuses ambiguity. Explicit selection remains isolated |
| Driver coexistence | A busy device reports an error without driver replacement |

Windows additionally requires testing with ordinary user permissions. Hosted
Windows runners run as administrators and cannot establish this property.
Retain the existing Linux udev and macOS USB access procedures.

A Windows 11 ARM64 user confirmed single-label printing on PT-P710BT with v0.8.6
in [#20](https://github.com/vowstar/ptouch-rs/issues/20#issuecomment-6075544246).
The remaining hardware cases above still require validation.
Do not run untrusted pull-request code on a runner connected to a printer.
The Windows USBPRINT probe remains experimental until separate hardware evidence
establishes bidirectional communication and resource cleanup under failure.
