// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! GUI application for Brother P-Touch label printers.
//!
//! Provides a graphical interface for composing and printing labels
//! using egui/eframe.

// Use the GUI subsystem in both debug and release builds. Worker mode receives
// explicit stdin/stdout pipes from its parent and does not need a console.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use clap::Parser;

mod alignment;
mod app;
mod batch_edit;
mod calibration_dialog;
mod canvas_zoom;
mod document_session;
mod editor_navigation;
mod file_workflow;
mod font_preview;
mod graphics;
mod history;
mod ipc;
mod output_tools;
mod panels;
mod positioning;
#[cfg(test)]
mod positioning_tests;
mod print_preview;
mod printer_worker;
#[cfg(any(target_os = "linux", target_os = "macos", test))]
mod query_process;
mod recent_files;
mod repeat_edit;
mod rich_text_editor;
mod scene_edit;
mod selection;
mod selection_canvas;
#[cfg(test)]
mod selection_tests;
mod session_prefs;
mod startup;
mod state;
mod symbols;
mod templates_dialog;
mod theme;
mod tracks;
mod widgets;
mod window_state;

#[derive(Clone, Parser)]
#[command(
    name = "ptouch-gui",
    version,
    about = "Label editor for Brother P-Touch printers",
    after_help = "Use ptouch for command-line printer control and image export."
)]
struct LaunchArgs {
    /// Edit and export labels without connecting to a printer
    #[arg(long)]
    offline: bool,

    /// Check the Wi-Fi PT-P900W at this address on startup without printing
    #[arg(long, value_name = "IP", conflicts_with_all = ["offline", "smoke_test"])]
    network: Option<std::net::IpAddr>,

    /// Render three frames and exit without connecting to a printer (requires a display)
    #[arg(long)]
    smoke_test: bool,

    /// Allow local MCP clients to read and update this editor session
    #[cfg(unix)]
    #[arg(long, conflicts_with = "smoke_test")]
    mcp: bool,

    /// Open a layout (.ptl or .lbx) file on startup
    #[arg(long, value_name = "FILE")]
    open: Option<std::path::PathBuf>,
}

/// Decode the embedded application icon for the running window.
///
/// The PNG is generated from the shared SVG by `scripts/gen-icons.sh`. Returns
/// `None` if it somehow fails to decode, so the app still starts without an icon.
fn load_window_icon() -> Option<egui::IconData> {
    let image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .ok()?
        .into_rgba8();
    let (width, height) = image.dimensions();
    Some(egui::IconData {
        rgba: image.into_raw(),
        width,
        height,
    })
}

#[test]
fn launch_arguments_are_valid() {
    use clap::CommandFactory;
    LaunchArgs::command().debug_assert();
}

fn main() -> std::process::ExitCode {
    #[cfg(windows)]
    {
        if let Some(code) = ptouch_core::usbprint::run_worker_from_args() {
            std::process::exit(code);
        }
    }
    #[cfg(target_os = "macos")]
    if let Some(exit_code) = printer_worker::run_bluetooth_helper_from_args() {
        std::process::exit(exit_code);
    }
    // Help, version and usage errors must exit before diagnostics or graphics.
    let args = LaunchArgs::parse();
    let report = startup::StartupReport::new(!args.smoke_test);
    report.install_panic_hook();
    if let Err(error) = init_logging() {
        report.record(&format!("Logger setup: {error}"));
    }
    run_application(args, &report)
}

/// Persistent rolling print-session log path (`~/.local/share/io.github.vowstar.ptouch-gui/print_debug.log` on Linux).
fn print_debug_log_path() -> Option<std::path::PathBuf> {
    #[cfg(target_os = "linux")]
    {
        let base = std::env::var_os("XDG_DATA_HOME")
            .filter(|v| !v.is_empty())
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|h| std::path::PathBuf::from(h).join(".local").join("share"))
            })?;
        Some(
            base.join("io.github.vowstar.ptouch-gui")
                .join("print_debug.log"),
        )
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

struct PrintDebugTeeLogger {
    inner: env_logger::Logger,
    file: Option<std::sync::Mutex<std::path::PathBuf>>,
}

impl PrintDebugTeeLogger {
    fn wants_file(record: &log::Record<'_>) -> bool {
        if record.level() > log::Level::Info {
            return false;
        }
        let target = record.target();
        target.starts_with("ptouch_core::session")
            || target.starts_with("ptouch_core::bluetooth")
            || target.starts_with("ptouch_gui::printer_worker")
    }
}

