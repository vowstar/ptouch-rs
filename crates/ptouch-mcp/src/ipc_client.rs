// SPDX-License-Identifier: MIT

//! Unix-socket client for talking to a live `ptouch-gui` window.

#[cfg(unix)]
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use ptouch_render::studio_ipc::{IpcRequest, PreviewOptions};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum IpcResponse {
    Ok {
        message: String,
        #[serde(default)]
        data: Option<Value>,
    },
    Error {
        error: String,
    },
}

#[cfg(unix)]
pub fn send_request(req: &IpcRequest) -> Result<Option<IpcResponse>, String> {
    use std::os::unix::net::UnixStream;

    let path = ptouch_render::studio_ipc::socket_path().ok_or("No user runtime directory")?;
    let mut stream = match UnixStream::connect(&path) {
        Ok(stream) => stream,
        Err(e)
            if matches!(
                e.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
            ) =>
        {
            return Ok(None);
        }
        Err(e) => return Err(format!("Cannot connect to ptouch-gui: {e}")),
    };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

    let mut payload = serde_json::to_string(req).map_err(|e| e.to_string())?;
    payload.push('\n');
    stream
        .write_all(payload.as_bytes())
        .map_err(|e| format!("IPC write failed: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("IPC flush failed: {e}"))?;

    let mut line = String::new();
    let mut reader = BufReader::new(stream);
    reader
        .read_line(&mut line)
        .map_err(|e| format!("IPC read failed: {e}"))?;
    if line.trim().is_empty() {
        return Err("Empty response from ptouch-gui".into());
    }
    serde_json::from_str::<IpcResponse>(line.trim())
        .map(Some)
        .map_err(|e| format!("Invalid IPC response JSON: {e}"))
}

#[cfg(not(unix))]
pub fn send_request(_req: &IpcRequest) -> Result<Option<IpcResponse>, String> {
    Ok(None)
}

/// Support installed programs and release downloads without renaming them.
fn find_gui_binary() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?;
    let gui = format!("ptouch-gui{}", std::env::consts::EXE_SUFFIX);
    let mut candidates = vec![dir.join(&gui)];
    if let Some(name) = exe
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("ptouch-mcp-"))
    {
        candidates.push(dir.join(format!("ptouch-gui-{name}")));
    }
    #[cfg(target_os = "macos")]
    candidates.push(dir.join("ptouch-gui.app/Contents/MacOS/ptouch-gui"));
    #[cfg(target_os = "linux")]
    candidates.push(PathBuf::from("/usr/bin/ptouch-gui"));
    candidates.into_iter().find(|path| path.is_file())
}

/// Launch `ptouch-gui` detached with an optional `.ptl` file argument.
pub fn launch_gui(
    project_path: Option<&Path>,
    options: &PreviewOptions,
) -> Result<PathBuf, String> {
    let bin = find_gui_binary().ok_or_else(|| {
        "Cannot find sibling ptouch-gui binary next to ptouch-mcp; build ptouch-gui first"
            .to_string()
    })?;
    let mut cmd = std::process::Command::new(&bin);
    if let Some(path) = project_path {
        cmd.arg("--open").arg(path);
    }
    #[cfg(unix)]
    cmd.arg("--mcp");
    cmd.env(
        "PTOUCH_GUI_MCP_OPTIONS",
        serde_json::to_string(options).map_err(|e| e.to_string())?,
    );
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch {}: {e}", bin.display()))?;
    // Reap the child when it exits so long-lived MCP servers never accumulate zombies.
    let _ = std::thread::Builder::new()
        .name("ptouch-gui-reaper".into())
        .spawn(move || {
            let _ = child.wait();
        });
    Ok(bin)
}
