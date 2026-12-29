# ptouch-rs

Design, preview and print labels for Brother P-touch printers. Use the desktop
editor or the `ptouch` command line. You can export images without a printer.

## Download the label editor

| Computer | Download |
| --- | --- |
| Windows Intel or AMD (x64) | [Label editor](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-windows-amd64.zip) |
| Windows ARM or Snapdragon | [Label editor](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-windows-arm64.zip) |
| Mac with Apple silicon | [Label editor](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-gui-macos-arm64.app.zip) |
| Linux x64 or ARM64 | [Debian and RPM packages](https://github.com/vowstar/ptouch-rs/releases/latest) |

On Windows, extract the ZIP and open `ptouch-gui.exe`. The command-line tool is
in `cli/ptouch.exe`. On a Mac, follow the [installation steps](#macos-installation).
On Linux, choose the [package for your system](#prebuilt-packages).

![Image and layout editing.](https://github.com/user-attachments/assets/a9ccb464-9cb2-496e-941a-1b1da9c91068)

## Quick start

### GUI

1. Open the editor and select **Add Text**. Type your label.
2. Check the tape width and preview. Select **File > Export Image** to save an image.
3. To print over USB, connect a [supported printer](#supported-printers). Select **Refresh**, check the preview and select **Print**.

Use `ptouch-gui --offline` to edit without accessing a printer.
See the [editor guide](docs/gui.md) for saving, importing and printing layouts.

### CLI usage

On Windows, run `.\cli\ptouch.exe` from the extracted folder in place of `ptouch`.
On macOS, [download the CLI separately](docs/macos.md#command-line).

Create an offline preview with a printable height of 76 pixels.

```sh
ptouch print "Hello" -w 76 -o hello.png
```

To print over USB, check the installed tape first.

```sh
ptouch info
ptouch print "Hello"
```

The [CLI guide](docs/cli.md) covers images, saved layouts, print options and CSV batches.

## Features

- Arrange text, images, shapes, frames, tables and barcodes on independent layers.
- Position objects in millimeters or repeat them at fixed intervals for patch panels.
- Format text within a label, use vertical writing or mirror the design.
- Start from [eight editable templates](docs/gui.md#templates-and-multiple-labels), edit labels in a vertical stack and preview a whole batch before printing.
- Save self-contained `.ptl` files or import Brother P-touch Editor 5.x `.lbx` files.
- Print templates from CSV, chain labels or export PNG, JPEG, BMP, GIF, TIFF and WebP images.

## Supported printers

USB is the default. Run `ptouch list` for the full USB model list. Supported models include
PT-9200DX, PT-2300, PT-2420PC, PT-9500PC, PT-9700PC, PT-2450PC, PT-18R,
PT-1950, PT-2700, PT-1230PC, PT-2430PC, PT-2730, PT-H500, PT-E500, PT-E550W,
PT-P700, PT-P750W, PT-D410, PT-D450, PT-D460BT, PT-D600, PT-D610BT,
PT-P710BT, PT-E310BT, PT-E510, PT-E560BT and PT-E720BT.

Tape widths include 3.5, 6, 9, 12, 18, 24 and 36 mm, depending on the printer.
For the PT-E550W, see
[manual tape selection](docs/troubleshooting.md#pt-e550w).

### PT-P900W over Wi-Fi

In the [editor](docs/gui.md#pt-p900w-over-wi-fi), select **Wi-Fi (PT-P900W)**,
enter the IP address and select **Check printer**. Choose **Save IP** to remember it.
The editor and [CLI](docs/cli.md#pt-p900w-over-wi-fi) both accept `--network IP`
and support up to 100 copies, half cut and chain printing. Wi-Fi is experimental.

### Bluetooth

| Platform | Supported printers | Setup |
| --- | --- | --- |
| Linux | PT-P710BT, PT-D610BT and PT-E560BT | [Pair with BlueZ](docs/bluetooth.md#linux) |
| macOS | PT-P300BT with 12 mm tape | [Pair in Bluetooth settings](docs/bluetooth.md#macos) |
| Windows | No Bluetooth support | [Windows drivers](docs/windows.md) |

Linux Bluetooth requires version 0.17.0 or later. If your package is older,
[build from source](docs/building.md).

Pair the printer first. In the editor, select **Find Bluetooth printers**.
In the CLI, use `ptouch bluetooth-list` to find its address.

## Prebuilt packages

The [latest release](https://github.com/vowstar/ptouch-rs/releases/latest) includes
standalone command-line tools and `SHA256SUMS` for the downloads.

- On **Linux**, install the `.deb` or `.rpm` for your architecture. Both include
  the editor, CLI, desktop icon and USB rule. Release binaries require glibc 2.17
  or newer. See [Linux requirements](docs/linux.md).
- On **Windows**, choose the x64 or ARM64 ZIP. See [Windows setup](docs/windows.md)
  for printer drivers and startup problems.

### macOS installation

On Apple silicon, extract `ptouch-gui-macos-arm64.app.zip` and move `ptouch-gui.app`
to Applications. The app has an ad-hoc signature and is not notarized.
If macOS blocks it, see the [Mac setup guide](docs/macos.md).

## Guides

| Task | Guide |
| --- | --- |
| Set up a printer | [Linux](docs/linux.md) · [Windows](docs/windows.md) · [macOS](docs/macos.md) · [Bluetooth](docs/bluetooth.md) |
| Design a label | [Editor](docs/gui.md) · [Layout and positioning](docs/layouts.md) · [Import Brother files](docs/layouts.md#import-brother-files) |
| Automate printing | [Command line](docs/cli.md) · [CSV templates](docs/cli.md#layout-templates-and-batch-printing) · [AI / MCP server](docs/mcp.md) |
| Develop with ptouch-rs | [Build from source](docs/building.md) · [Rust API and protocol](docs/api.md) |

### Building

Use stable Rust and `cargo build --release --workspace --locked`.
The [build guide](docs/building.md) lists platform dependencies and
[NixOS settings](docs/building.md#nix-and-nixos).

### Troubleshooting

Start with `ptouch doctor` for USB discovery. See [diagnostics and troubleshooting](docs/troubleshooting.md)
for connection errors, unconfirmed jobs and platform-specific fixes.

## License

The printer protocol and device layer derive from
[ptouch-print](https://git.familie-radermacher.ch/linux/ptouch-print.git)
by Dominic Radermacher and the ptouch-print contributors. Thank you for the
reverse engineering that made this project possible.

The project and distributed binaries use [GPL-3.0-or-later](LICENSE).
The following table summarizes the source file SPDX headers.

| Source | License |
| --- | --- |
| `crates/ptouch-core/` except the Linux Bluetooth files below | GPL-3.0-or-later |
| `crates/ptouch-core/src/bluetooth/linux.rs` and `crates/ptouch-core/src/bluetooth/linux/` | MIT |
| `crates/ptouch-render/src/raster.rs` | GPL-3.0-or-later |
| Other `ptouch-render` sources, `ptouch-cli`, `ptouch-gui`, `ptouch-mcp` and `tests/support/bluez.rs` | MIT |

See [LICENSE-MIT](LICENSE-MIT) for the MIT terms and [NOTICE](NOTICE) for credits.
