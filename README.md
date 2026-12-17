# ptouch-rs

Rust CLI and label editor for Brother P-Touch printers over USB and
[Bluetooth](#bluetooth).

Download the label editor for your computer:

| Computer | Download |
| --- | --- |
| Windows Intel or AMD (x64) | [Label editor](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-windows-amd64.zip) |
| Windows ARM or Snapdragon | [Label editor](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-windows-arm64.zip) |
| Mac with Apple silicon | [Label editor](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-gui-macos-arm64.app.zip) |

On Windows, extract the ZIP and open `ptouch-gui.exe`. The command-line tool is
in `cli/ptouch.exe`.

For Linux packages and command-line tools, see [Prebuilt Packages](#prebuilt-packages).
For Mac setup, see [macOS installation](#macos-installation).

![Image and layout editing.](https://github.com/user-attachments/assets/a9ccb464-9cb2-496e-941a-1b1da9c91068)

## Features

- Print text labels with custom font, size, alignment and rotation
- Print images (PNG, JPEG, GIF, BMP, TIFF, WebP, SVG, and more)
- Compose text, images, printed lines, shapes, decorative frames, grid tables,
  and 1D/2D barcodes with independent drawing layers
- Vertical top-to-bottom text (`vertical-rl`) and monochrome text effects
  (outline, shadow, outline + shadow, invert)
- Position fixed text boxes in millimeters, with absolute coordinates or gaps
  after the previous box; preview with a millimeter ruler
- Save and reload designs as self-contained `.ptl` layout files (images
  embedded), or import Brother P-touch Editor 5.x `.lbx` files from the CLI or GUI
- Template layouts with `{{name}}` placeholders (in text, table cells, and
  barcodes) and batch-print from a CSV
- Chain print and multi-copy support
- Print quality modes on 360 dpi models (high resolution 360x720, draft 360x180)
- GUI with live preview, zoom, and drag-and-drop element reordering
- Export to image (PNG, JPEG, BMP, GIF, TIFF, WebP) without a printer connected
- Feed and cut tape without printing

Use File to make, open, save or export a layout. Ctrl+S saves to the current
file. Ctrl+Shift+S saves to another file. Use Cmd on macOS.
File > Open Recent keeps your last ten opened or saved layouts across restarts.

Elements has its own scroll area and fixed action buttons. The Up and Down keys
select rows in the list. Ctrl+scroll zooms around the pointer on the canvas.

## Supported Printers

PT-9200DX, PT-2300, PT-2420PC, PT-9500PC, PT-9700PC, PT-2450PC, PT-18R,
PT-1950, PT-2700, PT-1230PC, PT-2430PC, PT-2730, PT-H500, PT-E500, PT-E550W,
PT-P700, PT-P750W, PT-D410, PT-D450, PT-D460BT, PT-D600, PT-D610BT,
PT-P710BT, PT-E310BT, PT-E560BT, PT-E720BT and more.

PT-E720BT USB printing with 24 mm laminated tape and automatic cutting was
[confirmed on Apple silicon](https://github.com/vowstar/ptouch-rs/issues/49#issuecomment-6564949140)
with v0.15.0.

PT-E550W USB support uses the model's TZe print areas. If the printer does not
report its tape, select the installed TZe width in the GUI. CLI printing accepts
`--media-width 12` for a 12 mm cassette, or uses the width saved in a layout.
Completion is reported only when the printer confirms it. Otherwise, check that
the printer has stopped before sending another label. The reported firmware 1.25
setup has not been confirmed on hardware; see [troubleshooting](#troubleshooting).

Tape widths: 3.5mm, 6mm, 9mm, 12mm, 18mm, 24mm, 36mm.

## Building

Requires Rust stable toolchain.

**Linux** (libusb + udev):

```sh
sudo apt install libusb-1.0-0-dev libudev-dev   # Debian/Ubuntu
sudo pacman -S libusb                            # Arch
sudo emerge dev-libs/libusb                      # Gentoo
cargo build --release --workspace
```

**macOS**: install the Xcode command-line tools.

**Windows**: install the MSVC C++ build tools and Windows SDK. ARM64 builds
require the ARM64 C++ tools. No separate libusb installation is needed.

```sh
cargo build --release --workspace
```

Binaries: `target/release/ptouch` (CLI), `target/release/ptouch-gui` (GUI).

To install both binaries from this checkout into Cargo's bin directory
(`~/.cargo/bin` by default):

```sh
cargo install --path crates/ptouch-cli --locked
cargo install --path crates/ptouch-gui --locked
```

libusb is compiled in statically (`rusb` vendored), so the binaries carry no
external libusb dependency.

**Nix** (flake at the repository root):

```sh
nix build          # ptouch-gui; `nix run .#ptouch` runs the CLI
nix develop        # dev shell
nix flake check    # cargo fmt, clippy and the workspace tests
```

On NixOS, build with your system's package set so the GUI and the system's
OpenGL drivers use compatible libraries. Add the flake as an input:

```nix
inputs.ptouch-rs.url = "github:vowstar/ptouch-rs";
inputs.ptouch-rs.inputs.nixpkgs.follows = "nixpkgs";
```

Then apply its overlay in your NixOS configuration (with `inputs` passed to the
module through `specialArgs`, or captured from your flake's `outputs`):

```nix
{ pkgs, inputs, ... }:
{
  nixpkgs.overlays = [ inputs.ptouch-rs.overlays.default ];
  environment.systemPackages = [ pkgs.ptouch-gui pkgs.ptouch-cli ];
  services.udev.packages = [ pkgs.ptouch-cli ];
  hardware.graphics.enable = true;
}
```

The overlay uses the caller's `pkgs`, including its overrides. Standalone
`nix build` and `nix run` use this repository's lock file; mixing that runtime
with a newer system Mesa can fail to load drivers and produce a glutin/EGL
startup error. Updating this repository's lock may help one system, while
aligning the inputs and using the overlay keeps the application on your
system's package set. Updating your own nixpkgs can still introduce build
changes; retain your lock file for reproducible builds.

## Bluetooth

| Printer | [macOS](#macos) | [Linux](#linux) | Windows |
| --- | :---: | :---: | :---: |
| [PT-P300BT](#pt-p300bt) | ✅ | ❓ | ❌ |
| [PT-P710BT](#pt-p710bt) | ❓ | ✅ | ❌ |
| [PT-D610BT](#pt-d610bt) | ❓ | ✅ | ❌ |

✅ Verified on hardware · ❓ Model support and testing needed · ❌ No Bluetooth backend

## macOS

Contributors with a Mac and a PT-P710BT or PT-D610BT can help add and test
Bluetooth support for those models.

### PT-P300BT

The macOS CLI can use the native RFCOMM backend for an already-paired PT-P300BT.
Pair the printer in macOS Bluetooth settings and grant Bluetooth access to the
terminal. Without `--bluetooth`, the CLI continues to select USB printers.

```sh
CARGO_HOME=/tmp/ptouch-bt-cargo cargo run -p ptouch-cli -- bluetooth-list
CARGO_HOME=/tmp/ptouch-bt-cargo cargo run -p ptouch-cli -- info --bluetooth AA:BB:CC:DD:EE:FF
CARGO_HOME=/tmp/ptouch-bt-cargo cargo run -p ptouch-cli -- print --bluetooth AA:BB:CC:DD:EE:FF "Hello"
```

Replace the address with your paired printer's address. Text, images, saved
layouts, CSV batches, and multiple copies use the normal CLI rendering flow.
PT-P300BT rejects `--chain`, `--precut`, and non-standard quality modes before
connecting. Cargo artifacts stay in the checkout and dependencies in the
specified temporary cache. No Python packages or Bluetooth serial device nodes
are required.

The first profile supports the physically verified 12mm tape, with 64 printable
dots centered in 128-dot raster transfer lines at 180 dpi. Other widths and marks
outside that area are rejected. Printing waits for the printer's completion
notification, checks errors, and never automatically retries a failed job.
The PT-P300BT has a manual cutter.

The GUI on macOS also lists paired PT-P300BT printers in its **Connection**
selector. Select the printer and click **Refresh** to query its tape, then compose
and print through the normal preview workflow. Bluetooth operations run outside
the interface process so connecting and printing do not block window updates.

Library users can also open `ptouch_core::BluetoothDevice`, call `init`, prepare
16-byte raster lines using bottom-to-top dot order, then call `print_raster` and
`close`. Native objects stay on the main thread and cannot be sent or shared
across threads. Close assumes exclusive ownership and also disconnects the printer's
baseband connection. Apple's baseband close is synchronous. If an async write
never completes, one transfer buffer is conservatively retained to avoid freeing
memory still potentially used by Bluetooth; this only occurs on a failed
connection, which is then closed.

## Linux

Pair the printer in your desktop's Bluetooth settings (BlueZ). The CLI uses
USB by default. Replace the example address with the one from `bluetooth-list`.

```sh
ptouch bluetooth-list
ptouch info --bluetooth AA:BB:CC:DD:EE:FF
ptouch print --bluetooth AA:BB:CC:DD:EE:FF "Hello"
```

In the GUI, click `Find Bluetooth printers` and select your printer under
`Connection`. Click `Refresh` after waking the printer or changing tape.
Check the preview and click `Print`.

Both models cut automatically after printing. In the CLI, use `--chain` to
skip the final cut or `--precut` to cut before printing.

### PT-P710BT

The Bluetooth name includes the last four digits of the serial number.

### PT-D610BT

On the printer, select `Home → Settings → Bluetooth → Bluetooth (On/Off) → On`.
If both devices show a [pairing code](https://support.brother.com/g/b/faqend.aspx?c=us_ot&faqid=faqp00001461_030&lang=en&prod=d610bteus),
check that the codes match and confirm on both devices.

## Prebuilt Packages

The release workflow publishes downloads on the
[releases page](https://github.com/vowstar/ptouch-rs/releases):

- **Linux amd64 / arm64**: `.deb` and `.rpm` that install the CLI, the GUI, the desktop entry,
  the icon, and the udev rule (the post-install step reloads udev), plus the raw
  binaries.
- **macOS**: `ptouch-gui-macos-arm64.app.zip` (a `.app` bundle with the icon)
  and the raw `ptouch` CLI binary. The app is ad-hoc signed and not notarized.
  Follow the [macOS installation steps](#macos-installation).
- **Windows amd64 / arm64**: `ptouch-windows-{arch}.zip` includes the label
  editor `ptouch-gui.exe` and the command-line tool `cli/ptouch.exe`. Extract
  the ZIP before opening the editor. Separate executables remain available
  for command-line users and existing download scripts.
- **Integrity**: `SHA256SUMS` covers every binary and package.

Windows and Linux ARM64 assets are available from v0.8.4. macOS ARM64 assets
already exist in v0.8.3. Check the selected release's asset list.

The GNU/Linux release binaries target glibc 2.17 or newer on amd64 and arm64.
The package checks install the release builds on Ubuntu 18.04, 24.04 and 26.04,
AlmaLinux 8 and Fedora 44. The raw CLI binary also needs the system's
`libudev.so.1`. The raw GUI needs the system's OpenGL, windowing and input
libraries. The Debian and RPM packages declare these dependencies.

The Windows GUI uses Direct3D 12 with automatic software fallback. Linux and
macOS use OpenGL 2.0 or later. Native CI rendering does not validate a physical
host's GPU driver.

| Platform | Rust target | Native CI runner | Hardware validation |
| --- | --- | --- | --- |
| Linux x64 | `x86_64-unknown-linux-gnu` | `ubuntu-latest` | PT-P710BT and PT-D610BT verified over USB. Bluetooth discovery, status, single-label printing and final cut confirmed on both. |
| Linux ARM64 | `aarch64-unknown-linux-gnu` | `ubuntu-24.04-arm` | PT-P710BT acceptance pending |
| Windows x64 | `x86_64-pc-windows-msvc` | `windows-latest` | Separate from CI |
| Windows ARM64 | `aarch64-pc-windows-msvc` | `windows-11-arm` | PT-P710BT single-label printing confirmed |
| macOS ARM64 | `aarch64-apple-darwin` | `macos-latest` | PT-P300BT Bluetooth verified; PT-E720BT USB and cutting confirmed |

CI builds and tests each target natively, validates binary architecture, and
runs CLI startup and GUI rendering checks. These checks do not exercise a printer.
The Linux ARM64 packages use Debian `arm64` and RPM `aarch64` metadata.
Nix checks cover both Linux architectures.

`ptouch-gui --help` lists launch options, and `ptouch-gui --version` prints the
version. Both work without a display or printer connection. `ptouch-gui --offline`
opens the editor without connecting to a printer.

`ptouch-gui --smoke-test` renders three frames and exits without starting the
printer worker. This mode requires a working display and graphics context.

### macOS installation

Extract `ptouch-gui-macos-arm64.app.zip`, move `ptouch-gui.app` to Applications,
and open it. This download is for Macs with Apple silicon.

The app is not notarized. If macOS blocks it, follow
[Apple's instructions for opening an app from an unidentified developer](https://support.apple.com/en-us/102445).
The Open Anyway option is in System Settings, Privacy & Security, when available.
Managed Macs may require help from the organization's administrator.

If macOS reports that the app is damaged, download it again and compare it with
the release's `SHA256SUMS`. A matching checksum confirms the downloaded bytes,
but does not grant permission to run the app. Include the exact message when
reporting an installation problem.

## GUI

```sh
ptouch-gui
```

Use `ptouch-gui --offline` to edit and export without opening or polling USB or
Bluetooth devices. The preview uses the layout's saved design DPI.
**Info** shows the running version and a short editing guide.

Click `Find Bluetooth printers` to see which [supported printers](#bluetooth)
you've paired.

- Live label preview with zoom
- Add/edit/reorder text, images, lines, shapes, frames, tables, 1D/2D barcodes, cut marks, padding
- Vertical text and monochrome text effects (outline, shadow, outline + shadow, invert)
- Free-angle text rotation with auto font sizing
- Mirror the whole label or a single element (horizontal/vertical)
- Tape width selection
- Save layouts (`.ptl`) with images embedded for portability, or import Brother `.lbx` files (`File > Import .lbx...`)
- Print to connected printer or export to image file
- Feed and cut tape without printing

## CLI Usage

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

# Convert a Brother P-touch Editor 5.x .lbx file to a native .ptl layout
ptouch import label.lbx -o label.ptl

# Print or export a .lbx file directly (auto-detected by extension)
ptouch print --layout label.lbx -o label.png

# Show printer info
ptouch info

# List supported models
ptouch list
```

### Print or export a range

In Print Options, select Range and set Start and End. The values use the preview
X ruler after label mirrors. Print and Export corrected image apply any enabled
calibration after the range. Export Image uses the range without calibration.
New and Open select Entire label.
Range settings remain editable during printing. A submitted print keeps the
range captured when Print was clicked.

```sh
ptouch print --layout label.ptl --range 10 30
ptouch print --layout label.ptl --range 10 30 -o section.png
```

If a CSV row is too short, the program stops the job and keeps earlier output.

### Free layout and precise patch-panel labels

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
New text starts with **Auto width** sizing: its measured ink height targets
80% of the printable height and its width follows the text and font. Manual
scaling switches free text to **Manual** sizing so its frame does not change
again on release; select **Auto width** to restore automatic width. Images
keep their aspect ratio, including intentional transparent source margins.

**In sequence** places objects horizontally after their predecessor. Choose
**Fixed** allocation width for port labels whose positions must survive text,
font and rotation changes, or **Auto width** to reflow the sequence as
text grows. New or duplicated sequence objects follow the selected object and
inherit its layout settings. Free objects start 3 mm after the rightmost object.

During **Adjust layout…**, an orange dashed allocation replaces the active blue
handles. The content remains faint blue for reference; related allocations are
fainter orange. Drag an allocation to reorder within its sequence, its square
handle to resize it, or its left gap handle to adjust spacing. The canvas shows
the resulting arrangement while dragging. Ordinary blue-frame dragging never
silently becomes a reorder operation.

Drag sequence rows in the element list to change their physical order. Free
objects retain their coordinates when list order changes; their context menu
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

Use Ctrl-click or Cmd-click in Elements to add or remove an object from the
selection. Shift-click selects a list range. On the canvas, use Shift-click or
drag from an empty area to select several objects. Free objects can move together.
Use Arrange selected to set sequence positions and gaps. Properties with
different values show Different values. A copy or deletion includes attached
objects and is one Undo step.
Content dimensions edits Width and Height separately. Enable Keep proportions
to scale both dimensions together. Use Item width to change sequence spacing.

Select one object and use Repeat to make a row. Total items includes the selected
object. Select Replace text with numbers to use numbers from 1. Enable Print
cut lines between items for separators. End line adds a separator after the last
item. The [24-port example](examples/patch-panel-24-ports.ptl) has 14.5 mm items
and 3.35 mm gaps.

Gap center keeps an attached object at the center of the gap after its host. The last item
uses its saved End gap. A horizontal move changes the attachment to manual
positioning. Gap center uses format v14. Older files keep their attachment
positions until you enable this setting.

Sequence reordering and connecting use format v13. Every object retains its own
incoming gap, even while it is first in a sequence; moving it back restores its
spacing. Older files keep their format and appearance until a structural edit.
The application version is always available at the bottom right. Click it for **Info**.
Untouched older layouts combine black pixels at overlaps; white remains transparent.

**Allocation width** reserves the object's full space in a sequence. **Gap before**
adds empty space outside that allocation. Use **Align within allocation** to align
the content without moving or resizing the allocation; alignment follows the tape
axes even for rotated or mirrored objects.

For a separator centred in a 2.8 mm spacer, set its **Allocation width** to
**2.8 mm** and **Gap before** to **0 mm**, then choose horizontal **Center**.
The line stays 0.3 mm thick. Setting Gap before to 2.8 mm instead puts all that
space before the line. See [the separator example](examples/patch-panel-separators.ptl).

New layouts keep content inside the printable area. Fixed sequence allocations
also constrain their content unless **Keep content inside allocation** is turned
off. Boundary feedback explains when a transform cannot fit. **Fit inside**
shrinks content proportionally and enables automatic text sizing; resizing an
allocation does not silently change the text's font size. Existing layouts
retain their saved behaviour until positioning or sizing is explicitly changed.
For an object that follows its allocation, clear **Follow allocation size**
before you change the position mode.

One complete mouse drag is one **Undo** step. **Esc** cancels the current drag.
Ctrl+Z undoes and Ctrl+Shift+Z or Ctrl+Y redoes (Cmd on macOS). Text, formatting,
geometry and ordering participate in document history. Hold Shift while rotating
to snap to 15° increments. On the canvas, the optional 0.1 mm snap and arrow keys
provide fine position adjustments. Shift moves 1 mm. Use **Duplicate**, its context menu entry,
or Ctrl+D/Cmd+D to copy an object with its settings. Free-positioned copies are
appended to the list and placed after the label's rightmost object. Sequence
copies are inserted after the source and reflow the following objects.

The X and Y millimeter rulers remain visible while scrolling and use the original
print geometry even when the preview texture is reduced. The Y ruler covers the
full nominal tape width: light bands are printable and dark edges are not. Their
boundaries align on the tape and ruler. Edge placement is schematic when the
printer's exact vertical head offset is unknown; property coordinates still use
the printable area's top-left origin. Numeric fields accept `14.5` or `14,5`;
press Enter or leave the field to apply the complete value.

Turn off whole-label horizontal mirroring before mouse transforms or arrow-key
movement. Numeric editing remains available. Per-object mirroring and whole-label
vertical mirroring support mouse transforms.

Use **Add Image** or **Change File...** for PNG, SVG and SVGZ images. Source bytes
are embedded in `.ptl` files, so reopening does not require the original file.
SVG sources should embed linked images. **Line spacing** controls text baseline
distance (0.5–3.0 times the font size); 1.20 preserves the original spacing.
Automatic text fitting preserves glyph proportions and rich text size ratios;
fixed font sizes use points and report clipping when too large.

The [patch panel example](examples/patch-panel.ptl) has three 10 mm boxes starting
at 5, 18, and 31 mm, with 3 mm gaps:

```sh
# Offline preview at the saved design DPI; an empty second port retains its box
ptouch print --layout examples/patch-panel.ptl \
  --set port1=LAN1 --set port2= --set port3=UPLINK -o patch-panel.png

# Print the complete layout as one label, with no cuts between ports
ptouch print --layout examples/patch-panel.ptl \
  --set port1=LAN1 --set port2=LAN2 --set port3=UPLINK
```

Coordinates start at the **printable area's top-left**, not the physical tape
edge or cut. Printer feed and cutter offsets can add leading tape; verify those
on the device before using the first coordinate as a cut-edge measurement.
Each allocation sets the next relative start to its own right edge, even if it was
moved backwards with absolute positioning. Negative/non-finite allocation coordinates,
zero or excessive dimensions, and allocations beyond the printable tape height are
errors; object center offsets may be negative. Bounds are rounded from absolute
physical positions, so repeated ports do not accumulate pixel-rounding drift.

Layouts use the lowest format version required by their features. The optional
`[elements.layout]` table, introduced in v7, stores positioning, width sizing and containment:

```toml
[elements.layout]
placement = "flow" # "free" for independent positioning
width = "fixed"    # "content" to measure text width automatically
constrain = true
padding_mm = 0.5
```

`frame` stores the allocation or free object's bounding frame; `content_box`
stores the unrotated content size and offset. Content-sized text is measured at
the saved design DPI, keeping physical flow spacing independent of output DPI.
Free objects use frame X/Y, zero content offsets and zero allocation padding. The same
policies drive preview, templates, CLI export and printing.

Versions 1–11 retain their rendering and version when saved without new features.
Independent content needs v4, custom line spacing v5, inline styles v6, and layout
policies v7; older builds reject unsupported versions. Objects without a
`content_box` keep their original fitting behaviour. Their first content move,
resize or rotation fixes the current content size and requires v4; previously
clipped content may reappear on that first edit. **Convert to free layout** preserves the exact dimensions of
existing millimeter frames and resolves their positions without rounding
through preview pixels. Legacy natural dimensions are frozen into physical
frames at the selected preview DPI.
Review the result before saving: legacy automatic text sizing and rotated
images may fit differently in fixed frames. Conversion keeps Padding as an
empty physical frame, preserving its occupied space. On labels with existing
content, zero-width padding and empty natural text receive selectable blank
frames inside the original label length; an entirely empty label receives a
default frame. New free layouts use coordinates/gaps and do not offer a Padding
insertion button; legacy layouts retain it.

Legacy unboxed text, padding, image sizes, and font margins keep their existing
pixel units. Fixed text frame font sizes use points (1/72 inch).
Offline export uses the saved `dpi`; printing uses the device DPI to preserve
millimeter positions. The GUI saves a separate design DPI and shows the current
preview DPI. A printer disconnect keeps the last printer preview until **Use
design DPI** is selected. `--tape-width` changes the exported printable height in
pixels, not the layout DPI or its millimeter coordinates.

### Shapes, layers and overlays

Open the [example layout](examples/shapes-overlays.ptl) to try the controls.

**Add Shape** creates a rectangle, ellipse or circle preset with the same move,
resize, rotate and mirror controls as text and images. Set its stroke width and
pattern, then choose **None**, **Ink** or **Tape** fill. Tape covers lower layers
with unprinted tape; None keeps the interior transparent.

**Layout order** changes sequence placement. **Layers** lists objects front to
back and changes only drawing order. Drag its rows or use **Front**, **Forward**,
**Backward** and **Back**. Select covered objects from Layers or the canvas's
**Select layer** context menu.

Under **Attachment**, **Add overlay** adds text, an image or a shape linked to
the selected layout box. **Attach to…** links an existing object, preserving its
position and removing it from its sequence. It follows that box through moves,
resizing and sequence reordering; its own size and rotation stay independent.
Attachments have one level. **Detach** keeps the current position. Changing an
anchor preserves position; **Align to anchor** clears its millimeter offsets.
Duplicating a host includes its overlays. Deleting it detaches them in place.

New free-layout images respect source transparency. **Use image transparency**
controls this for existing images: transparent pixels reveal lower layers and
opaque white covers them. Partial alpha becomes binary coverage. Source images
remain embedded in the layout.

These features require format **v12**, shared by preview, templates, CLI export
and printing. Shape content stores rectangle/ellipse geometry (circle uses equal
dimensions), physical strokes and `none`/`ink`/`paper` fill. Images store
`preserve_alpha`. Optional `[elements.scene]` metadata assigns every object a
stable `id` and a `layer`; larger layers paint later. Its optional `anchor` names
a host ID, alignment fractions and millimeter offsets. Sequence links remain
separate from drawing order. Untouched v1–v11 files keep their version and pixels;
older applications reject v12 instead of discarding its features.

### Printed lines

**Add Line** creates a printed guide with solid, dashed or dotted strokes.
Use **Line length** and **Line width** for independent millimeter dimensions;
corner resizing scales both. Rotate to 90° for a vertical cutting guide.
Dash length and gap use millimeters and retain their physical size when resizing.
Thin strokes round to at least one output dot. Lines support object and label
mirroring, duplication, sequence layout and undo. They do not operate the cutter.
Legacy layouts need explicit conversion before adding lines. Printed lines
require layout format v9.

### Printed borders

Enable **Printed border** on a text or image object. Set the stroke width,
inside spacing and solid, dashed or dotted pattern in millimeters. The border
follows its object's size, position, rotation and mirroring; it is not a separate
element. Fixed boxes fit their content inside the remaining space; **Auto width**
includes the border and spacing in its measurement. Stroke width and dash periods
retain their millimeter values during resizing. Enlarge the object or reduce
spacing if no interior remains. Borders have no fill and require layout format
v10. Fixed sequence allocations retain their positions.

### Rich text within one object

Select text in **Text Content**, then use **B**, **I**, **U**, **S** (strikethrough), the selection font,
or the size field to format that range. With a caret, these controls format the
next text you type. **Text format** shows the affected range; a dash on a style
button indicates mixed formatting. Clicking it applies that style to the whole
selection. Ctrl+B/I/U (Cmd on macOS), **Undo** and **Redo** work with
both text and formatting. Ctrl+Z undoes; Ctrl+Shift+Z or Ctrl+Y redoes. Internal
selected-text copy/paste and object duplication retain styles. External plain
text inherits the insertion style.

**Default font (label)** supplies the font for text without an inline override.
**Auto font size** scales the whole block while preserving the size ratios;
turn it off to use exact point sizes. Mouse resizing of a fixed-size Object
scales all its inline point sizes together. Fixed layout allocations retain
their spacing when content rotates. Legacy text can use **Convert to free layout** to enable inline styles.

Styled content is shared by GUI, templates and CLI rendering. Template matching
uses the complete text even when a placeholder crosses style boundaries; its
replacement inherits the placeholder's starting style. Use the millimeter
canvas to review final output. The property editor uses the desktop's text
layout for selection, while the canvas, image exports and printing share the
same renderer. Font availability can affect output on another computer.

Set the top-level document version to 6 when adding inline styles manually.
Format v6 adds optional `styles` to a text object's content. Each range uses
zero-based Unicode character offsets (end excluded), with its style in a nested
table. For example, this makes the first four characters 12-point bold:

```toml
[[elements.content.styles]]
start = 0
end = 4
[elements.content.styles.style]
font_size = 12.0
bold = true
```

Inline styles need v6; explicit layout policies additionally require v7.
Strikethrough requires v8; bold/italic use the font family's available faces,
while underline and strikethrough need no special font variants.
Documents without these features retain the original rendering path.

### Decorative frames, vertical text, tables and barcodes (format v15)

Layout format v15 adds four native object features shared by `ptouch-gui`, `ptouch-render`, and the CLI:

- **Decorative frames** (**Add Frame**): 14 procedural 9-slice frames (8 geometric styles including simple, double, thick-thin, rounded, chamfered, notched, brackets, stitched, plus 6 decorative styles including corner stars, diamonds, scrolls, pearl border, scalloped, and badge) with millimeter stroke/corner sizing and transparent or opaque tape fill.
- **Vertical text and text effects**: enable **Vertical text (top-to-bottom)** for `vertical-rl` columns with grapheme clustering and rotated vertical punctuation, and choose an **Effect** (`Outline`, `Shadow`, `Outline + Shadow`, or `Invert` with opaque badge masking).
- **Native grid tables** (**Add Table**): millimeter column widths and row heights, merged cells (`row_span`/`col_span`) with suppressed interior dividers, independent outer border and inner grid stroke patterns, opaque tape fill, and per-cell rich text, alignment, vertical layout, and text effects.
- **Native 1D/2D barcodes** (**Add Barcode**): Code 128 (automatic A/B/C encoding), Code 39 (optional Mod-43 check digit), Code 93, EAN-13, EAN-8, UPC-A, ITF (Interleaved 2 of 5, optional bearer bars), Codabar, QR Code (L/M/Q/H error correction), and Data Matrix (ECC 200). Rendered directly onto the monochrome bitmap with exact integer dot widths per module at the target DPI, optional quiet zones, human-readable 1D captions, and opaque tape background fill for scanner contrast.

### Importing Brother P-touch (`.lbx`) files

Modern Brother P-touch Editor 5.x `.lbx` files (ZIP + XML archives) can be imported into native `.ptl` v15 layouts or rendered directly:

```sh
# Convert .lbx to a native .ptl layout (defaults to <input-stem>.ptl; use -o - for stdout)
ptouch import label.lbx -o label.ptl

# Select a specific sheet when the .lbx contains multiple sheets
ptouch import multi.lbx --sheet "Sheet 2" -o sheet2.ptl

# Render or print a .lbx file directly
ptouch print --layout label.lbx -o preview.png
ptouch print --layout label.lbx
```

In `ptouch-gui`, use **File > Import .lbx...** (or choose a `.lbx` file in **File > Open**). Imported files open as a new unsaved layout so **Save** writes a `.ptl` file and never overwrites the original `.lbx`. Any substitutions, missing fonts, or skipped items are listed in an import notice dialog (and printed as `WARN:` lines on stderr in the CLI).

| Feature in `.lbx` | Import behavior |
|---|---|
| Text (`text:text`, `stringItem`, vertical, effects) | Native text object with bold/italic/underline/strikethrough spans, alignment, vertical layout, and outline/shadow/invert effects |
| Embedded images (`image:image` TIFF/BMP/PNG/JPEG) | Decoded and losslessly re-encoded as PNG with alpha, trimming, color-key transparency, and reverse support |
| Shapes, lines, polygons, nested `pt:group` | Mapped to native rectangles, ellipses, triangles, rounded frames, and rotated horizontal/vertical/diagonal lines; groups are unpacked recursively |
| Frames (`draw:frame`) | `SIMPLE` mapped to geometric frames; `SPECIAL`/`SPECIAL2` substituted with clean-room decorative frames (with warning) |
| Tables (`table:table`) | Mapped to native `ObjectContent::Table` with row/column dimensions, spans, and cell text |
| Barcodes (`barcode:barcode`) | `CODE128`/`EAN128`, `CODE39`, `CODE93`, `EAN13`/`ISBN`, `EAN8`, `UPCA`, `ITF`, `CODABAR`, `QRCODE`, `DATAMATRIX` mapped to native barcodes; other protocols (e.g. `PDF417`, `MAXICODE`, `AZTECCODE`) skipped with warning |
| Fixed length (`autoLength="false"`) | Preserved with a trailing blank padding allocation when content ends before the printable width |
| Proprietary fonts (e.g. `AppleGaramondLight`) | Font name preserved; falls back to an installed system font with a notice in the GUI |
| Built-in clipart/symbols, database merge fields, legacy OLE2 `.lbx` (3.x/4.x) | Clipart/symbols/database nodes skipped with warning; legacy binary OLE2 `.lbx` rejected with a clear message |

### Optional print-position calibration

Open **Print Options → Position calibration** to apply a correction in millimeters.
Positive values add leading blank space; negative values remove existing leading
blank space and are rejected if they would cut off printed content. Correction
is rounded to the output DPI and moves all label content together. It cannot
remove a printer's mechanical feed margin.

Calibration starts disabled and resets when choosing another connection. Save
named profiles for individual printers and cut modes; **Default** disables the
correction. **Export profile** writes a TOML file for CLI use, and **Export
corrected image** previews the applied correction without printing. Layout files
and the ordinary design export retain their original coordinates.

```sh
ptouch print --layout ports.ptl --calibration desk-printer.toml
ptouch print --layout ports.ptl --offset-mm 1.5 --output corrected.png
```

Omitting both options preserves the existing print behavior, including device
margin commands. A direct offset and a profile are mutually exclusive. CLI
exports, copies and CSV rows use the same correction at their output DPI.

### Layout templates and batch printing

Text, table cells, and barcode data in a layout may contain `{{name}}` placeholders. Fill them through the CLI
per print, or drive a batch from a CSV file. The GUI edits and saves placeholders
but does not have a variable-value form; its preview shows the literal tokens.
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

# One label per CSV row; the header row names the placeholders
ptouch print --layout badge.ptl --csv people.csv

# Batch to image files instead of a printer ({n} is the row number)
ptouch print --layout badge.ptl --csv people.csv -o 'badge-{n}.png'

# CSV from stdin, with a constant value applied to every row
cat people.csv | ptouch print --layout badge.ptl --csv - --set dept=Eng
```

### Print options

| Flag | Long | Description |
|------|------|-------------|
| | `TEXT...` | Text lines (max 4) |
| `-l` | `--layout` | Print a saved `.ptl` layout or Brother `.lbx` file; overrides content flags |
| | `--set` | Set a layout placeholder, `KEY=VALUE` (repeatable) |
| | `--csv` | Batch-print one label per CSV row (`-` for stdin) |
| | `--list-vars` | List the placeholders a layout declares, then exit |
| | `--allow-missing` | Render placeholders with no value as blank |
| `-i` | `--image` | Image file path |
| `-o` | `--output` | Export to image file instead of printing |
| `-f` | `--font` | Font name (default: DejaVuSans) |
| `-s` | `--size` | Font size in points (auto if omitted) |
| `-m` | `--margin` | Top/bottom margin in pixels |
| `-a` | `--align` | Text alignment: left, center, right |
| `-w` | `--tape-width` | Force tape width in pixels (with `-o`) |
| `-c` | `--cut` | Add cut mark |
| `-p` | `--pad` | Add padding in pixels |
| | `--flip-h` | Mirror the whole label left-right (horizontal) |
| | `--flip-v` | Mirror the whole label top-bottom (vertical) |
| | `--chain` | Skip final feed/cut (chained labels) |
| | `--precut` | Cut before the label |
| | `--binarize` | Binarization: auto, threshold, dither |
| | `--copies` | Number of copies |
| | `--bluetooth ADDRESS` | Select a [paired Bluetooth printer](#bluetooth) |
| | `--job-timeout` | Maximum seconds to send and confirm one label (alias `--timeout`) |
| | `--debug` | Enable debug output |

## USB Permissions (Linux)

The `.deb`/`.rpm` install and load this rule for you. To do it manually, copy
the udev rules file:

```sh
sudo cp data/udev/20-usb-ptouch-permissions.rules /etc/udev/rules.d/
sudo udevadm control --reload-rules
sudo udevadm trigger
```

## Desktop Integration (Linux)

The `.deb`/`.rpm` already install these. To do it manually, install the desktop
entry and icon so `ptouch-gui` appears in your application menu:

```sh
sudo install -Dm644 data/io.github.vowstar.ptouch-gui.desktop \
  /usr/share/applications/io.github.vowstar.ptouch-gui.desktop
sudo install -Dm644 data/io.github.vowstar.ptouch-gui.svg \
  /usr/share/icons/hicolor/scalable/apps/io.github.vowstar.ptouch-gui.svg
sudo gtk-update-icon-cache -f /usr/share/icons/hicolor 2>/dev/null || true
```

## Application Icon

`data/io.github.vowstar.ptouch-gui.svg` is the single source of truth. The
raster forms are generated from it by `scripts/gen-icons.sh` (needs
`rsvg-convert`, `magick`, and `python3`) and committed so normal builds need no
rasterizer:

- `crates/ptouch-gui/assets/icon.png` embedded as the runtime window icon
- `data/windows/ptouch-gui.ico` embedded into the `.exe` by `build.rs`
- `data/macos/ptouch-gui.icns` used by `cargo bundle` for the macOS `.app`

Regenerate after editing the SVG, then commit the result. CI checks that the
committed rasters still match the SVG.

## USB Driver (Windows)

PT-P700 and PT-P710BT can use the built-in Windows `usbprint.sys` driver.
Keep the existing driver and close other printer applications. The GUI and
`ptouch info` connect automatically when one verified printer is available.
With multiple printers, select the one you want.

The connection list and `ptouch doctor` also show other supported raster models
that Windows has bound to `usbprint`. These entries are marked experimental
until hardware testing confirms status and printing. Select the model in the
GUI or copy its instance ID from `ptouch doctor`. From the portable ZIP folder:

```powershell
.\cli\ptouch.exe info --usbprint 'INSTANCE_ID_FROM_DOCTOR'
.\cli\ptouch.exe print --usbprint 'INSTANCE_ID_FROM_DOCTOR' 'Hello'
```

If the printer has an Editor Lite mode, turn it off to use raster printing.
WinUSB printers use libusb. `--usb BUS:ADDRESS` explicitly selects that path.
If a libusb-compatible driver is needed:

1. Download [Zadig](https://zadig.akeo.ie/).
2. Plug in the printer, then choose `Options > List All Devices`.
3. Select your printer in the list (Brother VID `04F9`).
4. Pick `WinUSB` as the target driver and click `Replace Driver`.
5. Run `ptouch info` again.

After this the normal Brother software no longer sees the printer. Undo it any
time by uninstalling or rolling back the driver in Device Manager.

### Windows GUI startup

Extract `ptouch-windows-arm64.zip` on Windows ARM64 or
`ptouch-windows-amd64.zip` on Windows x64, then open `ptouch-gui.exe`.
The command-line tool is in `cli/ptouch.exe`.

The Windows GUI uses Direct3D 12 and automatically retries with Windows software
rendering if graphics initialization fails. Double-click the GUI executable to
start it. If both attempts fail, the error dialog can show the saved report.
The report is saved at `%LOCALAPPDATA%\ptouch-rs\startup.log`, with
`%TEMP%\ptouch-rs\startup.log` as a fallback if that location is unavailable.

### USB diagnostics and device selection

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
Windows instance IDs can include serial numbers; redact them before sharing.

USB jobs have a ten-minute send/readiness limit. Override it with `--job-timeout`
(`--timeout` remains an alias). During printing, the libusb backend allows up to
30 seconds per write for printer flow control, bounded by the remaining job
budget. It checks cancellation every 250 milliseconds and resumes partial writes
from the first unacknowledged byte. Initialization and status-query commands
retain their five-second transfer limit.

The GUI's Cancel button stops further USB work; sent data cannot be recalled.
Completion uses the remaining job budget. A missing completion/readiness
notification reports an unconfirmed outcome and stops a batch; an intermediate
receiving phase alone does not confirm completion on printers without a separate
readiness handshake. Check the printer before retrying to avoid duplicates.
This also applies to older models that previously treated completion timeouts
as success. Reinitialize a library session after a failed or cancelled job.

### Windows ARM64 installation failures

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

### Experimental USBPRINT status probe

The separate Windows example sends a raster status request to a P-touch
bound to `usbprint`. Some models do not answer this request. The probe sends
no labels, reset commands, or cut commands and changes no driver settings.

Download `usbprint-probe-windows-arm64.exe` for Windows ARM64 or
`usbprint-probe-windows-amd64.exe` for Windows x64 from the release assets.
For example, on Windows ARM64:

```powershell
.\usbprint-probe-windows-arm64.exe --list
.\usbprint-probe-windows-arm64.exe --status 'DEVICE_PATH_FROM_LIST'
```

To build the same tool from source:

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

### ARM64 hardware acceptance

Run the following on actual Linux ARM64, Windows ARM64, and macOS ARM64 hosts.
Record the commit, binary checksum, OS version, model, tape, connection type,
driver binding, result, and relevant diagnostic output for each case.

| Case | Required observation |
| --- | --- |
| Architecture and GUI | Native ARM64 executable starts and renders a label preview |
| Discovery and access | `doctor` identifies the device; explicit selection opens the intended printer |
| Status | Tape width and printer errors match the physical printer |
| Single label | Text orientation, margins, output, and cut match the preview |
| Chained labels | Multiple labels finish in order without duplicate or missing output |
| Long label | Printing survives transient silence within the configured job limit |
| Missing confirmation | UI reports an unknown outcome; no automatic retry or later batch page |
| Cancel | Further transmission stops; UI recovers after the current bounded transfer |
| Unplug and reconnect | Error is preserved; refreshed device selection reconnects successfully |
| Multiple devices | Automatic selection refuses ambiguity; explicit selection remains isolated |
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

## USB Driver (macOS)

The prebuilt app includes libusb. Connect a supported printer by USB, open the
label editor and click Refresh. The app selects the model's USB settings
automatically. No Brother driver, Homebrew package or system print queue is
required for this connection.

If claiming the device fails with a busy or access error, make sure the
printer is not added as a print queue in System Settings.

## Troubleshooting

### NixOS / Wayland: GUI cannot initialize OpenGL

`Found no glutin configs` / `provided display handle is not supported` can occur
when a flake's older glibc cannot load newer system Mesa libraries (for example,
`GLIBC_2.43 not found`). Use v0.15.8 or later and follow the [NixOS build
instructions](#building): make the application's `nixpkgs` input follow your
system's input, apply the overlay, and rebuild using the system's `pkgs`.
Updating the upstream lock may help one version combination; aligning the
package sets also keeps your system's library overrides. See
[issue #67](https://github.com/vowstar/ptouch-rs/issues/67).

### PT-E550W: not detected or unsupported raster format

Upgrade from v0.15.4 to v0.15.5 or later, which includes PT-E550W raster support.
Check [Linux USB permissions](#usb-permissions-linux) and refresh the connection.
If tape status is unavailable, select the installed TZe width in the GUI or pass
the matching CLI `--media-width` value. The reported firmware 1.25 setup remains
unverified on hardware. If the problem persists, comment on
[issue #62](https://github.com/vowstar/ptouch-rs/issues/62) with the application
version, tape type/width and `ptouch doctor --json` output.

## Project Structure

```
crates/
  ptouch-core/    -- USB and Bluetooth transports, protocol, device/tape tables
  ptouch-render/  -- Bitmap, text rendering, image loading, raster
  ptouch-cli/     -- CLI binary
  ptouch-gui/     -- GUI binary (egui)
```

## Protocol References

The protocol and device layer is derived from ptouch-print (see License
below). Protocol details are additionally cross-checked against Brother's
published command references and the device behavior documented by other
open source drivers:

- [Brother PT-E310BT/PT-E560BT Raster Command Reference](https://download.brother.com/welcome/docp100901/cv_pte3e5_eng_raster_100.pdf)
- [Brother PT-E550W/PT-P750W/PT-P710BT Raster Command Reference](https://download.brother.com/welcome/docp100064/cv_pte550wp750wp710bt_eng_raster_102.pdf)
- [Brother PT-H500/PT-P700/PT-E500 Raster Command Reference](https://download.brother.com/welcome/docp000771/cv_pth500p700e500_eng_raster_111.pdf)
- [Brother PT-P900/P900W/P950NW Raster Command Reference](https://download.brother.com/welcome/docp100407/cv_ptp900_eng_raster_102.pdf)
- [Brother PT-9700PC/PT-9800PCN ESC/P Command Reference](https://download.brother.com/welcome/docp000584/cv_pt9700_eng_escp_103.pdf)
- [printer-driver-ptouch](https://github.com/philpem/printer-driver-ptouch)
- [rasterprynt](https://github.com/boxine/rasterprynt)
- [pyPTouch](https://github.com/amathieson/pyPTouch)

## License

This project's printer protocol and device layer is derived from
[ptouch-print](https://git.familie-radermacher.ch/linux/ptouch-print.git) by
Dominic Radermacher and the ptouch-print contributors, which is licensed under
the GPLv3. Thanks to them for the reverse engineering that made this possible.

Because of that, the project as a whole and the distributed `ptouch` and
`ptouch-gui` binaries are licensed **GPL-3.0-or-later** (see [LICENSE](LICENSE)).

Per-directory licensing (each source file carries an SPDX header):

| Path | License | Notes |
|------|---------|-------|
| `crates/ptouch-core/` | GPL-3.0-or-later | Device table, flags, status protocol, command construction. Derived from ptouch-print. |
| `crates/ptouch-render/src/raster.rs` | GPL-3.0-or-later | Raster bit-packing. Derived from ptouch-print. |
| `crates/ptouch-render/` (other files) | MIT | Bitmap, text, image loading, composition. Original work. |
| `crates/ptouch-cli/` | MIT | Original work. |
| `crates/ptouch-gui/` | MIT | Original work. |

The MIT-licensed files are reusable on their own under the MIT license (see
[LICENSE-MIT](LICENSE-MIT)). Any program that links `ptouch-core`, including the
binaries in this repository, is covered by the GPLv3. See [NOTICE](NOTICE) for
attribution details.

### USBPRINT implementation and verification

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
