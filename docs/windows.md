# Windows setup

[Project home](../README.md) · [All guides](../README.md#guides)

## Windows GUI startup

Extract `ptouch-windows-arm64.zip` on Windows ARM64 or
`ptouch-windows-amd64.zip` on Windows x64, then open `ptouch-gui.exe`.
The command-line tool is in `cli/ptouch.exe`.

The Windows GUI uses Direct3D 12 and automatically retries with Windows software
rendering if graphics initialization fails. Double-click the GUI executable to
start it. If both attempts fail, the error dialog can show the saved report.
The report is saved at `%LOCALAPPDATA%\ptouch-rs\startup.log`, with
`%TEMP%\ptouch-rs\startup.log` as a fallback if that location is unavailable.

## USB drivers

PT-P700 and PT-P710BT can use the built-in Windows `usbprint.sys` driver.
Keep the existing driver and close other printer applications. The GUI and
`ptouch info` connect automatically when one verified printer is available.
With multiple printers, select the one you want.

The connection list and `ptouch doctor` also show other supported raster models
that Windows has bound to `usbprint`. These entries are marked experimental
until hardware testing confirms status and printing. Select the model in the
GUI or copy its instance ID from `ptouch doctor`. Run these commands from the extracted folder.

```powershell
.\cli\ptouch.exe info --usbprint 'INSTANCE_ID_FROM_DOCTOR'
.\cli\ptouch.exe print --usbprint 'INSTANCE_ID_FROM_DOCTOR' 'Hello'
```

If the printer has an Editor Lite mode, turn it off to use raster printing.
WinUSB printers use libusb. `--usb BUS:ADDRESS` explicitly selects that path.
Only replace the driver if you need WinUSB. The Brother software will then lose access to the printer.
You can restore the driver in Device Manager by uninstalling or rolling back the replacement.

1. Download [Zadig](https://zadig.akeo.ie/).
2. Plug in the printer, then choose `Options > List All Devices`.
3. Select your printer in the list (Brother VID `04F9`).
4. Pick `WinUSB` as the target driver and click `Replace Driver`.
5. Run `ptouch info` again.

See [USB diagnostics and device selection](troubleshooting.md#usb-diagnostics-and-device-selection)
to identify a printer, set a job timeout or check a connection error.

## Windows ARM64 installation failures

An ARM64 executable does not change the printer's driver binding. Windows 11
can emulate x64 applications, but kernel drivers need native ARM64 support.
A compatible P-touch bound to `usbprint` can use the native backend above.
WinUSB uses libusb.

The Brother printer driver and the Windows USB transport driver are separate.
Windows can load its built-in `usbprint.sys` without the Brother package.
See Microsoft's [USB printer driver documentation](https://learn.microsoft.com/en-us/windows-hardware/drivers/print/usb-printing).
The current libusb backend still requires a compatible binding, normally WinUSB,
as described in the [libusb Windows documentation](https://github.com/libusb/libusb/wiki/Windows).
Zadig is one installation tool. Keep an existing WinUSB or compatible
`usbprint` binding when it already works.

Zadig 2.8 added ARM64 WinUSB installation support. Installation can still fail
because Windows rejects a generated driver package's signature. See
[libwdi #289](https://github.com/pbatard/libwdi/issues/289). The generic error
alone does not establish that this is the cause on a particular machine.

For an installation failure, collect the complete Zadig log, Windows build,
device hardware IDs, and the matching section of `%SystemRoot%\inf\setupapi.dev.log`.
Remove unrelated device identifiers before sharing logs.

Selecting the system `winusb.inf` file alone does not supply a device-specific
binding. Microsoft's [WinUSB installation guide](https://learn.microsoft.com/en-us/windows-hardware/drivers/usbcon/winusb-installation)
describes device matching, interface GUID registration, and signed catalog files.
A custom INF requires a valid signed package. Disabling signature enforcement
is not part of the project's installation procedure.

ARM64 acceptance requires status reads, single and chained labels, cutting,
long labels, device removal, and reconnect tests on the actual printer.
Keep driver-binding failures separate from application startup failures.

## Experimental USBPRINT status probe

The separate Windows example sends a raster status request to a P-touch
bound to `usbprint`. Some models do not answer this request. The probe sends
no labels, reset commands, or cut commands and changes no driver settings.

Download `usbprint-probe-windows-arm64.exe` for Windows ARM64 or
`usbprint-probe-windows-amd64.exe` for Windows x64 from the release assets.
This example uses Windows ARM64.

```powershell
.\usbprint-probe-windows-arm64.exe --list
.\usbprint-probe-windows-arm64.exe --status 'DEVICE_PATH_FROM_LIST'
```

You can also build and run the tool from source.

```powershell
cargo run -p ptouch-core --example usbprint_probe -- --list
cargo run -p ptouch-core --example usbprint_probe -- --status 'DEVICE_PATH_FROM_LIST'
```

Copy the complete device path from `--list`. The probe checks it against currently
present supported interfaces before opening it exclusively. An occupied device
reports an error. Close other printer applications before testing.

Status I/O runs in a child process with a 15-second watchdog. On timeout, the
parent terminates and reaps the child. The probe never retries a short write.
A successful status query establishes only that one exchange worked. It does
not establish printing, cancellation, or spooler coexistence support.

## USBPRINT implementation and verification

The native backend uses SetupAPI hardware IDs to select a raster model from
the device table. It opens the selected interface exclusively. Automatic
selection requires one physical printer and a verified USBPRINT model.
After a failed or partial write, the application stops the job.

USBPRINT I/O runs in a private process launched from the same application binary.
Overlapped reads and writes retain their buffers until completion or acknowledged
cancellation. A raster write can wait up to 30 seconds within the remaining
job budget. The parent enforces an outer deadline and stops an unresponsive
worker. Check the printer before retrying an interrupted job.

Windows CI exercises native I/O through named pipes, worker deadlines and
cancellation, both application worker entry points, and malformed IPC requests.
CI also checks the GUI and console executable subsystems in debug and release
builds. Hidden worker launches must preserve stdin/stdout communication.
These checks do not replace physical printer acceptance.

See [hardware acceptance](building.md#arm64-usb-hardware-acceptance) for physical printer tests.
