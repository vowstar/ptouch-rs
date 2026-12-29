# Label editor

[Project home](../README.md) · [All guides](../README.md#guides)

Open the editor from your application menu or run `ptouch-gui`.
Use `ptouch-gui --offline` to edit and export without opening or polling devices.
Offline previews use the saved design DPI.

## Design a label

1. Select the tape width. With a connected printer, select **Refresh** to read the cassette.
2. Select **Add Text** and enter your text. Use **Font Manager…** to preview typefaces, filter by style and pin favorites.
3. Drag the text into place. Select **Add Image** to include a logo.
4. Use **File > Save** to save a `.ptl` layout with the images embedded.
5. Select **File > Export Image** to save a preview, or **Print…** to check the output before sending it.

To open a Brother P-touch Editor design, see [Import Brother files](layouts.md#import-brother-files).
To use a paired printer, see [Bluetooth printing](bluetooth.md).

## Templates and multiple labels

Select the tape width first. Open **Templates** and choose a panel strip, asset tag, serial numbers, cable flag, cable wrap, parts bin, Wi-Fi QR code or warning sign. Change the example values and review the preview. For a panel strip, measure the distance between port centers and set **Pitch**. Long runs split into strips of up to 500 mm with continuous numbering.

Choose **Generate Label(s)** to edit the result. Leave **Append below existing labels** checked to keep your existing work. If you choose **Generate & Print Preview**, the preview selects the newly generated labels. You can switch to **All labels** before printing.

- Select **+ Add Label** to start a blank label or **Duplicate** to copy one. Click a label to edit it. Each label has its own undo history.
- Right-click a label name to rename it. Drag the right edge to adjust length. Use **File > Restore removed label** to recover the last deletion.
- Choose **Join 2×** above a second label to design at double height. The GUI prints a top strip and a bottom strip. Trim the inner edges and align the design along the seam. **Split 2×** separates the labels again.
- Open **Symbols & Icons…** to add a vector icon or insert a character. Check that your font displays the character.

**Save** stores the whole project and the active label. All labels share a tape width and design DPI. **Export Image** uses the active label. Use **Save As** to keep a copy of an older file. See [project compatibility](layouts.md#layout-format-and-compatibility).

A Wi-Fi QR code contains the network password even when the password text is hidden. Share the saved project and printed code only with intended users. Check a sample barcode with your scanner before printing a batch.

## PT-P900W over Wi-Fi

Experimental since v0.18.0. Connect the printer to a trusted local network
first. Use standard TZe tape suitable for automatic cutting.

1. In **Printer and tape**, open **Connection** and choose **Wi-Fi (PT-P900W)**.
2. Enter the printer’s IP address or use **Find IP** on [Linux](linux.md). Select **Check printer** to read the model and cassette without printing.
3. Check the tape width and preview at 360 dpi. Select **Save IP** to remember this address on this computer. **Forget saved IP** removes it from preferences.
4. Select **Print…** and review the address and quantity. Start with two copies. Choose **Half-cut strip** to keep the backing intact between labels.
5. Leave **Chain printing** off to cut the strip at the end. To continue with another job, turn it on. Press **Feed & Cut** on the printer when you want to release the strip.
6. Select **Confirm & Print**. The editor checks the cassette again. If you changed the tape, select **Check printer** and review the updated preview.

You can send up to 100 identical copies. Choose **Full cut each** for separate labels or **No cuts** to leave the strip attached without cutting between labels.

After sending, the editor checks the printer automatically. **Confirm & Print** becomes available again when the printer reports that it is ready. If a problem persists,
check the output and select **Check printer**. The editor never resends a job.
Count the labels before retrying a transfer.

When Wi-Fi was selected at exit, the editor checks the saved IP once at startup.
You can also launch `ptouch-gui --network 192.0.2.10` with your printer’s IP
to check a different address for this session. Use `--offline` to edit without
connecting. Addresses stay out of label files.

If the printer does not respond, see [Wi-Fi troubleshooting](cli.md#pt-p900w-over-wi-fi).

## Files and shortcuts

Use File to make, open, save or export a layout. Ctrl+S saves to the current
file. Ctrl+Shift+S saves to another file. Use Cmd on macOS.
File > Open Recent keeps your last ten opened or saved layouts across restarts.

Elements has its own scroll area and fixed action buttons. The Up and Down keys
select rows in the list. Ctrl+scroll zooms around the pointer on the canvas.

Open **Info** for the version and a short editing guide.

## Layout tools

- [Move, rotate and repeat objects](layouts.md#free-layout-and-precise-patch-panel-labels) or set exact positions in millimeters.
- [Add shapes and overlays](layouts.md#shapes-layers-and-overlays) or adjust the drawing order.
- [Format part of a text object](layouts.md#rich-text-within-one-object) or mirror a single object or the entire label.
- [Add frames, vertical text, tables and barcodes](layouts.md#frames-vertical-text-tables-and-barcodes).

## Print options

Select **Print…** or press Ctrl+P to preview the current label, even offline. Choose **All labels** for the whole project. Review the quantity and cut mode. **Print 1** immediately sends one copy of that row. **Confirm & Print** sends all preview pages with the chosen copy count.

For a [CSV batch](cli.md#layout-templates-and-batch-printing), select a label containing `{{placeholders}}`, then choose **Load CSV…** in Print Preview. A matching CSV beside the layout is offered as a shortcut. Check the first row before printing the batch.

On supported USB printers, you can feed and cut tape without printing.
On the USB PT-D600, **Auto cut** also requests a cut before printing.
For individual cuts between chained labels, see the [CLI examples](cli.md#cutting-chained-labels).
For fabric iron-on or extra-strength adhesive tapes on the PT-D600, select
**No cut**, avoid **Feed & Cut** and follow
[Brother's special tape instructions](https://support.brother.com/g/b/faqend.aspx?c=us&faqid=faqp00001298_004&lang=en&prod=d600eus).

Supported USB models offer high resolution (360 × 720 dpi) and draft (360 × 180 dpi).

On Linux, connect a [PT-E560BT over Bluetooth](bluetooth.md#linux). Use **Print Options** or **Print Preview** to choose Standard (180 × 180 dpi) or High (180 × 360 dpi). High adds detail along the tape without changing label size. Load laminated or Flexible ID tape and click **Refresh**.

## Print or export a range

In Print Options, select Range and set Start and End. The values use the preview
X ruler after label mirrors. Print and Export corrected image apply any enabled
calibration after the range. Export Image uses the range without calibration.
New and Open select Entire label.
Range settings remain editable during printing. A submitted print keeps the
range captured when Print was clicked.

For command-line examples, see [print or export a range](cli.md#print-or-export-a-range).

## Image shading

Select an image object and choose **Shading**. Start with **Auto**, try **Threshold** for a logo, or choose **Atkinson Dither** for a photo. Use **Shading settings** for finer adjustments. **Reset shading** restores the original settings. Custom shading preserves the embedded image and requires layout format v16. Save a copy if you need to keep editing in an older version.

## Optional print-position calibration

Open **Print Options > Position calibration** to apply a correction in millimeters.
Positive values add leading blank space. Negative values remove leading
blank space. The editor rejects a correction that clips printed content. Correction
is rounded to the output DPI and moves all label content together. It cannot
remove a printer's mechanical feed margin.

Open **Calibration** on the toolbar. Leave **Verify current calibration** off and print the top strip followed by the bottom strip. Use the same quality as your labels. Rotate the bottom strip 180 degrees and align the left cut edges. Enter the signed number where the ticks line up in **Vernier reading**. Check the offset in millimeters. Turn on **Verify current calibration** and print a fresh pair to check that the ticks line up at zero.

The editor remembers settings such as quality, cut mode and calibration for each printer. Check the active profile when changing printers. Save
named profiles for individual printers and cut modes. **Default** disables the
correction. **Export profile** writes a TOML file for CLI use, and **Export
corrected image** previews the applied correction without printing. Layout files
and the ordinary design export retain their original coordinates.

See [CLI calibration](cli.md#calibration) to use an exported profile.

## Launch options

`ptouch-gui --help` lists launch options, and `ptouch-gui --version` prints the
version. Both work without a display or printer connection.

`ptouch-gui --smoke-test` renders three frames and exits without starting the
printer worker. This mode requires a working display and graphics context.
