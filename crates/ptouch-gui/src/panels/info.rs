// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Version and short, task-oriented help without touching the document.

const FULL_GUIDE_URL: &str = "https://github.com/vowstar/ptouch-rs#gui";

fn open_url_in_browser(url: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    let mut cmd = {
        let mut c = std::process::Command::new("xdg-open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "macos")]
    let mut cmd = {
        let mut c = std::process::Command::new("open");
        c.arg(url);
        c
    };
    #[cfg(target_os = "windows")]
    let mut cmd = {
        let mut c = std::process::Command::new("cmd");
        c.args(["/C", "start", "", url]);
        c
    };
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

pub fn show(ctx: &egui::Context, open: &mut bool) {
    let error_id = egui::Id::new("info_guide_open_error");
    egui::Window::new("Info & Quick Guide")
        .open(open)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .collapsible(false)
        .resizable(false)
        .default_width(470.0)
        .max_height((ctx.content_rect().height() - 48.0).max(100.0))
        .vscroll(true)
        .show(ctx, |ui| {
            ui.heading("P-Touch Label Printer Studio");
            ui.label(
                egui::RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION")))
                    .color(crate::theme::ACCENT_HOVER),
            );
            ui.separator();
            for (heading, detail) in [
                (
                    "Multi-Label Stack & Width",
                    "Click [+ Add Label] below any label to stack multiple labels. Drag the right-edge grab handle or click the ↔ mm measurement pill to set an exact manual width (right-click it to reset to Auto).",
                ),
                (
                    "Double-Height 2× Span",
                    "Click [⛓ Join 2×] on a label with another label below it to snap them into one tall double-height canvas. Print Preview automatically splits it into Top Half and Bottom Half strips ready to trim and align.",
                ),
                (
                    "Fonts, Favorites & Categories",
                    "Click the [Aa] tool button next to any font picker to browse fonts grouped by style. Pin favorites to the top of the dropdown, or right-click any font to pin/unpin or assign its category.",
                ),
                (
                    "Text Editing & Style",
                    "Use [Apply to All] (default) to style the entire text box at once without highlighting, or switch to [Selected Only] for mixed inline styles. Visual buttons let you pick alignment, text effects, and outline borders at a glance.",
                ),
                (
                    "Top Bar: Position, Snap & Custom Margins",
                    "Adjust exact X/Y mm coordinates, pick your grid snap increment, or toggle Custom margins (with Equal L/R) to drag left and right margin handles directly on the label.",
                ),
                (
                    "Symbols, Icons & Printing",
                    "Click Symbols & Icons… for electrical, safety, signage, arrows, math, Greek, and Unicode symbols. Click Print… (Ctrl+P) to preview all labels and choose copies, cut mode (full cut, half-cut, or not cut at all), and margins.",
                ),
                (
                    "Shortcuts",
                    "Ctrl+C / Ctrl+V copies and pastes elements at your mouse pointer (even across labels). Ctrl+D duplicates. Arrow keys nudge. Ctrl+Scroll zooms. Ctrl+Z / Ctrl+Shift+Z undoes and redoes.",
                ),
            ] {
                ui.label(egui::RichText::new(heading).strong());
                ui.label(
                    egui::RichText::new(detail)
                        .small()
                        .color(crate::theme::TEXT_SECONDARY),
                );
                ui.add_space(5.0);
            }
            ui.separator();
            ui.horizontal(|ui| {
                if ui
                    .button("Full guide ↗")
                    .on_hover_text(format!("Open documentation in your browser ({FULL_GUIDE_URL})"))
                    .clicked()
                {
                    match open_url_in_browser(FULL_GUIDE_URL) {
                        Ok(()) => {
                            ui.ctx().data_mut(|d| d.remove::<String>(error_id));
                        }
                        Err(err) => {
                            ui.ctx().data_mut(|d| d.insert_temp(error_id, err));
                        }
                    }
                }
                if ui
                    .small_button("Copy URL")
                    .on_hover_text(FULL_GUIDE_URL)
                    .clicked()
                {
                    ui.ctx().copy_text(FULL_GUIDE_URL.to_string());
                }
            });
            if let Some(err) = ui.ctx().data(|d| d.get_temp::<String>(error_id)) {
                ui.colored_label(
                    crate::theme::WARNING,
                    format!("Could not launch browser: {err} ({FULL_GUIDE_URL})"),
                );
            }
        });
}
