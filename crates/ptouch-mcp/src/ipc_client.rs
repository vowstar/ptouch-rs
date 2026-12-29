// SPDX-License-Identifier: MIT

//! Unix-socket client for talking to a live `ptouch-gui` window.

#[cfg(unix)]
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
#[cfg(unix)]
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetStatus,
    LoadProject {
        toml: String,
        #[serde(default)]
        append: bool,
        #[serde(default)]
        open_print_preview: bool,
    },
    SetPrintSettings {
        #[serde(default)]
        cut_mode: Option<String>,
        #[serde(default)]
        margin: Option<String>,
        #[serde(default)]
        copies: Option<u16>,
        #[serde(default)]
        high_res_180x360: Option<bool>,
    },
}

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

pub fn socket_path() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(dir).join("ptouch-gui.sock");
    }
    #[cfg(unix)]
    let uid = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata("/proc/self")
            .map(|m| m.uid())
            .unwrap_or(0)
    };
    #[cfg(not(unix))]
    let uid = 0u32;
    std::env::temp_dir().join(format!("ptouch-gui-{uid}.sock"))
}

#[cfg(unix)]
pub fn send_request(req: &IpcRequest) -> Result<IpcResponse, String> {
    use std::os::unix::net::UnixStream;

    let path = socket_path();
    let mut stream = UnixStream::connect(&path)
        .map_err(|e| format!("ptouch-gui is not listening on {} ({e})", path.display()))?;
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
        .map_err(|e| format!("Invalid IPC response JSON: {e}"))
}

#[cfg(not(unix))]
pub fn send_request(_req: &IpcRequest) -> Result<IpcResponse, String> {
    Err("Live Unix-socket IPC is only supported on Unix/Linux".into())
}

/// Find the sibling `ptouch-gui` executable next to `ptouch-mcp` (or on PATH).
pub fn find_gui_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        let sibling = dir.join(format!("ptouch-gui{}", std::env::consts::EXE_SUFFIX));
        if sibling.is_file() {
            return Some(sibling);
        }
    }
    None
}

/// Launch `ptouch-gui` detached with an optional `.ptl` file argument.
pub fn launch_gui(project_path: Option<&Path>, high_res_180x360: bool) -> Result<PathBuf, String> {
    let bin = find_gui_binary().ok_or_else(|| {
        "Cannot find sibling ptouch-gui binary next to ptouch-mcp; build ptouch-gui first"
            .to_string()
    })?;
    let mut cmd = std::process::Command::new(&bin);
    if let Some(path) = project_path {
        cmd.arg("--open").arg(path);
    }
    if high_res_180x360 {
        cmd.env("PTOUCH_GUI_HIGH_RES", "1");
    }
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
