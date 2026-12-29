# MCP Server & Live GUI Bridge (`ptouch-mcp`)

`ptouch-mcp` is a stdio [Model Context Protocol (MCP)](https://modelcontextprotocol.io) server
that lets local or remote AI assistants design multi-label batches, generate industry templates,
render PNG proof sheets, and push labels directly into a running `ptouch-gui` window for
human review and printing.

## Safety model

- **No auto-print tool**: `ptouch-mcp` can compose `.ptl` projects, render PNG previews,
  update print preview settings (cut mode, margin preset, copies, 180×360 High-Res), and push
  labels into `ptouch-gui`, but a human always reviews the labels and clicks **Print**.
- **Undoable edits**: Every project pushed into `ptouch-gui` records an Undo snapshot first.
- **Local per-user IPC**: On Linux and macOS, `ptouch-gui` listens on a `0600`-permissioned
  Unix domain socket (`$XDG_RUNTIME_DIR/ptouch-gui.sock`, or `/tmp/ptouch-gui-$UID.sock`).
  On Windows (or when `ptouch-gui` is closed), `ptouch-mcp` saves `.ptl` files and can launch
  the sibling `ptouch-gui` executable directly.

## Building

```sh
cargo build --release -p ptouch-mcp -p ptouch-gui
```

The server binary is `target/release/ptouch-mcp` (or `ptouch-mcp.exe` on Windows).

## Client configuration

Register `ptouch-mcp` as a stdio MCP server in your AI client (Claude Desktop, Antigravity,
Cursor, Hermes, etc.):

```json
{
  "mcpServers": {
    "ptouch": {
      "command": "/path/to/ptouch-mcp",
      "args": []
    }
  }
}
```

## Available tools

| Tool | Purpose |
| --- | --- |
| `ptouch_get_status` | Query live `ptouch-gui` state (connected printer, loaded tape width, DPI, active cut/margin settings, current tracks, and `.ptl` TOML). |
| `ptouch_list_icons` | Search the built-in 77-icon monochrome SVG vector catalog (workshop/toolbox, electrical, ISO safety, prohibited, electronics/IT) and Unicode symbols. |
| `ptouch_list_fonts` | List installed system font families available to the renderer. |
| `ptouch_compose_labels` | Compose a multi-label batch with text, icons, barcodes/QR, frames, borders, margins, and 2× double-height spans; saves `.ptl`, renders a proof PNG, and optionally pushes directly into `ptouch-gui`. |
| `ptouch_generate_template` | Generate structured industry labels (Cable Flag, Wire Wrap, Patch Panel, Asset Tag, Breaker Panel, Chemical/GHS, Resistor/SMD Bin, QR/Wi-Fi). |
| `ptouch_render_project` | Render any `.ptl` project file to a stacked PNG proof sheet without needing a printer connected. |
| `ptouch_open_in_gui` | Push an existing `.ptl` file into a running `ptouch-gui` window (replace or append) or launch `ptouch-gui` with it, and optionally open Print Preview with chosen cut/margin/copy settings. |
