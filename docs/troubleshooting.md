# Troubleshooting

[Project home](../README.md) · [All guides](../README.md#guides)

For setup, see [Linux](linux.md), [macOS](macos.md), [Windows](windows.md) or
[Bluetooth](bluetooth.md). On Windows, check the [startup log](windows.md#windows-gui-startup)
if the editor closes immediately.

## USB diagnostics and device selection

Run `ptouch doctor` first. Replace `1:5` with the USB address from your report.
The last command prints a label.

```sh
ptouch doctor
ptouch doctor --json
ptouch doctor --probe --json
ptouch info --usb 1:5
ptouch print --usb 1:5 --job-timeout 900 "Label"
```

`doctor` reports the executable and native architectures, linked libusb version,
USB locations, endpoint selection, and Windows PnP driver services. Default
discovery does not open printers or send printer commands. `--probe` also tests
open, claim, and release without detaching kernel drivers or changing alternate
settings. Check each stage in the JSON report. Missing devices remain a valid
report, and enumeration errors appear in `errors`.

Use the actual `BUS:ADDRESS` from your report. USB addresses can change on
reconnect. Multiple matching printers require explicit selection. The GUI lists
USB locations in its Connection selector and preserves connection error messages.
Windows instance IDs can include serial numbers. Redact them before sharing.

## Interrupted jobs

USB jobs have a ten-minute send/readiness limit. Override it with `--job-timeout`
(`--timeout` remains an alias). During printing, the libusb backend allows up to
30 seconds per write for printer flow control, bounded by the remaining job
budget. It checks cancellation every 250 milliseconds and resumes partial writes
from the first unacknowledged byte. Initialization and status-query commands
retain their five-second transfer limit.

Select **Cancel** to stop further USB work. Data already sent can still print.
Completion uses the remaining job budget. A missing completion/readiness
notification reports an unconfirmed outcome and stops a batch. An intermediate
receiving phase alone does not confirm completion on printers without a separate
readiness handshake. Check the printer before retrying to avoid duplicates.
This also applies to older models that previously treated completion timeouts
as success. Reinitialize a library session after a failed or cancelled job.

## Bluetooth

Wake the printer and check its pairing in the system settings.
Run `ptouch bluetooth-list` to find its address. In the editor, use
**Find Bluetooth printers**, select the printer and click **Refresh**.
For tape changes or missing confirmation, see [If a job stops](bluetooth.md#if-a-job-stops).

## NixOS and Wayland

`Found no glutin configs` / `provided display handle is not supported` can occur
when a flake's older glibc cannot load newer system Mesa libraries (for example,
`GLIBC_2.43 not found`). Use v0.15.8 or later and follow the [NixOS build
instructions](building.md#nix-and-nixos). Make the application's `nixpkgs` input follow your
system's input, apply the overlay, and rebuild using the system's `pkgs`.
Using the same package set preserves your system's library overrides. See
[issue #67](https://github.com/vowstar/ptouch-rs/issues/67).

## PT-E550W

PT-E550W USB support uses the model's TZe print areas. If the printer does not
report its tape, select the installed TZe width in the GUI. For CLI printing, use
`--media-width 12` for a 12 mm cassette. The accepted TZe widths are 3.5, 6, 9, 12, 18 and 24 mm.
The CLI also accepts `4` for 3.5 mm tape. For saved layouts, it can use the saved width.
Completion is reported only when the printer confirms it. Otherwise, check that
the printer has stopped before sending another label. The reported firmware 1.25
setup has not been confirmed on hardware.

Upgrade from v0.15.4 to v0.15.5 or later, which includes PT-E550W raster support.
Check [Linux USB permissions](linux.md#usb-permissions) and refresh the connection.
If the problem persists, comment on
[issue #62](https://github.com/vowstar/ptouch-rs/issues/62) with the application
version, tape type/width and `ptouch doctor --json` output.
