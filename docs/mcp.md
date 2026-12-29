# Design labels with an MCP client

[Project home](../README.md) · [Label editor](gui.md) · [Command line](cli.md)

`ptouch-mcp` is a local [Model Context Protocol](https://modelcontextprotocol.io) server that communicates over standard input and output. It can create editable projects and PNG proofs without a printer. You decide what to print in the editor.

## Set up the server

1. Download the **MCP server** for your computer from [the latest release](https://github.com/vowstar/ptouch-rs/releases/latest). Look under **Command-line downloads**. The server is a separate download. On Linux or macOS, mark it executable. If you build from source, run `cargo build --release --locked -p ptouch-mcp -p ptouch-gui`.
2. Add the server to your MCP client. Replace the example path with the absolute path to your server, including `.exe` on Windows. If your client has a command field, enter that path there.
3. Ask your client to list the tools. You should see seven names starting with `ptouch_`.

```json
{
  "mcpServers": {
    "ptouch": {
      "command": "/absolute/path/to/ptouch-mcp",
      "args": []
    }
  }
}
```

## Make a first label

Try this request in your client.

> Make two 12 mm labels, “Bench 01” and “Bench 02”, with a wrench icon on the right. Match their lengths and show me the preview. Save the project without opening the editor.

The corresponding `ptouch_compose_labels` arguments are

```json
{
  "tape_width_mm": 12,
  "uniform_width_mm": "auto_match",
  "labels": [
    { "text": "Bench 01", "icon_id": "tool_wrench" },
    { "text": "Bench 02", "icon_id": "tool_wrench" }
  ],
  "push_to_gui": false
}
```

Open the returned `project_path` in the editor to adjust the labels. Each batch gets a new file. If you specify `save_path`, choose an unused `.ptl` name. The PNG is a scaled proof. Check fine detail in **Print Preview** before printing.

## Connect an editor

**Linux and macOS** support a live connection. In the window you want to use, choose **File > Allow local MCP access**, or start `ptouch-gui --mcp`. The connection lasts until you clear the option or close the window. Only one window can accept local connections at a time. To work without polling a printer, use `ptouch-gui --offline --mcp`.

New labels append by default. **Generated labels** in Print Preview selects just the new batch. Use **File > Undo MCP import** before making another edit or saving to restore the previous workspace. To replace a project, save it first and set `append_to_gui` to `false` (`append` for `ptouch_open_in_gui`). The replacement opens as an untitled project.

**Windows** supports file-based editing and previews. To let the server launch the editor on any platform, keep the editor executable beside the server. Set `launch_gui_if_closed` to `true` when composing, or call `ptouch_open_in_gui` with the saved path. You can also open the file manually.

Use a trusted client. It can read files you select and request the connected project's contents. Check what your client sends to its model, especially when using Wi-Fi QR codes. A QR code can contain a password even when the printed text hides it.

## Tools

| Tool | Purpose |
| --- | --- |
| `ptouch_get_status` | Check the connection, tape, resolution, settings and label summaries. |
| `ptouch_list_icons` | Find built-in vector icons and optional Unicode symbols. |
| `ptouch_list_fonts` | Search installed fonts. |
| `ptouch_compose_labels` | Combine text, images, icons, frames and barcodes in one or more labels. |
| `ptouch_generate_template` | Generate Wi-Fi cards, asset tags, cable flags, cable wraps, port strips, safety tags, component bins or numbered batches. |
| `ptouch_render_project` | Preview a saved project or the connected editor's current layout. |
| `ptouch_open_in_gui` | Open a project or adjust preview settings. Omit the path to keep the connected layout. |

For example, use `{"template":"serialized_batch","prefix":"LAB-","count":3,"open_print_preview":true}` with `ptouch_generate_template`. Review the number of labels, copies and cut mode before selecting **Confirm & Print**.
