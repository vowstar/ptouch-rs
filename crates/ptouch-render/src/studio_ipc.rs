// SPDX-License-Identifier: MIT

//! Shared local editor protocol. There is deliberately no print command.

use serde::{Deserialize, Serialize};

#[derive(Default, Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewOptions {
    pub open_print_preview: bool,
    pub cut_mode: Option<String>,
    pub margin: Option<String>,
    pub copies: Option<u16>,
    pub high_res_180x360: Option<bool>,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcRequest {
    GetStatus,
    Update {
        toml: Option<String>,
        append: bool,
        options: PreviewOptions,
    },
}

#[cfg(unix)]
pub fn socket_path() -> Option<std::path::PathBuf> {
    use std::path::PathBuf;
    let dir = |var| {
        std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
    };
    let base = dir("XDG_RUNTIME_DIR").or_else(|| dir("HOME").map(|p| p.join(".ptouch-rs")))?;
    Some(base.join("ptouch-gui.sock"))
}
