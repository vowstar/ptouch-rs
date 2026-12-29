# Label layouts

[Project home](../README.md) · [All guides](../README.md#guides)

Use the [editor](gui.md) to arrange objects or the [CLI](cli.md) to print a saved design.
Run the example commands from the repository root.

- [Position objects](#free-layout-and-precise-patch-panel-labels) · [Repeat a row](#select-and-repeat-objects) · [Patch panel example](#patch-panel-example)
- [File format](#layout-format-and-compatibility) · [Shapes and overlays](#shapes-layers-and-overlays) · [Rich text](#rich-text-within-one-object)
- [Frames, tables and barcodes](#frames-vertical-text-tables-and-barcodes) · [Import Brother files](#import-brother-files)

## Free layout and precise patch-panel labels

Select an object on the canvas or in the element list. Its blue dashed frame
has a square handle for proportional scaling and a round handle for rotation.
Both follow the rotated content. Click empty canvas space to clear selection.
With one object selected, use **Adjust layout…** to change its positioning and spacing.

The properties panel shows X, Y, and the right edge. The Positions table shows
these coordinates for all objects. Position mode changes keep content dimensions.
A position mode change can move mirrored content by a maximum of two output
pixels on each axis. For a mode change that changes the label length, clear
Flip horizontal in the left panel first.

**Free positioning** moves the whole object without moving its neighbours.
New text starts with **Auto width** sizing. Its measured ink height targets
80% of the printable height and its width follows the text and font. Manual
scaling switches free text to **Manual** sizing so its frame does not change
again on release. Select **Auto width** to restore automatic width. Images
keep their aspect ratio, including intentional transparent source margins.

**In sequence** places objects horizontally after their predecessor. Choose
**Fixed** allocation width for port labels whose positions must survive text,
font and rotation changes, or **Auto width** to reflow the sequence as
text grows. New or duplicated sequence objects follow the selected object and
inherit its layout settings. Free objects start 3 mm after the rightmost object.

During **Adjust layout…**, an orange dashed allocation replaces the active blue
handles. The content remains faint blue for reference. Related allocations are
fainter orange. Drag an allocation to reorder within its sequence, its square
handle to resize it, or its left gap handle to adjust spacing. The canvas shows
the resulting arrangement while dragging. Ordinary blue-frame dragging never
silently becomes a reorder operation.

Drag sequence rows in the element list to change their physical order. Free
objects retain their coordinates when list order changes. Their context menu
provides **Swap positions with previous**. **Swap content with previous** exchanges
content and its transforms between fixed allocations, retaining template positions.
**Up/Down** reorders within the current sequence. Sequence headers show their fixed
X origin. Dragging into another sequence explicitly moves the object and its
attachments, retaining its gap and both origins. Independent rows can appear
between sequence members without changing their positions or links.

For one continuous row, click **Connect** at the next sequence header. This joins
the whole sequence and preserves its current positions. Select its first object
and adjust **Gap before** to change the spacing. Attached rows never count as
layout predecessors. Switching to **Free positioning** unlinks only that object
and leaves its neighbours in place.

## Select and repeat objects

Use Ctrl-click or Cmd-click in Elements to add or remove an object from the
selection. Shift-click selects a list range. On the canvas, use Shift-click or
drag from an empty area to select several objects. Free objects can move together.
Use Arrange selected to set sequence positions and gaps. Properties with
different values show Different values. A copy or deletion includes attached
objects and is one Undo step.
Under **Content dimensions**, edit **Width** and **Height** separately. Enable Keep proportions
to scale both dimensions together. Use Item width to change sequence spacing.

Select one object and use Repeat to make a row. Total items includes the selected
object. Select Replace text with numbers to use numbers from 1. Enable Print
cut lines between items for separators. End line adds a separator after the last
item. The [24-port example](../examples/patch-panel-24-ports.ptl) has 14.5 mm items
and 3.35 mm gaps.

Gap center keeps an attached object at the center of the gap after its host. The last item
uses its saved End gap. A horizontal move changes the attachment to manual
positioning. Gap center uses format v14. Older files keep their attachment
positions until you enable this setting.

Sequence reordering and connecting use format v13. Every object retains its own
incoming gap, even while it is first in a sequence. Moving it back restores its
spacing. Older files keep their format and appearance until a structural edit.
Untouched older layouts combine black pixels at overlaps. White remains transparent.

## Space and alignment

**Allocation width** reserves the object's full space in a sequence. **Gap before**
adds empty space outside that allocation. Use **Align within allocation** to align
the content without moving or resizing the allocation. Alignment follows the tape
axes even for rotated or mirrored objects.

For a separator centred in a 2.8 mm spacer, set its **Allocation width** to
**2.8 mm** and **Gap before** to **0 mm**, then choose horizontal **Center**.
The line stays 0.3 mm thick. Setting Gap before to 2.8 mm instead puts all that
space before the line. See [the separator example](../examples/patch-panel-separators.ptl).

New layouts keep content inside the printable area. Fixed sequence allocations
also constrain their content unless **Keep content inside allocation** is turned
off. Boundary feedback explains when a transform cannot fit. **Fit inside**
shrinks content proportionally and enables automatic text sizing. Resizing an
allocation does not silently change the text's font size. Existing layouts
retain their saved behaviour until positioning or sizing is explicitly changed.
For an object that follows its allocation, clear **Follow allocation size**
before you change the position mode.

## Editing and rulers

One complete mouse drag is one **Undo** step. **Esc** cancels the current drag.
Ctrl+Z undoes and Ctrl+Shift+Z or Ctrl+Y redoes (Cmd on macOS). Text, formatting,
geometry and ordering participate in document history. Hold Shift while rotating
to snap to 15° increments. The canvas offers an optional 0.1 mm snap.
Use the arrow keys for 0.1 mm steps. Hold Shift for 1 mm steps.

Use **Duplicate**, its context menu entry,
or Ctrl+D/Cmd+D to copy an object with its settings. Free-positioned copies are
appended to the list and placed after the label's rightmost object. Sequence
copies are inserted after the source and reflow the following objects.

The X and Y millimeter rulers remain visible while scrolling and use the original
print geometry even when the preview texture is reduced. The Y ruler covers the
full nominal tape width. Light bands mark the printable area and dark bands mark the edges. Their
boundaries align on the tape and ruler. Edge placement is schematic when the
printer's exact vertical head offset is unknown. Property coordinates still use
the printable area's top-left origin. Numeric fields accept `14.5` or `14,5`.
Press Enter or leave the field to apply the complete value.

Turn off whole-label horizontal mirroring before mouse transforms or arrow-key
movement. Numeric editing remains available. Per-object mirroring and whole-label
vertical mirroring support mouse transforms.

Use **Add Image** or **Change File...** for PNG, SVG and SVGZ images. Source bytes
are embedded in `.ptl` files, so reopening does not require the original file.
Embed linked images in the SVG source. **Line spacing** controls text baseline
distance (0.5–3.0 times the font size). 1.20 preserves the original spacing.
Automatic text fitting preserves glyph proportions and rich text size ratios.
Fixed font sizes use points and report clipping when too large.

## Patch panel example

The [patch panel example](../examples/patch-panel.ptl) has three 10 mm boxes starting
at 5, 18, and 31 mm, with 3 mm gaps.

```sh
# Offline preview at the saved design DPI. An empty second port retains its box
ptouch print --layout examples/patch-panel.ptl \
  --set port1=LAN1 --set port2= --set port3=UPLINK -o patch-panel.png

# Print the complete layout as one label, with no cuts between ports
ptouch print --layout examples/patch-panel.ptl \
  --set port1=LAN1 --set port2=LAN2 --set port3=UPLINK
```

Coordinates start at the **printable area's top-left**. Printer feed and cutter
offsets can add leading tape. Measure these offsets on the device before using
the first coordinate as a cut-edge measurement.
Each allocation sets the next relative start to its own right edge, even if it was
moved backwards with absolute positioning. Negative/non-finite allocation coordinates,
zero or excessive dimensions, and allocations beyond the printable tape height are
errors. Object center offsets can be negative. Bounds are rounded from absolute
physical positions, so repeated ports do not accumulate pixel-rounding drift.

## Layout format and compatibility

Ordinary single-label `.ptl` files keep their existing format. A [multi-label project](gui.md#templates-and-multiple-labels) or a label with project settings uses a TOML container with `project_version = 1`, shared settings in `[layout]` and one `[[studio.tracks]]` table per label. The saved `studio.active_track` is zero-based. The CLI counts `--track` from 1. Open projects with v0.21.0 or later. Use v0.22.0 or later to edit and print [joined labels](gui.md#templates-and-multiple-labels).

Layouts use the lowest format version required by their features. The optional
`[elements.layout]` table, introduced in v7, stores positioning, width sizing and containment.

```toml
[elements.layout]
placement = "flow" # "free" for independent positioning
width = "fixed"    # "content" to measure text width automatically
constrain = true
padding_mm = 0.5
```

`frame` stores the allocation or free object's bounding frame. `content_box`
stores the unrotated content size and offset. Content-sized text is measured at
the saved design DPI, keeping physical flow spacing independent of output DPI.
Free objects use frame X/Y, zero content offsets and zero allocation padding. The same
policies drive preview, templates, CLI export and printing.

Versions 1–11 retain their rendering and version when saved without new features.
Independent content needs v4, custom line spacing v5, inline styles v6, and layout
policies v7. Older builds reject unsupported versions. Objects without a
`content_box` keep their original fitting behaviour. Their first content move,
resize or rotation fixes the current content size and requires v4. Previously
clipped content can reappear on that first edit. **Convert to free layout** preserves the exact dimensions of
existing millimeter frames and resolves their positions without rounding
through preview pixels. Legacy natural dimensions are frozen into physical
frames at the selected preview DPI.
Review the result before saving. Legacy automatic text sizing and rotated
images can fit differently in fixed frames. Conversion keeps Padding as an
empty physical frame, preserving its occupied space. On labels with existing
content, zero-width padding and empty natural text receive selectable blank
frames inside the original label length. An entirely empty label receives a
default frame. New free layouts use coordinates/gaps and do not offer a Padding
insertion button. Legacy layouts retain it.

Legacy unboxed text, padding, image sizes, and font margins keep their existing
pixel units. Fixed text frame font sizes use points (1/72 inch).
Offline export uses the saved `dpi`. Printing uses the device DPI to preserve
millimeter positions. The GUI saves a separate design DPI and shows the current
preview DPI. A printer disconnect keeps the last printer preview until **Use
design DPI** is selected. `--tape-width` changes the exported printable height in
pixels. The layout DPI and millimeter coordinates stay the same.

## Shapes, layers and overlays

Open the [example layout](../examples/shapes-overlays.ptl) to try the controls.

**Add Shape** creates a rectangle, ellipse, circle or triangle with the same move,
resize, rotate and mirror controls as text and images. Set its stroke width and
pattern, then choose **None**, **Ink** or **Tape** fill. Tape covers lower layers
with unprinted tape. **None** keeps the interior transparent.

**Layout order** changes sequence placement. **Layers** lists objects front to
back and changes only drawing order. Drag its rows or use **Front**, **Forward**,
**Backward** and **Back**. Select covered objects from Layers or the canvas's
**Select layer** context menu.

Under **Attachment**, **Add overlay** adds text, an image or a shape linked to
the selected layout box. **Attach to…** links an existing object, preserving its
position and removing it from its sequence. It follows that box through moves,
resizing and sequence reordering. Its own size and rotation stay independent.
Attachments have one level. **Detach** keeps the current position. Changing an
anchor preserves position. **Align to anchor** clears its millimeter offsets.
Duplicating a host includes its overlays. Deleting it detaches them in place.

New free-layout images respect source transparency. **Use image transparency**
controls this for existing images. Transparent pixels reveal lower layers and
opaque white covers them. Partial alpha becomes binary coverage. Source images
remain embedded in the layout.

These features require format **v12**, shared by preview, templates, CLI export
and printing. Shape content stores rectangle, ellipse or triangle geometry (circle uses equal
dimensions), physical strokes and `none`/`ink`/`paper` fill. Images store
`preserve_alpha`. Optional `[elements.scene]` metadata assigns every object a
stable `id` and a `layer`. Larger layers paint later. Its optional `anchor` names
a host ID, alignment fractions and millimeter offsets. Sequence links remain
separate from drawing order. Untouched v1–v11 files keep their version and pixels.
Applications without v12 support reject these files.

## Printed lines

**Add Line** creates a printed guide with solid, dashed or dotted strokes.
Use **Line length** and **Line width** for independent millimeter dimensions.
Corner resizing scales both. Rotate to 90° for a vertical cutting guide.
Dash length and gap use millimeters and retain their physical size when resizing.
Thin strokes round to at least one output dot. Lines support object and label
mirroring, duplication, sequence layout and undo. They do not operate the cutter.
Legacy layouts need explicit conversion before adding lines. Printed lines
require layout format v9.

## Printed borders

Enable **Printed border** on a text or image object. Set the stroke width,
inside spacing and solid, dashed or dotted pattern in millimeters. The border
follows its object's size, position, rotation and mirroring. It is not a separate
element. Fixed boxes fit their content inside the remaining space. **Auto width**
includes the border and spacing in its measurement. Stroke width and dash periods
retain their millimeter values during resizing. Enlarge the object or reduce
spacing if no interior remains. Borders have no fill and require layout format
v10. Fixed sequence allocations retain their positions.

## Rich text within one object

Select text in **Text Content**, then use **B**, **I**, **U**, **S** (strikethrough), the selection font,
or the size field to format that range. With a caret, these controls format the
next text you type. **Text format** shows the affected range. A dash on a style
button indicates mixed formatting. Clicking it applies that style to the whole
selection. Ctrl+B/I/U (Cmd on macOS), **Undo** and **Redo** work with
both text and formatting. Ctrl+Z undoes. Ctrl+Shift+Z or Ctrl+Y redoes. Internal
selected-text copy/paste and object duplication retain styles. External plain
text inherits the insertion style.

**Default font (label)** supplies the font for text without an inline override.
**Auto font size** scales the whole block while preserving the size ratios.
Turn it off to use exact point sizes. Mouse resizing of a fixed-size Object
scales all its inline point sizes together. Fixed layout allocations retain
their spacing when content rotates. Legacy text can use **Convert to free layout** to enable inline styles.

Styled content is shared by GUI, templates and CLI rendering. Template matching
uses the complete text even when a placeholder crosses style boundaries. Its
replacement inherits the placeholder's starting style. Use the millimeter
canvas to review final output. The property editor uses the desktop's text
layout for selection, while the canvas, image exports and printing share the
same renderer. Font availability can affect output on another computer.

Inline styles require document version 6 or later. Keep any higher version already in the file.
Format v6 adds optional `styles` to a text object's content. Each range uses
zero-based Unicode character offsets (end excluded), with its style in a nested
table. This example makes the first four characters bold at 12 points.

```toml
[[elements.content.styles]]
start = 0
end = 4
[elements.content.styles.style]
font_size = 12.0
bold = true
```

Explicit layout policies require v7.
Strikethrough requires v8. Bold/italic use the font family's available faces,
while underline and strikethrough need no special font variants.
Documents without these features retain the original rendering path.

## Frames, vertical text, tables and barcodes

These features use format v15. The editor and CLI share the same renderer.

| Control | Options |
| --- | --- |
| **Add Frame** | Eight geometric styles and six decorative styles. Set stroke and corner sizes in millimeters. Select transparent or opaque tape fill. |
| **Vertical text (top-to-bottom)** | Right-to-left columns (`vertical-rl`), grapheme clusters and rotated vertical punctuation. |
| **Effect** | Outline, shadow, outline with shadow, or invert with an opaque background. |
| **Add Table** | Set column widths and row heights in millimeters. Merge cells with `row_span` and `col_span`. Format inner and outer borders separately. |
| **Add Barcode** | Set module width, quiet zones, a human-readable 1D caption and an opaque background for contrast. |

Geometric frame styles include simple, double, thick-thin, rounded, chamfered,
notched, brackets and stitched. Decorative styles include corner stars, diamonds,
scrolls, pearl border, scalloped and badge. The renderer draws nine sections
to preserve corners as the frame changes size.

Tables hide dividers inside merged cells. They support opaque tape fill,
rich text, alignment, vertical layout and effects in individual cells.

Barcode modules use whole dots at the target DPI. Supported formats include
Code 128 (automatic A/B/C), Code 39 (optional Mod-43 check digit), Code 93,
EAN-13, EAN-8, UPC-A, ITF (optional bearer bars), Codabar, QR Code (L/M/Q/H)
and Data Matrix (ECC 200).

## Import Brother files

Import P-touch Editor 5.x `.lbx` files (ZIP and XML) into native `.ptl` v15
layouts, or render them directly. Use **File > Import .lbx...** or **File > Open**.
The editor opens the import as a new, unsaved layout. **Save** writes a `.ptl` file
and leaves the original unchanged.

Review the import notice for substitutions, missing fonts and skipped items.
The CLI prints these warnings to standard error.

```sh
# The default output is <input-stem>.ptl. Use -o - for standard output.
ptouch import label.lbx -o label.ptl

# Select a specific sheet when the .lbx contains multiple sheets
ptouch import multi.lbx --sheet "Sheet 2" -o sheet2.ptl

# Render or print a .lbx file directly
ptouch print --layout label.lbx -o preview.png
ptouch print --layout label.lbx
```

| Feature in `.lbx` | Import behavior |
|---|---|
| Text (`text:text`, `stringItem`, vertical, effects) | Native text object with bold/italic/underline/strikethrough spans, alignment, vertical layout, and outline/shadow/invert effects |
| Embedded images (`image:image` TIFF/BMP/PNG/JPEG) | Decoded and losslessly re-encoded as PNG with alpha, trimming, color-key transparency, and reverse support |
| Shapes, lines, polygons, nested `pt:group` | Mapped to native rectangles, ellipses, triangles, rounded frames, and rotated horizontal/vertical/diagonal lines. Groups are unpacked recursively |
| Frames (`draw:frame`) | `SIMPLE` mapped to geometric frames. `SPECIAL`/`SPECIAL2` substituted with clean-room decorative frames (with warning) |
| Tables (`table:table`) | Mapped to native `ObjectContent::Table` with row/column dimensions, spans, and cell text |
| Barcodes (`barcode:barcode`) | `CODE128`/`EAN128`, `CODE39`, `CODE93`, `EAN13`/`ISBN`, `EAN8`, `UPCA`, `ITF`, `CODABAR`, `QRCODE`, `DATAMATRIX` mapped to native barcodes. Other protocols (e.g. `PDF417`, `MAXICODE`, `AZTECCODE`) skipped with warning |
| Fixed length (`autoLength="false"`) | Preserved with a trailing blank padding allocation when content ends before the printable width |
| Proprietary fonts (e.g. `AppleGaramondLight`) | Font name preserved. Falls back to an installed system font with a notice in the GUI |
| Built-in clipart/symbols, database merge fields, legacy OLE2 `.lbx` (3.x/4.x) | Clipart/symbols/database nodes skipped with warning. Legacy binary OLE2 `.lbx` rejected with a clear message |