impl log::Log for PrintDebugTeeLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        self.inner.enabled(metadata)
            || (self.file.is_some()
                && metadata.level() <= log::Level::Info
                && (metadata.target().starts_with("ptouch_core::session")
                    || metadata.target().starts_with("ptouch_core::bluetooth")
                    || metadata.target().starts_with("ptouch_gui::printer_worker")))
    }

    fn log(&self, record: &log::Record<'_>) {
        if self.inner.matches(record) {
            self.inner.log(record);
        }
        if let Some(path_lock) = &self.file
            && Self::wants_file(record)
            && let Ok(path) = path_lock.lock()
        {
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            // Keep the rolling diagnostic log bounded at ~256 KiB.
            if let Ok(meta) = std::fs::metadata(&*path)
                && meta.len() > 256 * 1024
                && let Ok(existing) = std::fs::read(&*path)
            {
                let keep_from = existing.len().saturating_sub(128 * 1024);
                let _ = std::fs::write(&*path, &existing[keep_from..]);
            }
            if let Ok(mut f) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&*path)
            {
                let secs = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs_f64())
                    .unwrap_or(0.0);
                use std::io::Write as _;
                let _ = writeln!(
                    f,
                    "[{secs:.3}] {:<5} [{}] {}",
                    record.level(),
                    record.target(),
                    record.args()
                );
            }
        }
    }

    fn flush(&self) {
        self.inner.flush();
    }
}

fn init_logging() -> Result<(), log::SetLoggerError> {
    let inner = env_logger::Builder::from_default_env().build();
    let max_level = inner.filter().max(log::LevelFilter::Info);
    let file = print_debug_log_path().map(std::sync::Mutex::new);
    log::set_boxed_logger(Box::new(PrintDebugTeeLogger { inner, file }))?;
    log::set_max_level(max_level);
    Ok(())
}

// Keep GUI setup and its stack frames out of the diagnostic entry point.
#[inline(never)]
fn run_application(args: LaunchArgs, report: &startup::StartupReport) -> std::process::ExitCode {
    #[cfg(windows)]
    {
        if let Err(error) = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|path| {
                ptouch_core::usbprint::configure_worker(path).map_err(|e| e.to_string())
            })
        {
            report.error(&format!("Cannot configure USBPRINT: {error}"));
            return std::process::ExitCode::FAILURE;
        }
    }
    #[cfg(windows)]
    let result = report.run_with_renderer_fallback(
        |software| run_gui(args.clone(), report, software),
        |error| matches!(error, eframe::Error::Wgpu(_)),
    );
    #[cfg(not(windows))]
    let result = run_gui(args, report, false);
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            report.error(&error.to_string());
            std::process::ExitCode::FAILURE
        }
    }
}

#[inline(never)]
fn run_gui(
    args: LaunchArgs,
    report: &startup::StartupReport,
    software: bool,
) -> eframe::Result<()> {
    let LaunchArgs {
        offline,
        network,
        smoke_test,
        open,
        #[cfg(unix)]
        mcp,
    } = args;
    #[cfg(not(unix))]
    let mcp = false;

    // `with_app_id` sets the Wayland app_id / X11 WM_CLASS so the desktop entry
    // (StartupWMClass) associates its icon with the window.
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id("io.github.vowstar.ptouch-gui")
        .with_inner_size([1200.0, 700.0])
        .with_min_inner_size([800.0, 500.0]);
    #[cfg(windows)]
    {
        viewport = viewport.with_visible(false);
    }
    if let Some(icon) = load_window_icon() {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }

    let options = graphics::native_options(viewport, software);
    report.record("Creating renderer and window");
    let report = report.clone();
    eframe::run_native(
        "P-Touch Label Printer",
        options,
        Box::new(move |cc| {
            #[cfg(windows)]
            if let Some(state) = &cc.wgpu_render_state {
                let adapter = state.adapter.get_info();
                report.record(&format!(
                    "Renderer: {:?}\nAdapter: {}\nAdapter type: {:?}",
                    adapter.backend, adapter.name, adapter.device_type
                ));
            }
            report.record("Initializing editor");
            let app = app::PtouchApp::new(cc, smoke_test, offline, network, open, mcp);
            report.editor_ready();
            #[cfg(windows)]
            {
                cc.egui_ctx
                    .send_viewport_cmd(egui::ViewportCommand::Visible(true));
                cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            Ok(Box::new(app))
        }),
    )
}

#[test]
fn network_startup_requires_an_address_and_an_online_editor() {
    let args = LaunchArgs::try_parse_from(["ptouch-gui", "--network", "192.0.2.10"]).unwrap();
    assert_eq!(args.network.unwrap().to_string(), "192.0.2.10");
    for flag in ["--offline", "--smoke-test"] {
        assert!(
            LaunchArgs::try_parse_from(["ptouch-gui", flag, "--network", "192.0.2.10"]).is_err()
        );
    }
    assert!(LaunchArgs::try_parse_from(["ptouch-gui", "--network", "printer:9100"]).is_err());
}
