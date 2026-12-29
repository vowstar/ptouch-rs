# Command line

[Project home](../README.md) · [All guides](../README.md#guides)

Run `ptouch --help` to list commands or `ptouch print --help` for print options.
From the extracted Windows ZIP folder, use `.\cli\ptouch.exe` in place of `ptouch`.
Printing uses USB by default. You can also select a [Bluetooth printer](bluetooth.md)
or a [PT-P900W over Wi-Fi](#pt-p900w-over-wi-fi).

## Print and export

For offline text or image export, use `-o` with `-w` to set the printable height in pixels.
A saved layout already includes the tape width and design DPI.

```sh
# Print text
ptouch print "Hello World"

# Multi-line text
ptouch print "Line 1" "Line 2"

# Print with options
ptouch print "Label" -f "DejaVu Sans" -s 32 -a center

# Print image (PNG, JPEG, BMP, SVG, etc.)
ptouch print -i logo.png

# Text + image + cut mark
ptouch print "Name" -i photo.png -c

# Mirror the whole label left-right (e.g. clear tape read from the back)
ptouch print "MIRROR" --flip-h

# Export to image file (no printer needed, format from extension)
ptouch print "Preview" -o label.png -w 76
ptouch print "Preview" -o label.bmp -w 76

# Print a layout designed in the GUI (images are embedded in the file)
ptouch print --layout label.ptl

# Render a layout to an image without a printer (uses the saved tape width)
ptouch print --layout label.ptl -o label.png

# Export the second label of a multi-label project
ptouch print --layout project.ptl --track 2 -o second.png

# Convert a Brother P-touch Editor 5.x .lbx file to a native .ptl layout
ptouch import label.lbx -o label.ptl

# Print or export a .lbx file directly (auto-detected by extension)
ptouch print --layout label.lbx -o label.png

# Show printer info
ptouch info

# List supported models
ptouch list
```

For device selection, see [USB diagnostics](troubleshooting.md#usb-diagnostics-and-device-selection).
For a [multi-label project](gui.md#templates-and-multiple-labels), `--layout` uses the label active at the last save. Use `--track N` to choose another label, counting from 1. Printing and image export use one label at a time and honor its length and margins. Use the GUI to split a joined design into two strips.

See [Import Brother files](layouts.md#import-brother-files) for sheet selection and conversion limits.

## PT-P900W over Wi-Fi

Experimental since v0.18.0. To print from the editor instead, see
[Wi-Fi in the label editor](gui.md#pt-p900w-over-wi-fi).

Connect the printer to your network first. Find its IP address in your router's
device list. Replace `192.0.2.10` in the examples below with that address.

**Check the printer first.** This reads the model and cassette without feeding
or cutting tape.

```sh
ptouch info --network 192.0.2.10
```

**Print one label.** Check that the reported width matches the cassette.
Use standard TZe tape suitable for automatic cutting. The printer feeds and
cuts the label at the end.

```sh
ptouch print --network 192.0.2.10 "Wi-Fi test"
```

**Try two copies before a long run.** Half cut leaves the backing intact
between labels. The printer should cut through the backing at the end.

```sh
ptouch print --network 192.0.2.10 --copies 2 --half-cut "Asset tag"
```

Use up to 100 copies per job. On Wi-Fi, `--chain` keeps the strip attached
for another job. On its own it leaves the strip uncut. Add `--half-cut` to
cut the label layer between copies while keeping the backing intact. Omit
`--chain` on the final job or press **Feed & Cut** on the printer to release
the strip. See the [cutting options](gui.md#pt-p900w-over-wi-fi).

For a saved layout, replace the text with `--layout label.ptl`. All copies
travel in one job. `--job-timeout` covers the whole transfer. “Sent” means
the computer finished writing the job. Count the labels before retrying
an interrupted transfer to avoid duplicates.

| What happened | What to check |
| --- | --- |
| No status reply | Check the IP address and network connection. Status uses SNMPv2c read access on UDP 161 with the `public` community. |
| Status works but the print port does not open | Check that raw printing on TCP 9100 is enabled on the printer. |
| Nothing printed after sending | Check the cassette, cover and printer indicators before sending another label. |
| Wrong model or unexpected status | Run `ptouch info --network 192.0.2.10 --debug` with your printer's IP and share the model code and error in [#91](https://github.com/vowstar/ptouch-rs/issues/91). Omit your IP address. |

Use a trusted local network. Status and print data travel unencrypted.
The CLI supports 1 to 100 identical copies at standard quality on 3.5, 6,
9, 12, 18, 24 or 36 mm TZe tape. CSV, precut and special media are unavailable
on this connection.

## Print or export a range

Specify the start and end positions in millimeters on the preview X ruler.
The range applies after label mirroring and before calibration.

```sh
ptouch print --layout label.ptl --range 10 30
ptouch print --layout label.ptl --range 10 30 -o section.png
```

If a CSV row is too short, the program stops the job and keeps earlier output.

## Calibration

To measure the difference between the two cut margins, print one strip at a time using the same tape and connection. Each strip uses about 75 mm plus the printer margins.

```sh
ptouch print --vernier top
ptouch print --vernier bottom
```

Turn the bottom strip 180 degrees and align the left cut edges. Find the best alignment between ticks of **the same value**. Each short tick adds half a unit. Multiply the signed reading by 0.5 mm. For example, a reading of −2 gives `--offset-mm -1`. If two readings are close, start with the smaller absolute correction and test one label. For an offline 180 dpi preview, add `--tape-width 76 --output strip.png`.

Use an [exported profile](gui.md#optional-print-position-calibration) or a single offset in millimeters.

```sh
ptouch print --layout ports.ptl --calibration desk-printer.toml
ptouch print --layout ports.ptl --offset-mm 1.5 --output corrected.png
```

Omitting both options preserves the existing print behavior, including device
margin commands. A direct offset and a profile are mutually exclusive. CLI
exports, copies and CSV rows use the same correction at their output DPI.

## Layout templates and batch printing

You can use `{{name}}` placeholders in text, table cells and barcode data.
The editor shows and saves the placeholders. Supply values in the CLI with
`--set` or a CSV file. Try the [patch panel example](layouts.md#patch-panel-example)
for a complete template and an offline preview command.
CLI substitution retains fixed allocations and content transforms.
Content-sized v7 allocations remeasure the replacement text and reflow their sequence.

USB and Linux Bluetooth printers print CSV rows and their copies as one
strip by default. Only the final copy of the last row requests a final feed and
cut. `--chain` keeps the strip open. USB models with manual cutters, such as
the PT-1230PC, need manual cutting after feeding. The macOS PT-P300BT feeds
each copy separately for manual cutting.

The CLI looks ahead one row when printing a strip. If a later row fails to
parse or render, it finishes the last valid row according to `--chain` and
reports the error. A printer communication error stops the batch. Check the
last label before submitting it again.

```sh
# See which placeholders a layout declares
ptouch print --layout badge.ptl --list-vars

# Fill placeholders for a single label
ptouch print --layout badge.ptl --set name=Alice --set id=A001

# Use the CSV headers as placeholder names and print one label per row
ptouch print --layout badge.ptl --csv people.csv

# Batch to image files instead of a printer ({n} is the row number)
ptouch print --layout badge.ptl --csv people.csv -o 'badge-{n}.png'

# CSV from stdin, with a constant value applied to every row
cat people.csv | ptouch print --layout badge.ptl --csv - --set dept=Eng
```

If the reported tape changes, Bluetooth printing stops before sending the next label.
Check the cassette and the last printed row before resuming.

## Cutting chained labels

Use tape suitable for the automatic cutter. For fabric iron-on and extra-strength
adhesive tapes, follow [Brother's PT-D600 special tape instructions](https://support.brother.com/g/b/faqend.aspx?c=us&faqid=faqp00001298_004&lang=en&prod=d600eus).
Omitting `--precut` alone does not prevent the final cut.

On USB, `--precut` sends the command even if `ptouch list` omits `precut` for
your model. The CLI warns once for unverified models and known manual cutters.
A manual cutter still requires you to cut the tape. The `--cut` option only
prints a dashed mark.

On a PT-D600 with standard laminated TZe tape, use `--precut` to separate
labels. Add `--chain` to keep the tape in place between print jobs. Omit
`--chain` on the last label to feed and cut the tape.

```sh
ptouch print --precut --chain "Adapters"
ptouch print --precut --chain "Power Cables"
ptouch print --precut "Video Cables"
```

For identical labels, use `ptouch print --precut --copies 3 "Adapters"`.
With CSV input, `--precut` requests a cut before every copy of every row.
The printer can cut off a short blank strip before the first label.

On the **PT-E310BT over USB**, use `--precut` with `--copies` or `--csv` and omit `--chain`. Use the manual cutter whenever the printer prompts you. The printer feeds the tape at the end of the batch. You may still see a short blank strip at the start, but there should be no extra strip between labels.

## Print options

| Flag | Long | Description |
|------|------|-------------|
| | `TEXT...` | Text lines (max 4) |
| `-l` | `--layout` | Print a `.ptl` or `.lbx` file and ignore ad hoc content flags |
| | `--set` | Set a layout placeholder, `KEY=VALUE` (repeatable) |
| | `--csv` | Batch-print one label per CSV row (`-` for stdin) |
| | `--list-vars` | List the placeholders a layout declares, then exit |
| | `--allow-missing` | Render placeholders with no value as blank |
| `-i` | `--image` | Image file path |
| `-o` | `--output` | Export to image file instead of printing |
| `-f` | `--font` | Font name (defaults to DejaVuSans) |
| `-s` | `--size` | Font size in points (auto if omitted) |
| `-m` | `--margin` | Top/bottom margin in pixels |
| `-a` | `--align` | Align text to the left, center or right |
| `-w` | `--tape-width` | Force tape width in pixels (with `-o`) |
| `-c` | `--cut` | Add cut mark |
| `-p` | `--pad` | Add padding in pixels |
| | `--flip-h` | Mirror the whole label left-right (horizontal) |
| | `--flip-v` | Mirror the whole label top-bottom (vertical) |
| | `--chain` | Skip final feed/cut (chained labels) |
| | `--precut` | [Request a cut before each label](#cutting-chained-labels) |
| | `--binarize` | Choose `auto`, `threshold`, `dither`, `atkinson`, `bayer`, `halftone` or `hybrid` |
| | `--copies` | Number of copies (1 to 100 over Wi-Fi) |
| | `--half-cut` | Keep the backing intact between labels on supported printers and tapes |
| | `--special-tape` | Disable cutting on supported USB or Bluetooth printers. Wi-Fi rejects this option. |
| | `--vernier top` or `--vernier bottom` | Print or export a single calibration strip |
| | `--quality` | `standard`, `high` or `draft` on supported models |
| | `--range START_MM END_MM` | Print or export a ruler interval |
| | `--calibration FILE` | Apply a saved TOML calibration profile |
| | `--offset-mm MM` | Set a direct position correction |
| | `--media-width MM` | Select the installed TZe width if a USB PT-E550W does not report it |
| | `--usb BUS:ADDRESS` | Select a USB device from `ptouch doctor` |
| | `--usbprint INSTANCE_ID` | Select a Windows USBPRINT device |
| | `--network IP` | Send a job to a [PT-P900W over Wi-Fi](#pt-p900w-over-wi-fi) |
| | `--bluetooth ADDRESS` | Select a [paired Bluetooth printer](bluetooth.md) |
| | `--job-timeout` | Maximum seconds to send a job and wait for confirmation where available (alias `--timeout`) |
| | `--debug` | Enable debug output |
