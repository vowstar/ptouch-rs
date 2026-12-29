# Bluetooth printing

[Project home](../README.md) · [All guides](../README.md#guides)

The editor and CLI default to USB. Pair the printer in your system settings
before selecting it in ptouch-rs. Windows supports [USB](windows.md) only.

## Linux

Use ptouch-rs 0.17.0 or later and pair the printer in your desktop's Bluetooth settings.
Linux uses BlueZ to list paired printers.
If two adapters have the same pairing, keep it on the adapter you want to use.

For the **PT-P710BT**, the Bluetooth name includes the last four digits of the serial number.

On the **PT-D610BT**, select **Home > Settings > Bluetooth > Bluetooth (On/Off) > On**.
If both devices show a [pairing code](https://support.brother.com/g/b/faqend.aspx?c=us_ot&faqid=faqp00001461_030&lang=en&prod=d610bteus),
check that the codes match and confirm on both devices.
The printer must advertise the Serial Port Profile.

The PT-P710BT and PT-D610BT have automatic cutters. The CLI requests a final cut by default.
Use `--chain` to skip that cut or `--precut` to request a cut before printing.
See [CSV batches and copies](cli.md#layout-templates-and-batch-printing).

The **PT-E560BT** also uses the Serial Port Profile on Linux. [A contributor](https://github.com/vowstar/ptouch-rs/pull/96) tested consecutive labels and high resolution on hardware.

For finer detail along the tape, load [laminated tape](https://download.brother.com/welcome/docp100901/cv_pte3e5_eng_raster_100.pdf#page=42) or [Flexible ID tape tested on the PT-E560BT](https://github.com/vowstar/ptouch-rs/pull/101). Click **Refresh** after changing the cassette. Select **High** (180 × 360 dpi) in **Print Options** or **Print Preview**. Standard (180 × 180 dpi) and High use the same label dimensions.

In the CLI, add `--quality high` to the print command. For example, `ptouch print --bluetooth AA:BB:CC:DD:EE:FF --quality high "Panel A"` prints a high-resolution label on the PT-E560BT.

Use `--half-cut` for peelable labels on compatible tape. For tape that needs scissors, use `--special-tape` without `--precut` or `--half-cut`. Try a single label before printing a batch.

## macOS

Pair the PT-P300BT in Bluetooth settings. Allow Bluetooth access for the editor
or the terminal that runs the CLI. No serial device node or Python package is required.

Use 12 mm tape. The printer has 64 printable dots centered in a 128-dot raster at 180 dpi.
The driver rejects other widths and marks outside this area. Cut each label by hand.
The CLI rejects `--chain`, `--precut` and non-standard quality modes before connecting.

The editor runs Bluetooth operations in a separate process.
See the [Rust API notes](api.md#macos-bluetooth) for native connection handling.

## Print from the editor

1. Select **Find Bluetooth printers** and choose the printer under **Connection**.
2. Select **Refresh** after waking the printer or changing the tape.
3. Check the tape width and preview, then select **Print**.

## Print from the CLI

Run `ptouch bluetooth-list` and replace the example address with your printer's address.
On macOS the list includes other paired devices. Select a PT-P300BT.

```sh
ptouch bluetooth-list
ptouch info --bluetooth AA:BB:CC:DD:EE:FF
ptouch print --bluetooth AA:BB:CC:DD:EE:FF "Hello"
```

Use `ptouch info --bluetooth AA:BB:CC:DD:EE:FF --debug` for raw status codes.
For an example that uses Cargo, see [building from source](building.md#run-from-source).

## If a job stops

The CLI checks the cassette before each copy and CSV row. If the reported tape width,
type or colors change, it stops before sending the next page. Check the installed tape and the last
printed label before restarting the job.

If the printer does not confirm completion, check the output before you print again.
The application does not automatically resend a label. Wait for the printer to stop.
If the editor shows **Printer has stopped**, select it to refresh the status.
