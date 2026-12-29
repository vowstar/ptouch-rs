// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Application state for the P-Touch GUI.

use std::sync::mpsc;

use ptouch_core::protocol::PrintQuality;
use ptouch_render::bitmap::LabelBitmap;
use ptouch_render::document::{
    ContentBox, ContentGeometry, DEFAULT_DOCUMENT_VERSION, ElementBounds, LabelDocument,
    LabelObject, ObjectContent, PositionMode, TextBox,
};
use ptouch_render::text::{TextAlign, TextRenderer};

pub use ptouch_render::document::LabelElement;

/// Operation on the selected object. Layout is entered explicitly in properties.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CanvasEditTarget {
    #[default]
    Content,
    Slot,
}

/// A specific object or template slot addressed by the canvas and element list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasTarget {
    pub element: usize,
    pub edit: CanvasEditTarget,
}

/// Printer connection selected in the GUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrinterTarget {
    /// Only an explicitly saved, checked address persists between sessions.
    Network(String),
    Usb,
    UsbAt(ptouch_core::transport::UsbLocation),
    #[cfg(windows)]
    UsbPrint {
        instance_id: String,
        model: &'static str,
        verified: bool,
    },
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    Bluetooth {
        name: String,
        address: String,
    },
}

impl PrinterTarget {
    pub fn label(&self) -> String {
        match self {
            Self::Network(_) => "Wi-Fi (PT-P900W)".into(),
            Self::Usb => "USB (automatic)".to_string(),
            Self::UsbAt(location) => format!("USB {location}"),
            #[cfg(windows)]
            Self::UsbPrint {
                instance_id,
                model,
                verified,
            } => {
                let backend = if *verified {
                    "USBPRINT"
                } else {
                    "USBPRINT, experimental"
                };
                format!("{model} ({backend}) {instance_id}")
            }
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            Self::Bluetooth { name, address } => format!("{name} ({address})"),
        }
    }

    pub fn usb_location(&self) -> Option<ptouch_core::transport::UsbLocation> {
        match self {
            Self::UsbAt(location) => Some(*location),
            _ => None,
        }
    }

    pub fn is_network(&self) -> bool {
        matches!(self, Self::Network(_))
    }

    pub fn is_usb(&self) -> bool {
        !self.is_network() && !self.is_bluetooth()
    }

    pub fn is_bluetooth(&self) -> bool {
        match self {
            Self::Network(_) | Self::Usb | Self::UsbAt(_) => false,
            #[cfg(windows)]
            Self::UsbPrint { .. } => false,
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            Self::Bluetooth { .. } => true,
        }
    }
}

/// Copies share the packed preview. Expand one page at a time on the worker.
#[derive(Clone)]
pub struct PrintPage {
    pub bitmap: std::sync::Arc<ptouch_render::bitmap::LabelBitmap>,
    pub max_px: u16,
}
impl PrintPage {
    pub fn lines(&self) -> Vec<Vec<u8>> {
        ptouch_render::raster::bitmap_to_raster_lines(&self.bitmap, self.max_px)
    }
}

/// Commands sent from the UI thread to the printer worker.
pub enum PrinterCommand {
    /// Stop background USB polling while the network address is edited.
    PausePolling,
    #[cfg(target_os = "linux")]
    DiscoverNetwork,
    /// Find paired Bluetooth printers supported by this application.
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    DiscoverBluetooth,
    /// Poll for a connected printer (query status only, no init).
    Poll(PrinterTarget),
    /// Print raster data.
    Print {
        raster_lines: Vec<Vec<u8>>,
        options: ptouch_core::protocol::JobOptions,
        network_job: ptouch_core::network::NetworkJob,
        preview_status: Option<ptouch_core::PrinterStatus>,
        target: PrinterTarget,
        cancellation: ptouch_core::CancellationToken,
    },
    /// Print multiple labels as one multi-page job over a single connection
    /// (chained according to `options.cut_mode`).
    PrintBatch {
        raster_rows: Vec<PrintPage>,
        options: ptouch_core::protocol::JobOptions,
        preview_status: Option<ptouch_core::PrinterStatus>,
        target: PrinterTarget,
        cancellation: ptouch_core::CancellationToken,
    },
    /// Feed tape forward and cut.
    FeedAndCut {
        media_width: u8,
        target: PrinterTarget,
        cancellation: ptouch_core::CancellationToken,
    },
}

/// A worker response and the printer it belongs to. Discovery is global.
pub struct PrinterEvent {
    pub target: Option<PrinterTarget>,
    pub response: PrinterResponse,
}

/// Responses sent from the printer worker back to the UI thread.
pub enum PrinterResponse {
    #[cfg(target_os = "linux")]
    NetworkDevices(Result<Vec<std::net::Ipv4Addr>, String>),
    /// Supported printers paired with this computer.
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    BluetoothDevices(Vec<PrinterTarget>),
    /// Bluetooth discovery failed, without changing the USB connection.
    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    BluetoothDiscoveryError(String),
    /// Detected USB locations for explicit selection.
    UsbDevices(Vec<PrinterTarget>),
    /// USB is open, with optional media information for PT-E550W.
    UsbConnected {
        info: ptouch_core::DeviceInfo,
        status: Option<ptouch_core::PrinterStatus>,
        error: Option<String>,
    },
    /// A printer was found and its status queried.
    Connected {
        model_name: String,
        media_width: u8,
        media_type: String,
        max_px: u16,
        dpi: u16,
        quality_modes: bool,
        tape_width_px: u16,
        preview_status: Option<ptouch_core::PrinterStatus>,
    },
    /// Tape cartridge changed before printing; already refreshed to the new media.
    #[cfg(target_os = "linux")]
    TapeChanged {
        model_name: String,
        media_width: u8,
        media_type: String,
        max_px: u16,
        dpi: u16,
        quality_modes: bool,
        tape_width_px: u16,
        preview_status: Option<ptouch_core::PrinterStatus>,
    },
    /// No printer found or previously connected printer lost.
    ConnectionError(String),
    /// Print job completed successfully.
    PrintDone,
    /// Feed and cut completed successfully.
    FeedAndCutDone,
    /// Sending finished, but no completion notification arrived.
    SubmissionUnconfirmed,
    /// A transfer may have started before it failed or was cancelled.
    PrintNeedsCheck(String),
    /// An operation failed.
    Error(String),
}

pub use crate::scene_edit::LayerMove;

/// Central application state shared across all panels.
pub struct AppState {
    pub document_session: crate::document_session::DocumentSession,
    pub pending_file_action: Option<crate::file_workflow::FileAction>,
    pub recent_files: crate::recent_files::RecentFiles,
    pub file_open_error: Option<(std::path::PathBuf, String)>,
    pub lbx_import_warnings: Option<(String, Vec<String>)>,
    pub file_baseline_pending: bool,
    /// New/Open reset view positions, while Save and Undo keep them.
    pub file_view_generation: u64,
    pub close_approved: bool,
    pub status_tooltip: Option<(String, String)>,
    /// UI-only help state, excluded from document history and serialization.
    pub info_open: bool,
    pub positions_open: bool,
    /// Front-facing Position Calibration dialog visibility.
    pub calibration_open: bool,
    /// Searchable Symbol, Signage & Vector Icon picker state.
    pub symbol_picker: crate::symbols::SymbolPickerState,
    pub templates_dialog: crate::templates_dialog::TemplatesDialogState,
    /// Expand full printer connection picker in sidebar even while connected.
    pub connection_drawer_open: bool,
    /// The current output interval is excluded from layouts and undo history.
    pub output_range: crate::output_tools::OutputSelection,
    /// Layers changes overlap; layout order retains sequence placement.
    pub layers_view: bool,
    pub history: crate::history::DocumentHistory,
    /// Reuse font shaping caches while validating content-sized scene edits.
    pub(crate) scene_measurement_renderer: Option<TextRenderer>,
    pub edit_revision: u64,
    /// Preserve an opened legacy format until the user explicitly converts it.
    pub document_version: u32,
    /// List of label elements in composition order.
    pub elements: Vec<LabelElement>,
    /// Index of the currently selected element, if any.
    pub selected_element: Option<usize>,
    pub selection: crate::selection::Selection,
    /// Isolate unfinished widget drafts across selections and structural edits.
    pub selection_revision: u64,
    /// Invalidate per-index rich editor histories on structural changes.
    pub editor_generation: u64,
    /// Current tape width in millimeters.
    pub tape_width_mm: u8,
    /// Current tape width in pixels (derived from tape_width_mm).
    pub tape_width_px: u32,
    /// Saved design resolution, used when working offline.
    pub design_dpi: u16,
    /// Keep the last printer geometry through a transient disconnect.
    pub preview_uses_printer: bool,
    /// Font name used for text rendering.
    pub font_name: String,
    /// Font top/bottom margin in pixels.
    pub font_margin: u32,
    /// Mirror the whole composed label left-right (horizontal).
    pub overall_flip_h: bool,
    /// Mirror the whole composed label top-bottom (vertical).
    pub overall_flip_v: bool,
    /// Cached list of available system font family names.
    pub available_fonts: Vec<String>,
    /// Persistent font favorites, custom categories, and Font Manager state.
    pub font_library: crate::font_preview::FontLibraryState,
    /// When true, text formatting buttons/font/size apply to the entire text
    /// element instead of requiring manual text highlighting first.
    pub format_apply_all: bool,
    /// The rendered preview bitmap (1-bit).
    pub preview_bitmap: Option<LabelBitmap>,
    /// The preview texture uploaded to the GPU.
    pub preview_texture: Option<egui::TextureHandle>,
    /// Bounds in original print pixels, independent of preview downsampling.
    pub preview_bounds: Vec<ElementBounds>,
    /// Oriented object geometry in original print pixels, after all mirrors.
    pub preview_content_bounds: Vec<ContentGeometry>,
    pub canvas_edit_target: CanvasEditTarget,
    pub canvas_hover_target: Option<CanvasTarget>,
    pub canvas_drag_target: Option<CanvasTarget>,
    pub preview_diagnostics: Vec<String>,
    /// Flag indicating the preview needs to be re-rendered.
    pub needs_rerender: bool,
    /// Current zoom level (1.0 = 100%).
    pub zoom: f32,
    /// Whether zoom should auto-fit to the canvas.
    pub zoom_fit: bool,
    /// Printer connection status message.
    pub printer_status: Option<String>,
    /// Detected printer model name.
    pub printer_model: Option<String>,
    /// Status bar message for transient feedback.
    pub status_message: String,
    /// Dismissible notice shown when the inserted tape cartridge changes.
    pub tape_change_notice: Option<String>,
    /// Buffer for manual rotation angle input in properties panel.
    pub rotation_input: String,
    /// Buffer for font search/filter in properties panel.
    pub font_search: String,
    /// Selected `(row, col)` cell when editing a native table object.
    pub selected_table_cell: (usize, usize),
    /// Calibration is opt-in for each session and never part of a layout.
    pub calibration_enabled: bool,
    pub calibration: ptouch_render::calibration::PrintCalibration,
    pub calibration_profiles:
        std::collections::BTreeMap<String, ptouch_render::calibration::PrintCalibration>,
    /// Auto-cut after printing. When false, chain print mode (no cut).
    pub auto_cut: bool,
    /// Whether a printer is currently connected (detected by background poll).
    pub printer_connected: bool,
    pub printer_device: Option<ptouch_core::DeviceInfo>,
    pub printer_manual_tape: bool,
    pub printer_media_error: Option<String>,
    pub printer_needs_check: bool,
    /// Target selected for polling and printing.
    pub printer_target: PrinterTarget,
    /// Last successfully connected (or explicitly selected) printer target for auto-reconnect.
    pub last_connected_target: Option<PrinterTarget>,
    pub saved_ip: Option<std::net::IpAddr>,
    pub network_dialog: Option<crate::panels::toolbar::NetworkForm>,
    pub last_network_job: ptouch_core::network::NetworkJob,
    #[cfg(target_os = "linux")]
    pub network_discovering: bool,
    #[cfg(target_os = "linux")]
    pub network_choices: Vec<std::net::Ipv4Addr>,
    /// The network or Linux Bluetooth reply used to size the current preview.
    pub preview_status: Option<ptouch_core::PrinterStatus>,
    pub bluetooth_targets: Vec<PrinterTarget>,
    pub bluetooth_discovering: bool,
    pub bluetooth_discovery_error: Option<String>,
    /// Whether a printer operation (print, feed & cut) is in progress.
    pub operation_in_progress: bool,
    pub cancellation: Option<ptouch_core::CancellationToken>,
    pub usb_targets: Vec<PrinterTarget>,
    /// Whether the selected printer's status is being requested.
    pub connecting: bool,
    /// Raster transfer width in dots, including padding outside the printable area.
    pub printer_max_px: u16,
    /// Print resolution of the last connected printer (180 initially).
    /// Kept across disconnects so the canvas does not resize on a
    /// transient USB glitch.
    pub printer_dpi: u16,
    /// Whether the last connected printer supports print quality modes.
    pub printer_quality_modes: bool,
    /// Selected print quality for the next print job.
    pub print_quality: PrintQuality,
    /// Unified Print Preview & Cut/Copies confirmation dialog state.
    pub print_preview: crate::print_preview::PrintPreviewState,
    /// Stacked multi-label tracks (Audacity-style vertical label stack).
    pub tracks: Vec<crate::tracks::LabelTrack>,
    pub saved_tracks: Vec<crate::tracks::LoadedTrack>,
    pub removed_track: Option<(usize, Vec<crate::tracks::LabelTrack>, Option<u64>)>,
    /// Index of the currently active label track (always `< tracks.len()`).
    pub active_track: usize,
    /// Monotonic counter for assigning stable track IDs.
    pub next_track_id: u64,
    /// Manual label width override (mm) for the active label (`None` = Auto-width).
    pub manual_width_mm: Option<f64>,
    /// Custom left/right margins toggle for the active label.
    pub custom_margins: bool,
    /// Keep left and right margins equal on the active label.
    pub equal_margins: bool,
    /// Custom left margin (mm) for the active label.
    pub margin_left_mm: f64,
    /// Custom right margin (mm) for the active label.
    pub margin_right_mm: f64,
    /// Copied element clipboard for Ctrl+C / Ctrl+V at mouse pointer.
    pub clipboard_elements: Vec<LabelElement>,
    /// Last hovered canvas track + `(x_mm, y_mm)` pointer position for paste-at-cursor.
    pub last_canvas_pointer_mm: Option<(usize, f64, f64)>,
    /// Track index awaiting delete confirmation modal.
    pub pending_delete_track: Option<usize>,
    /// Whether pointer dragging snaps to `snap_increment_mm`.
    pub snap_enabled: bool,
    /// Grid snap increment in millimeters (default 0.1 mm).
    pub snap_increment_mm: f64,
    /// One-shot flag requesting keyboard focus in the active text editor
    /// (e.g. immediately after clicking `+ Text` or double-clicking text on canvas).
    pub focus_text_editor: bool,
    /// Active text caret/selection `(element_index, start_char, end_char)` synced
    /// from the text editor so the label canvas can paint a live cursor.
    pub active_text_cursor: Option<(usize, usize, usize)>,
    /// Per-printer saved display/print preferences keyed by printer target ID.
    pub saved_printer_profiles:
        std::collections::BTreeMap<String, crate::session_prefs::PrinterProfilePrefs>,
    /// Channel sender for commands to the printer worker thread.
    pub printer_cmd_tx: Option<mpsc::Sender<PrinterCommand>>,
}

impl Default for AppState {
    fn default() -> Self {
        let default_font = ptouch_render::font::default_latin_family();
        let initial = LabelDocument {
            version: DEFAULT_DOCUMENT_VERSION,
            tape_width_mm: 12,
            dpi: 180,
            font_name: default_font.clone(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: Vec::new(),
        };
        Self {
            document_session: crate::document_session::DocumentSession::new(&initial),
            pending_file_action: None,
            recent_files: Default::default(),
            file_open_error: None,
            lbx_import_warnings: None,
            file_baseline_pending: false,
            file_view_generation: 0,
            close_approved: false,
            status_tooltip: None,
            info_open: false,
            positions_open: false,
            calibration_open: false,
            symbol_picker: Default::default(),
            templates_dialog: Default::default(),
            connection_drawer_open: false,
            output_range: Default::default(),
            layers_view: false,
            history: Default::default(),
            scene_measurement_renderer: None,
            edit_revision: 0,
            document_version: DEFAULT_DOCUMENT_VERSION,
            elements: Vec::new(),
            selected_element: None,
            selection: Default::default(),
            selection_revision: 0,
            editor_generation: 0,
            tape_width_mm: 12,
            tape_width_px: 76,
            design_dpi: 180,
            preview_uses_printer: false,
            font_name: default_font,
            font_margin: 0,
            overall_flip_h: false,
            overall_flip_v: false,
            available_fonts: Vec::new(),
            font_library: Default::default(),
            format_apply_all: true,
            preview_bitmap: None,
            preview_texture: None,
            preview_bounds: Vec::new(),
            preview_content_bounds: Vec::new(),
            canvas_edit_target: CanvasEditTarget::default(),
            canvas_hover_target: None,
            canvas_drag_target: None,
            preview_diagnostics: Vec::new(),
            needs_rerender: true,
            zoom: 1.0,
            zoom_fit: true,
            printer_status: None,
            printer_model: None,
            status_message: "Ready".to_string(),
            tape_change_notice: None,
            rotation_input: String::new(),
            font_search: String::new(),
            selected_table_cell: (0, 0),
            calibration_enabled: false,
            calibration: ptouch_render::calibration::PrintCalibration {
                name: "Custom printer".into(),
                offset_mm: 0.0,
            },
            calibration_profiles: Default::default(),
            auto_cut: true,
            printer_connected: false,
            printer_device: None,
            printer_manual_tape: false,
            printer_media_error: None,
            printer_needs_check: false,
            printer_target: PrinterTarget::Usb,
            last_connected_target: None,
            saved_ip: None,
            network_dialog: None,
            last_network_job: Default::default(),
            #[cfg(target_os = "linux")]
            network_discovering: false,
            #[cfg(target_os = "linux")]
            network_choices: vec![],
            preview_status: None,
            bluetooth_targets: Vec::new(),
            bluetooth_discovering: false,
            bluetooth_discovery_error: None,
            operation_in_progress: false,
            cancellation: None,
            usb_targets: Vec::new(),
            connecting: false,
            printer_max_px: 0,
            printer_dpi: 180,
            printer_quality_modes: false,
            print_quality: PrintQuality::Standard,
            print_preview: Default::default(),
            saved_tracks: vec![],
            removed_track: None,
            tracks: vec![crate::tracks::LabelTrack::new(1, "Label 1")],
            active_track: 0,
            next_track_id: 2,
            manual_width_mm: None,
            custom_margins: false,
            equal_margins: true,
            margin_left_mm: 2.0,
            margin_right_mm: 2.0,
            clipboard_elements: Vec::new(),
            last_canvas_pointer_mm: None,
            pending_delete_track: None,
            snap_enabled: true,
            snap_increment_mm: 0.1,
            focus_text_editor: false,
            active_text_cursor: None,
            saved_printer_profiles: std::collections::BTreeMap::new(),
            printer_cmd_tx: None,
        }
    }
}

impl AppState {
    pub fn uses_scene(&self) -> bool {
        self.elements
            .iter()
            .filter_map(LabelElement::as_object)
            .any(|object| {
                object.scene.is_some()
                    || matches!(
                        object.content,
                        ObjectContent::Shape { .. }
                            | ObjectContent::Frame { .. }
                            | ObjectContent::Table { .. }
                            | ObjectContent::Barcode { .. }
                            | ObjectContent::Text {
                                effect: ptouch_render::text::TextEffect::Invert,
                                ..
                            }
                            | ObjectContent::Image {
                                preserve_alpha: true,
                                ..
                            }
                    )
            })
    }

    pub fn use_flow_allocation(object: &mut LabelObject, height: f64) {
        use ptouch_render::object_layout::{Placement, WidthSizing};
        if object
            .layout
            .as_ref()
            .is_none_or(|p| p.placement != Placement::Free)
        {
            return;
        }
        if let Some(content) = &mut object.content_box {
            let sign = if object.flip_v { -1.0 } else { 1.0 };
            let center =
                object.frame.y_mm + object.frame.height_mm / 2.0 + content.offset_y_mm * sign;
            object.frame.y_mm = 0.0;
            object.frame.height_mm = height;
            content.offset_y_mm = (center - height / 2.0) * sign;
        }
        let policy = object.layout.as_mut().unwrap();
        policy.placement = Placement::Flow;
        policy.width = WidthSizing::Fixed;
    }
    /// Sequence members may be separated by independent list rows.
    pub fn flow_chain(&self, index: usize) -> Option<Vec<usize>> {
        ptouch_render::sequence::members(&self.elements, index)
    }

    /// Attachments do not occupy space in the physical layout sequence.
    pub fn previous_layout_index(&self, index: usize) -> Option<usize> {
        (0..index).rev().find(|i| {
            !self.elements[*i]
                .as_object()
                .is_some_and(|o| o.scene.as_ref().is_some_and(|s| s.anchor.is_some()))
        })
    }

    /// Commit positioning changes together with any affected sequence links.
    pub fn apply_object_edit(&mut self, index: usize, object: LabelObject) -> Result<(), String> {
        let scene_candidate = object.scene.is_some()
            || matches!(
                object.content,
                ObjectContent::Shape { .. }
                    | ObjectContent::Frame { .. }
                    | ObjectContent::Table { .. }
                    | ObjectContent::Barcode { .. }
                    | ObjectContent::Text {
                        effect: ptouch_render::text::TextEffect::Invert,
                        ..
                    }
                    | ObjectContent::Image {
                        preserve_alpha: true,
                        ..
                    }
            );
        if self.uses_scene() || scene_candidate {
            self.apply_scene_object_edit(index, object)
        } else {
            self.apply_object_edit_base(index, object)
        }
    }

    pub(crate) fn apply_object_edit_base(
        &mut self,
        index: usize,
        mut object: LabelObject,
    ) -> Result<(), String> {
        use ptouch_render::{object_layout::Placement, sequence};
        let before = self
            .elements
            .get(index)
            .and_then(LabelElement::as_object)
            .ok_or("Select an object")?;
        let placement = |o: &LabelObject| o.layout.as_ref().map(|p| p.placement);
        let became_free = placement(&object) == Some(Placement::Free)
            && (placement(before) != Some(Placement::Free) || self.flow_chain(index).is_some());
        let became_flow = placement(&object) == Some(Placement::Flow)
            && placement(before) != Some(Placement::Flow)
            && before.sequence.is_none();
        let changes_anchor =
            before.sequence.is_some() && before.frame.position != object.frame.position;
        if !became_free && !became_flow && !changes_anchor {
            if object.sequence != before.sequence {
                return Err("Use sequence reordering to change membership".into());
            }
            // Ordinary pointer frames must not clone every embedded image.
            self.elements[index] = LabelElement::Object(object);
            self.mark_dirty();
            return Ok(());
        }
        let mut elements = self.elements.clone();
        if became_free {
            sequence::detach(&mut elements, index).map_err(|e| e.to_string())?;
            object.sequence = None;
            object.frame.position = PositionMode::Absolute;
        } else if became_flow {
            sequence::materialize(&mut elements).map_err(|e| e.to_string())?;
            let previous = self.previous_layout_index(index);
            let target = previous
                .and_then(|i| elements[i].as_object()?.sequence)
                .or_else(|| {
                    if previous.is_none() {
                        elements[index].as_object()?.sequence
                    } else {
                        None
                    }
                });
            let id = match target {
                Some(id) => id,
                None => elements
                    .iter()
                    .filter_map(|e| e.as_object()?.sequence)
                    .max()
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or("Sequence identifier limit reached")?,
            };
            if elements[index]
                .as_object()
                .unwrap()
                .sequence
                .is_some_and(|old| old != id)
            {
                sequence::detach(&mut elements, index).map_err(|e| e.to_string())?;
            }
            object.sequence = Some(id);
            if let Some(previous) = previous {
                let previous = elements[previous]
                    .as_object_mut()
                    .ok_or("Convert legacy elements before joining a sequence")?;
                if self.document_version >= 13 && previous.sequence.is_none() {
                    previous.frame.gap_mm = object.frame.gap_mm;
                }
                Self::use_flow_allocation(previous, self.printable_height_mm());
                previous.sequence = Some(id);
                object.frame.position = PositionMode::Relative;
                object.frame.x_mm = 0.0;
            } else {
                object.frame.position = PositionMode::Absolute;
                if self.document_version >= 13
                    && elements[index].as_object().unwrap().sequence.is_none()
                {
                    object.frame.gap_mm = 3.0;
                }
                object.frame.x_mm = elements[index].as_object().unwrap().frame.x_mm;
            }
        }
        if !became_free
            && !became_flow
            && before.sequence.is_some()
            && before.frame.position != object.frame.position
        {
            let chain = sequence::members(&elements, index).unwrap();
            if object.frame.position == PositionMode::Absolute {
                let id = elements
                    .iter()
                    .filter_map(|e| e.as_object()?.sequence)
                    .max()
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or("Sequence identifier limit reached")?;
                for i in chain.into_iter().filter(|i| *i >= index) {
                    elements[i].as_object_mut().unwrap().sequence = Some(id);
                }
                object.sequence = Some(id);
            } else {
                let previous = self
                    .previous_layout_index(index)
                    .ok_or("The first sequence member needs an absolute origin")?;
                let id = match elements[previous].as_object().and_then(|o| o.sequence) {
                    Some(id) => id,
                    None => elements
                        .iter()
                        .filter_map(|e| e.as_object()?.sequence)
                        .max()
                        .unwrap_or(0)
                        .checked_add(1)
                        .ok_or("Sequence identifier limit reached")?,
                };
                let previous = elements[previous]
                    .as_object_mut()
                    .ok_or("Convert legacy elements before joining a sequence")?;
                Self::use_flow_allocation(previous, self.printable_height_mm());
                if self.document_version >= 13 && previous.sequence.is_none() {
                    previous.frame.gap_mm = object.frame.gap_mm;
                }
                previous.sequence = Some(id);
                for i in chain {
                    elements[i].as_object_mut().unwrap().sequence = Some(id);
                }
                object.sequence = Some(id);
            }
        }
        elements[index] = LabelElement::Object(object);
        sequence::validate(
            &elements,
            elements
                .iter()
                .fold(self.document_version, |v, e| v.max(e.minimum_version())),
        )
        .map_err(|e| e.to_string())?;
        self.elements = elements;
        self.mark_dirty();
        Ok(())
    }

    pub fn can_swap_positions(&self, a: usize, b: usize) -> bool {
        if a == b || a >= self.elements.len() || b >= self.elements.len() {
            return false;
        }
        let free = |i| {
            self.flow_chain(i).is_none()
                && self.elements[i].as_object().is_some_and(|o| {
                    o.frame.position == PositionMode::Absolute
                        && !o.scene.as_ref().is_some_and(|scene| scene.anchor.is_some())
                        && o.layout.as_ref().is_none_or(|p| {
                            p.placement == ptouch_render::object_layout::Placement::Free
                        })
                })
        };
        free(a) && free(b)
    }

    /// Scene swaps commit only after all affected hosts and children fit. No
    /// revision/selection state is changed before this transactional check.
    fn validate_scene_swap(&mut self, before: Option<Vec<LabelElement>>) -> bool {
        let Some(before) = before else { return true };
        let result = ptouch_render::scene::enable(&mut self.elements)
            .map_err(|error| error.to_string())
            .and_then(|_| self.validate_scene_geometry());
        if let Err(error) = result {
            self.elements = before;
            self.status_message = error;
            return false;
        }
        self.document_version = self.document_version.max(12);
        true
    }

    pub fn swap_positions(&mut self, a: usize, b: usize) -> bool {
        if !self.can_swap_positions(a, b) {
            self.status_message = "Use sequence reordering for these objects".into();
            return false;
        }
        let first = self.elements[a].as_object().unwrap().frame.clone();
        let second = self.elements[b].as_object().unwrap().frame.clone();
        if first.y_mm + second.height_mm > self.printable_height_mm()
            || second.y_mm + first.height_mm > self.printable_height_mm()
        {
            self.status_message = "Swapped positions would exceed the printable height".into();
            return false;
        }
        let before = self.uses_scene().then(|| self.elements.clone());
        for (index, x, y) in [(a, second.x_mm, second.y_mm), (b, first.x_mm, first.y_mm)] {
            let frame = &mut self.elements[index].as_object_mut().unwrap().frame;
            frame.x_mm = x;
            frame.y_mm = y;
        }
        if !self.validate_scene_swap(before) {
            return false;
        }
        self.validate_selection();
        self.mark_dirty();
        true
    }

    pub fn can_swap_content(&self, a: usize, b: usize) -> bool {
        a != b
            && [a, b].into_iter().all(|i| {
                self.elements
                    .get(i)
                    .and_then(|e| e.as_object())
                    .is_some_and(|o| {
                        o.layout.as_ref().is_none_or(|p| {
                            p.placement == ptouch_render::object_layout::Placement::Flow
                                && p.width == ptouch_render::object_layout::WidthSizing::Fixed
                        })
                    })
            })
    }

    pub fn swap_content(&mut self, a: usize, b: usize) -> bool {
        if !self.can_swap_content(a, b) {
            self.status_message = "Use fixed allocations before swapping template content".into();
            return false;
        }
        if a == b {
            return false;
        }
        let (Some(mut first), Some(mut second)) = (
            self.elements.get(a).and_then(|e| e.as_object()).cloned(),
            self.elements.get(b).and_then(|e| e.as_object()).cloned(),
        ) else {
            return false;
        };
        let before_a = first.clone();
        let before_b = second.clone();
        std::mem::swap(&mut first.content, &mut second.content);
        std::mem::swap(&mut first.content_box, &mut second.content_box);
        std::mem::swap(&mut first.rotation, &mut second.rotation);
        std::mem::swap(&mut first.flip_h, &mut second.flip_h);
        std::mem::swap(&mut first.flip_v, &mut second.flip_v);
        std::mem::swap(&mut first.border, &mut second.border);
        if let Err(message) = self
            .constrain_transform(a, &before_a, &mut first)
            .and_then(|_| self.constrain_transform(b, &before_b, &mut second))
        {
            self.status_message = message.into();
            return false;
        }
        let before = self.uses_scene().then(|| self.elements.clone());
        self.elements[a] = LabelElement::Object(first);
        self.elements[b] = LabelElement::Object(second);
        if !self.validate_scene_swap(before) {
            return false;
        }
        self.validate_selection();
        self.mark_dirty();
        true
    }

    /// Keep the chain anchor at its physical position while content order changes.
    /// Free objects retain coordinates; sequence moves can adopt a destination chain.
    pub fn reorder_object(&mut self, from: usize, to: usize) -> bool {
        if self.uses_scene() {
            self.reorder_scene_element(from, to)
        } else {
            self.reorder_object_base(from, to)
        }
    }

    pub(crate) fn reorder_object_base(&mut self, from: usize, to: usize) -> bool {
        if from == to || from >= self.elements.len() || to >= self.elements.len() {
            return false;
        }
        let source_chain = self.flow_chain(from);
        let target_chain = self.flow_chain(to);
        if self.is_free_layout() {
            if let Err(error) = ptouch_render::sequence::reorder(
                &mut self.elements,
                from,
                to,
                self.document_version,
            ) {
                self.status_message = error.to_string();
                return false;
            }
        } else {
            if self
                .elements
                .iter()
                .any(|e| e.as_object().is_some_and(|o| o.sequence.is_some()))
            {
                self.status_message =
                    "Convert legacy elements before editing sequence membership".into();
                return false;
            }
            let item = self.elements.remove(from);
            self.elements.insert(to, item);
        }
        if self
            .elements
            .iter()
            .any(|e| e.as_object().is_some_and(|o| o.sequence.is_some()))
        {
            self.document_version = self.document_version.max(13);
        }
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.select_canvas_target(Some(CanvasTarget {
            element: to,
            edit: self.canvas_edit_target,
        }));
        self.canvas_hover_target = None;
        self.canvas_drag_target = None;
        self.status_message = match (source_chain, target_chain) {
            (Some(from), Some(to)) if from != to => "Moved into sequence; both origins preserved",
            (Some(_), _) => "Sequence reordered",
            _ => "List order changed; object positions preserved",
        }
        .into();
        self.mark_dirty();
        true
    }

    /// Normalize free content into its own bounding frame, or clamp offsets
    /// inside a declared allocation. Rotation/size that cannot fit is rejected.
    pub fn constrain_transform(
        &self,
        index: usize,
        before: &LabelObject,
        candidate: &mut LabelObject,
    ) -> Result<bool, &'static str> {
        use ptouch_render::object_layout::{Placement, WidthSizing, content_extent};
        if let (Some(border), Some(old), Some(new)) = (
            &candidate.border,
            &before.content_box,
            &candidate.content_box,
        ) && (old.width_mm != new.width_mm || old.height_mm != new.height_mm)
        {
            let inset = border
                .inset_mm(self.target_dpi())
                .map_err(|_| "Invalid border dimensions")?;
            if new.width_mm <= 2.0 * inset || new.height_mm <= 2.0 * inset {
                return Err(
                    "Border leaves no room for content — enlarge the object or reduce border spacing",
                );
            }
        }
        let Some(policy) = candidate.layout.clone() else {
            return Ok(false);
        };
        if policy.placement == Placement::Flow
            && policy.width == WidthSizing::Content
            && let Some(c) = candidate.content_box.as_mut()
        {
            let width = c.width_mm + 2.0 * policy.padding_mm;
            c.offset_x_mm +=
                (before.frame.width_mm - width) / 2.0 * if candidate.flip_h { -1.0 } else { 1.0 };
            candidate.frame.width_mm = width;
        }
        let Some((dx, dy, w, h)) = content_extent(candidate) else {
            return Ok(false);
        };
        let pad = policy.padding_mm;
        let tape_h = self.printable_height_mm();
        let (x, _, _, _) = self
            .element_rect_mm(index)
            .ok_or("Object geometry is unavailable")?;
        let y = candidate.frame.y_mm;
        let fh = candidate.frame.height_mm;
        let fw = candidate.frame.width_mm;
        if policy.placement == Placement::Free {
            let c = candidate.content_box.as_ref().unwrap();
            let cx = before.frame.x_mm
                + before.frame.width_mm / 2.0
                + c.offset_x_mm * if candidate.flip_h { -1.0 } else { 1.0 };
            let cy = before.frame.y_mm
                + before.frame.height_mm / 2.0
                + c.offset_y_mm * if candidate.flip_v { -1.0 } else { 1.0 };
            let new_w = w + pad * 2.0;
            let new_h = h + pad * 2.0;
            if new_h > tape_h + 1e-7 {
                return Err("Content exceeds printable height — shrink it or use Fit inside");
            }
            candidate.frame.width_mm = new_w;
            candidate.frame.height_mm = new_h;
            let requested_x = cx - new_w / 2.0;
            let requested_y = cy - new_h / 2.0;
            candidate.frame.x_mm = requested_x.max(0.0);
            candidate.frame.y_mm = (cy - new_h / 2.0).clamp(0.0, (tape_h - new_h).max(0.0));
            let c = candidate.content_box.as_mut().unwrap();
            c.offset_x_mm = 0.0;
            c.offset_y_mm = 0.0;
            return Ok((candidate.frame.x_mm - requested_x).abs() > 1e-9
                || (candidate.frame.y_mm - requested_y).abs() > 1e-9);
        }
        if !policy.constrain {
            return Ok(false);
        }
        let fw = if policy.width == WidthSizing::Content {
            candidate.content_box.as_ref().unwrap().width_mm + pad * 2.0
        } else {
            fw
        };
        if w + pad * 2.0 > fw + 1e-7 || h + pad * 2.0 > fh + 1e-7 {
            return Err(
                "Content exceeds its allocation — shrink it, enlarge the allocation or allow overflow",
            );
        }
        let left = (-fw / 2.0 + pad).max(-x - fw / 2.0);
        let top = (-fh / 2.0 + pad).max(-y - fh / 2.0);
        let bottom = (fh / 2.0 - pad).min(tape_h - y - fh / 2.0);
        let c = candidate.content_box.as_mut().unwrap();
        let right = fw / 2.0 - pad - w;
        if right < left - 1e-7 {
            return Err("Content exceeds the printable allocation — move or enlarge it");
        }
        let adjusted_x = dx.clamp(left, right.max(left)) - dx;
        if bottom - h < top - 1e-7 {
            return Err("Content exceeds the printable allocation — move or enlarge it");
        }
        let adjusted_y = dy.clamp(top, (bottom - h).max(top)) - dy;
        c.offset_x_mm += adjusted_x * if candidate.flip_h { -1.0 } else { 1.0 };
        c.offset_y_mm += adjusted_y * if candidate.flip_v { -1.0 } else { 1.0 };
        Ok(adjusted_x.abs() > 1e-9 || adjusted_y.abs() > 1e-9)
    }

    pub fn selected_canvas_target(&self) -> Option<CanvasTarget> {
        self.selected_element
            .filter(|index| *index < self.elements.len())
            .map(|element| CanvasTarget {
                element,
                edit: self.canvas_edit_target,
            })
    }

    pub fn transform_feedback(&mut self, clamped: bool, free: bool) {
        if clamped {
            self.status_message = if free {
                "At printable edge"
            } else {
                "At allocation edge"
            }
            .into();
        } else if self.status_message.starts_with("At printable edge")
            || self.status_message.starts_with("At allocation edge")
            || self.status_message.starts_with("Content exceeds")
        {
            self.status_message = "Ready".into();
        }
    }

    /// Selecting a target is UI state only: never detach auto-fit content,
    /// upgrade the file format, or request a different rendered bitmap.
    pub fn select_canvas_target(&mut self, target: Option<CanvasTarget>) {
        let target = target
            .filter(|target| target.element < self.elements.len())
            .map(|mut target| {
                if self.elements[target.element]
                    .as_object()
                    .is_some_and(|o| o.scene.as_ref().is_some_and(|s| s.anchor.is_some()))
                {
                    target.edit = CanvasEditTarget::Content;
                }
                target
            });
        if self.selected_canvas_target() != target {
            self.selection_revision = self.selection_revision.wrapping_add(1);
            self.selection.clear();
        } else if target.is_none() {
            self.selection.clear();
        }
        self.selected_element = target.map(|target| target.element);
        if let Some(target) = target {
            self.canvas_edit_target = target.edit;
        }
    }

    /// Explicit followers skip independent rows. Legacy links remain adjacent
    /// and end at an absolute slot, an explicit sequence or an unboxed element.
    pub fn slot_followers(&self, index: usize) -> Vec<usize> {
        if index >= self.elements.len() {
            return Vec::new();
        }
        if self.elements[index]
            .as_object()
            .is_some_and(|o| o.sequence.is_some())
        {
            return self
                .flow_chain(index)
                .unwrap_or_default()
                .into_iter()
                .filter(|i| *i > index)
                .collect();
        }
        self.elements
            .iter()
            .enumerate()
            .skip(index + 1)
            .take_while(|(_, element)| {
                slot_frame(element).is_some_and(|frame| frame.position == PositionMode::Relative)
                    && element.as_object().is_none_or(|o| o.sequence.is_none())
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// Show the direct predecessor of a relative slot and its dependent chain,
    /// excluding the target itself. Absolute predecessors remain anchors.
    pub fn slot_related(&self, index: usize) -> Vec<usize> {
        let Some(element) = self.elements.get(index) else {
            return Vec::new();
        };
        let mut related = Vec::new();
        if slot_frame(element).is_some_and(|frame| frame.position == PositionMode::Relative) {
            if let Some(chain) = self
                .flow_chain(index)
                .filter(|_| element.as_object().is_some_and(|o| o.sequence.is_some()))
            {
                if let Some(previous) = chain.into_iter().take_while(|i| *i < index).last() {
                    related.push(previous);
                }
            } else if index > 0 {
                related.push(index - 1);
            }
        }
        related.extend(self.slot_followers(index));
        related
    }

    /// An interaction hint independent of save/error/printer status messages.
    pub fn canvas_hint(&self) -> Option<String> {
        let selected = self.selected_indices();
        if selected.len() > 1 {
            return Some(if self.overall_flip_h {"Clear Flip horizontal to move selected objects."}
                else if self.can_translate_selection(){"Drag to move selected objects together. Select one object to resize or rotate it."}
                else {"Use Arrange selected to set sequence positions and gaps. Select one object to resize or rotate it."}.into());
        }
        let valid = |target: &CanvasTarget| target.element < self.elements.len();
        let (phase, target) = if let Some(target) = self.canvas_drag_target.filter(valid) {
            ("Dragging", target)
        } else if let Some(target) = self.canvas_hover_target.filter(valid) {
            ("Candidate", target)
        } else {
            ("Selected", self.selected_canvas_target()?)
        };
        let name = match target.edit {
            CanvasEditTarget::Content => "Content",
            CanvasEditTarget::Slot => "Layout",
        };
        let free = self.elements[target.element].as_object().is_some_and(|o| {
            o.layout
                .as_ref()
                .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free)
        });
        let consequence = match target.edit {
            CanvasEditTarget::Content if free => "Move, resize or rotate this object.".into(),
            CanvasEditTarget::Content => "Move, resize or rotate content.".to_string(),
            CanvasEditTarget::Slot if free => {
                "Free positioning; use the blue object handles.".into()
            }
            CanvasEditTarget::Slot => {
                let count = self.slot_followers(target.element).len();
                format!(
                    "Horizontal move affects {count} following {}.",
                    if count == 1 { "object" } else { "objects" }
                )
            }
        };
        let action = if !self.is_free_layout() {
            " Legacy layout: convert to free layout before dragging."
        } else if self.overall_flip_h {
            " Turn off label horizontal mirroring to drag."
        } else if phase == "Candidate" {
            " Click to select."
        } else if phase == "Selected" && target.edit == CanvasEditTarget::Slot && !free {
            " Drag to reorder; use handles for size and gap."
        } else {
            ""
        };
        Some(format!(
            "{phase} object {} · {name}: {consequence}{action}",
            target.element + 1
        ))
    }

    pub fn target_dpi(&self) -> u16 {
        if self.printer_connected || self.preview_uses_printer {
            self.printer_dpi
        } else {
            self.design_dpi
        }
    }

    /// Keep the visual on-screen physical scale stable when preview DPI changes
    /// (e.g. toggling 180↔360 DPI or 180×360 High-Res mode while `zoom_fit` is off).
    pub fn rescale_zoom_for_dpi(&mut self, old_dpi: u16, new_dpi: u16) {
        if !self.zoom_fit && old_dpi > 0 && new_dpi > 0 && old_dpi != new_dpi {
            let factor = f32::from(old_dpi) / f32::from(new_dpi);
            self.zoom = (self.zoom * factor).clamp(0.001, 20.0);
        }
    }

    pub fn set_design_dpi(&mut self, dpi: u16) {
        if self.design_dpi == dpi {
            return;
        }
        let old_preview_dpi = self.preview_render_dpi();
        let old_h_mm = self.printable_height_mm();
        self.design_dpi = dpi;
        if !self.printer_connected {
            self.preview_uses_printer = false;
            self.update_tape_pixels();
            let new_h_mm = self.printable_height_mm();
            if (old_h_mm - new_h_mm).abs() > 1e-4 {
                self.recenter_all_tracks_for_printable_height(old_h_mm, new_h_mm);
            }
        }
        let new_preview_dpi = self.preview_render_dpi();
        self.rescale_zoom_for_dpi(old_preview_dpi, new_preview_dpi);
        self.mark_dirty();
        self.mark_all_tracks_dirty();
        self.print_preview.needs_refresh = true;
    }

    /// Keep existing tracks vertically centered when printable height shifts
    /// due to toggling offline Design DPI (`180` ↔ `360`), without altering
    /// manual label widths or horizontal layout.
    fn recenter_all_tracks_for_printable_height(&mut self, old_h_mm: f64, new_h_mm: f64) {
        if old_h_mm <= 0.0 || new_h_mm <= 0.0 {
            return;
        }
        self.sync_active_track_out();
        let shift_elements = |elements: &mut [LabelElement], track_old_h: f64, track_new_h: f64| {
            let delta_y = (track_new_h - track_old_h) * 0.5;
            for elem in elements.iter_mut() {
                if let LabelElement::Object(obj) = elem {
                    if obj.frame.height_mm > track_new_h {
                        let scale = (track_new_h / obj.frame.height_mm).clamp(0.1, 1.0);
                        obj.frame.height_mm *= scale;
                        if let Some(cb) = &mut obj.content_box {
                            cb.height_mm *= scale;
                        }
                    }
                    let max_y = (track_new_h - obj.frame.height_mm).max(0.0);
                    obj.frame.y_mm = (obj.frame.y_mm + delta_y).clamp(0.0, max_y);
                }
            }
        };
        let count = self.tracks.len();
        for (idx, track) in self.tracks.iter_mut().enumerate() {
            let mult = if track.joined_with_next && idx + 1 < count {
                2.0
            } else {
                1.0
            };
            shift_elements(&mut track.elements, old_h_mm * mult, new_h_mm * mult);
        }
        self.sync_active_track_in();
    }

    pub fn document(&self) -> LabelDocument {
        // A canvas edit can introduce new fields before the stored version is
        // updated. Render and save must both see the minimum required version.
        let version = self
            .elements
            .iter()
            .fold(self.document_version, |version, element| {
                version.max(element.minimum_version())
            });
        LabelDocument {
            version,
            tape_width_mm: self.tape_width_mm,
            dpi: self.design_dpi,
            font_name: self.font_name.clone(),
            font_margin: self.font_margin,
            flip_h: self.overall_flip_h,
            flip_v: self.overall_flip_v,
            elements: self.elements.clone(),
        }
    }

    pub fn is_free_layout(&self) -> bool {
        self.document_version >= 3
            && self
                .elements
                .iter()
                .all(|element| element.as_object().is_some())
    }

    /// Resolve the unrotated physical object box without changing old files.
    /// Auto-fit objects use the renderer's current geometry on their first edit.
    pub fn resolved_content_box(&self, index: usize) -> Option<ContentBox> {
        let object = self.elements.get(index)?.as_object()?;
        object
            .content_box
            .clone()
            .or_else(|| {
                self.preview_content_bounds
                    .iter()
                    .find(|geometry| geometry.element_index == index)
                    .map(|geometry| geometry.edit_box.clone())
            })
            .or_else(|| Some(content_box_for_frame(&object.frame)))
    }

    /// Explicitly detach object sizing from its slot on the first transform.
    /// Opening, viewing, and converting a legacy file never call this method.
    pub fn pin_content_box(&mut self, index: usize) -> Option<ContentBox> {
        let resolved = self.resolved_content_box(index)?;
        let object = self.elements.get_mut(index)?.as_object_mut()?;
        let changed = object.content_box.is_none();
        object.content_box = Some(resolved.clone());
        self.document_version = self.document_version.max(4);
        if changed {
            self.mark_dirty();
        }
        Some(resolved)
    }

    /// Resolve a model rectangle before whole-label mirroring. Millimeter
    /// frames do not depend on the previous preview or raster rounding.
    pub fn element_rect_mm(&self, index: usize) -> Option<(f64, f64, f64, f64)> {
        if self.uses_scene() {
            let frames = ptouch_render::scene::world_frames(&self.elements).ok()?;
            let frame = frames.get(index)?;
            return Some((frame.x_mm, frame.y_mm, frame.width_mm, frame.height_mm));
        }
        let mut cursor = 0.0;
        let mut sequence_cursor = ptouch_render::sequence::LayoutCursor::default();
        for (i, element) in self.elements.iter().enumerate().take(index + 1) {
            let frame = slot_frame(element);
            let rect = if let Some(frame) = frame {
                sequence_cursor.right_mm = cursor;
                let x = sequence_cursor
                    .place(frame, element.as_object().and_then(|o| o.sequence))
                    .ok()?;
                Some((x, frame.y_mm, frame.width_mm, frame.height_mm))
            } else {
                self.preview_bounds
                    .iter()
                    .find(|bound| bound.element_index == i)
                    .map(|bound| {
                        let x = if self.overall_flip_h {
                            self.preview_bitmap.as_ref().map_or(bound.x, |bitmap| {
                                bitmap.width().saturating_sub(bound.x + bound.width)
                            })
                        } else {
                            bound.x
                        };
                        let y = if self.overall_flip_v {
                            self.tape_width_px.saturating_sub(bound.y + bound.height)
                        } else {
                            bound.y
                        };
                        let mm = 25.4 / f64::from(self.target_dpi());
                        (
                            f64::from(x) * mm,
                            f64::from(y) * mm,
                            f64::from(bound.width) * mm,
                            f64::from(bound.height) * mm,
                        )
                    })
            };
            if let Some((x, _, width, _)) = rect {
                cursor = x + width;
            }
            if i == index {
                return rect;
            }
        }
        None
    }

    pub fn printable_height_mm(&self) -> f64 {
        f64::from(self.active_tape_width_px()) * 25.4 / f64::from(self.target_dpi())
    }

    pub fn single_strip_printable_height_mm(&self) -> f64 {
        f64::from(self.tape_width_px) * 25.4 / f64::from(self.target_dpi())
    }

    /// New objects are independent absolute frames, placed after the furthest
    /// existing right edge with a 3 mm gap. This also works before a rerender.
    pub fn default_object_frame(&self, width_mm: f64, height_mm: f64) -> TextBox {
        let right = (0..self.elements.len())
            .filter_map(|index| self.element_rect_mm(index))
            .map(|(x, _, width, _)| x + width)
            .reduce(f64::max);
        TextBox {
            width_mm,
            height_mm: height_mm.min(self.printable_height_mm()),
            x_mm: right.map_or(0.0, |right| right + 3.0),
            ..TextBox::default()
        }
    }

    fn add_element(&mut self, mut element: LabelElement) {
        use ptouch_render::object_layout::{Placement, WidthSizing};
        let insertion = self.selected_element.filter(|i| {
            self.elements
                .get(*i)
                .and_then(|e| e.as_object())
                .is_some_and(|o| {
                    o.frame.position == PositionMode::Relative
                        || o.layout
                            .as_ref()
                            .is_some_and(|p| p.placement == Placement::Flow)
                })
                || !self.slot_followers(*i).is_empty()
        });
        if let Some(source) = insertion.and_then(|i| self.elements[i].as_object())
            && let Some(new) = element.as_object_mut()
        {
            new.sequence = source.sequence;
            new.frame.position = PositionMode::Relative;
            new.frame.gap_mm =
                if source.frame.position == PositionMode::Relative || self.document_version >= 13 {
                    source.frame.gap_mm
                } else {
                    insertion
                        .and_then(|i| self.slot_followers(i).first().copied())
                        .and_then(|i| self.elements.get(i))
                        .and_then(|e| e.as_object())
                        .filter(|o| o.frame.position == PositionMode::Relative)
                        .map_or(3.0, |o| o.frame.gap_mm)
                };
            new.frame.height_mm = source.frame.height_mm;
            new.frame.y_mm = source.frame.y_mm;
            if let Some(policy) = &mut new.layout {
                policy.placement = Placement::Flow;
                policy.width = source
                    .layout
                    .as_ref()
                    .map_or(WidthSizing::Fixed, |p| p.width);
                policy.padding_mm = source.layout.as_ref().map_or(0.0, |p| p.padding_mm);
            }
            if new
                .layout
                .as_ref()
                .is_some_and(|p| p.width == WidthSizing::Fixed)
            {
                new.frame.width_mm = source.frame.width_mm;
                let pad = new.layout.as_ref().map_or(0.0, |p| p.padding_mm) * 2.0;
                if let Some(c) = &mut new.content_box {
                    let scale = ((new.frame.width_mm - pad) / c.width_mm)
                        .min((new.frame.height_mm - pad) / c.height_mm)
                        .clamp(0.01, 1.0);
                    c.width_mm *= scale;
                    c.height_mm *= scale;
                }
            }
        }
        if let Some(object) = element.as_object_mut() {
            ptouch_render::object_layout::update_allocation(object);
        }
        let minimum_version = element.minimum_version();
        let index = insertion.map_or(self.elements.len(), |i| i + 1);
        self.elements.insert(index, element);
        if self.uses_scene()
            && let Err(error) = ptouch_render::scene::enable(&mut self.elements)
        {
            self.elements.remove(index);
            self.status_message = error.to_string();
            return;
        }
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.document_version = self.document_version.max(minimum_version);
        self.select_canvas_target(Some(CanvasTarget {
            element: index,
            edit: CanvasEditTarget::Content,
        }));
        self.mark_dirty();
    }

    /// Insert sequence copies after the source, reusing their gap. Free copies
    /// append after the furthest right edge and at the end of the element list,
    /// preserving existing coordinates and implicit relative bindings.
    pub fn duplicate_element(&mut self, index: usize) -> bool {
        if self.uses_scene() {
            self.duplicate_scene_element(index)
        } else {
            self.duplicate_element_base(index)
        }
    }

    pub(crate) fn duplicate_element_base(&mut self, index: usize) -> bool {
        if self.elements.get(index).is_none() {
            return false;
        }
        if self.flow_chain(index).is_some()
            && let Err(error) = self.prepare_sequence_spacing()
        {
            self.status_message = error;
            return false;
        }
        let sequence = !self.slot_followers(index).is_empty()
            || self.flow_chain(index).is_some()
            || self
                .elements
                .get(index)
                .and_then(|e| e.as_object())
                .and_then(|o| o.layout.as_ref())
                .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Flow);
        let Some(mut copy) = self.elements.get(index).cloned() else {
            return false;
        };
        let mut insertion = index + 1;
        let mut free_copy = false;
        let frame = match &mut copy {
            LabelElement::Object(object) => Some(&mut object.frame),
            LabelElement::Text { text_box, .. } => text_box.as_mut(),
            _ => None,
        };
        if let Some(frame) = frame
            && frame.position == PositionMode::Absolute
        {
            if sequence {
                frame.position = PositionMode::Relative;
                if self.document_version < 13 {
                    frame.gap_mm = self
                        .elements
                        .get(
                            self.slot_followers(index)
                                .first()
                                .copied()
                                .unwrap_or(self.elements.len()),
                        )
                        .and_then(slot_frame)
                        .filter(|f| f.position == PositionMode::Relative)
                        .map_or(3.0, |f| f.gap_mm);
                }
            } else {
                frame.x_mm = self
                    .default_object_frame(frame.width_mm, frame.height_mm)
                    .x_mm;
                insertion = self.elements.len();
                free_copy = true;
            }
        }
        if sequence
            && let Some(object) = copy.as_object_mut()
            && let Some(policy) = &mut object.layout
            && policy.placement == ptouch_render::object_layout::Placement::Free
        {
            policy.placement = ptouch_render::object_layout::Placement::Flow;
            policy.width = ptouch_render::object_layout::WidthSizing::Fixed;
        }
        let edit = if self.selected_element == Some(index) {
            self.canvas_edit_target
        } else {
            CanvasEditTarget::Content
        };
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.elements.insert(insertion, copy);
        self.select_canvas_target(Some(CanvasTarget {
            element: insertion,
            edit,
        }));
        self.canvas_hover_target = None;
        self.canvas_drag_target = None;
        self.status_message = if free_copy {
            "Duplicated at end of label"
        } else {
            "Duplicated after source"
        }
        .into();
        self.mark_dirty();
        true
    }

    pub fn duplicate_selected(&mut self) -> bool {
        self.copy_selection()
    }

    /// Removing a sequence's first object transfers its anchor to the next
    /// object, rather than binding that object to a preceding independent row.
    pub fn delete_element(&mut self, index: usize) -> bool {
        if self.uses_scene() {
            self.delete_scene_element(index)
        } else {
            self.delete_element_base(index)
        }
    }

    pub(crate) fn delete_element_base(&mut self, index: usize) -> bool {
        if self.elements.get(index).is_none() {
            return false;
        }
        if self.flow_chain(index).is_some()
            && let Err(error) = self.prepare_sequence_spacing()
        {
            self.status_message = error;
            return false;
        }
        let Some(element) = self.elements.get(index) else {
            return false;
        };
        let explicit_successor = element.as_object().and_then(|o| o.sequence).and_then(|_| {
            let chain = self.flow_chain(index)?;
            (chain.first() == Some(&index))
                .then(|| chain.get(1).copied())
                .flatten()
        });
        let anchor = slot_frame(element)
            .filter(|_| {
                explicit_successor.is_some()
                    || self
                        .elements
                        .get(index + 1)
                        .and_then(LabelElement::as_object)
                        .is_none_or(|o| o.sequence.is_none())
            })
            .filter(|_| {
                element.as_object().is_none_or(|o| o.sequence.is_none())
                    || explicit_successor.is_some()
            })
            .filter(|frame| {
                frame.position == PositionMode::Absolute
                    || index == 0
                    || slot_frame(&self.elements[index - 1]).is_none()
            })
            .cloned();
        self.elements.remove(index);
        if let Some(anchor) = anchor
            && let Some(next) = self
                .elements
                .get_mut(explicit_successor.map_or(index, |i| i - 1))
                .and_then(slot_frame_mut)
            && next.position == PositionMode::Relative
        {
            next.position = anchor.position;
            next.x_mm = anchor.x_mm;
            if self.document_version < 13 {
                next.gap_mm = anchor.gap_mm;
            }
        }
        if let Some(selected) = &mut self.selected_element
            && *selected > index
        {
            *selected -= 1;
        }
        self.canvas_hover_target = None;
        self.canvas_drag_target = None;
        self.validate_selection();
        self.status_message = "Deleted object".into();
        self.mark_dirty();
        true
    }

    fn prepare_sequence_spacing(&mut self) -> Result<(), String> {
        // Pre-v11 adjacent-relative layouts retain their existing edit semantics
        // until an explicit modern sequence edit. A mixed v11+ document must
        // prepare implicit groups too before its global v13 marker is written.
        let modern =
            self.document_version >= 11 || self.elements.iter().any(|e| e.minimum_version() >= 11);
        if modern && self.document_version < 13 && self.is_free_layout() {
            let mut elements = self.elements.clone();
            ptouch_render::sequence::materialize(&mut elements).map_err(|e| e.to_string())?;
            if elements
                .iter()
                .any(|e| e.as_object().is_some_and(|o| o.sequence.is_some()))
            {
                ptouch_render::sequence::prepare_spacing(&mut elements, self.document_version);
                ptouch_render::sequence::validate(&elements, 13).map_err(|e| e.to_string())?;
                self.elements = elements;
                self.document_version = 13;
            }
        }
        Ok(())
    }

    #[allow(dead_code)]
    pub fn add_text(&mut self) {
        self.add_text_with_content("Label", false);
    }

    /// Interactive `+ Text` button: inserts an empty text box ready for typing,
    /// focuses the text editor immediately, and places the caret at index 0.
    pub fn add_blank_text(&mut self) {
        self.add_text_with_content("", true);
    }

    fn add_text_with_content(&mut self, initial: &str, focus_editor: bool) {
        self.ensure_tracks_nonempty();
        let element = if self.is_free_layout() {
            let mut object = LabelObject::text(
                initial.to_string(),
                self.default_object_frame(10.0, self.printable_height_mm()),
            );
            object.content_box = Some(content_box_for_frame(&object.frame));
            object.content_box.as_mut().unwrap().height_mm *= 0.8;
            object.layout = Some(Default::default());
            object.frame.y_mm = (self.printable_height_mm()
                - object.content_box.as_ref().unwrap().height_mm
                - object.layout.as_ref().unwrap().padding_mm * 2.0)
                .max(0.0)
                / 2.0;
            LabelElement::Object(object)
        } else {
            LabelElement::Text {
                content: initial.to_string(),
                font_size: None,
                align: TextAlign::Left,
                rotation: 0.0,
                flip_h: false,
                flip_v: false,
                text_box: None,
            }
        };
        self.add_element(element);
        if focus_editor {
            self.focus_text_editor = true;
            if let Some(idx) = self.selected_element {
                self.active_text_cursor = Some((idx, 0, 0));
            }
        }
    }

    /// Update the remembered default font family (persisted across launches)
    /// whenever the user selects a font for any text element.
    pub fn remember_last_used_font(&mut self, font: &str) {
        let resolved =
            ptouch_render::font::resolve_installed_family(font).unwrap_or_else(|| font.to_string());
        if !resolved.is_empty() {
            self.font_name = resolved;
        }
    }

    /// Return a short, single-line sample from the currently selected text box
    /// (or the first non-empty text element on the active label) so font pickers
    /// preview the user's real characters instead of generic `"AaBb 123"`.
    pub fn active_preview_sample_text(&self) -> Option<String> {
        fn extract(el: &LabelElement) -> Option<&str> {
            match el {
                LabelElement::Text { content, .. } => Some(content.as_str()),
                LabelElement::Object(LabelObject {
                    content: ObjectContent::Text { content, .. },
                    ..
                }) => Some(content.as_str()),
                _ => None,
            }
        }
        let raw = self
            .selected_element
            .and_then(|idx| self.elements.get(idx))
            .and_then(extract)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                self.elements
                    .iter()
                    .filter_map(extract)
                    .find(|s| !s.trim().is_empty())
            })?;
        let first_line = raw.lines().map(str::trim).find(|line| !line.is_empty())?;
        let compact: String = first_line.chars().take(18).collect();
        (!compact.is_empty()).then_some(compact)
    }

    /// Stable profile key for remembering per-printer display and print
    /// preferences (360 DPI, cut mode, margins, zoom, calibration).
    pub fn current_printer_profile_key(&self) -> Option<String> {
        match &self.printer_target {
            #[cfg(any(target_os = "linux", target_os = "macos", test))]
            PrinterTarget::Bluetooth { address, .. } if !address.trim().is_empty() => {
                Some(format!("bt:{}", address.trim().to_ascii_uppercase()))
            }
            PrinterTarget::Network(ip) if !ip.trim().is_empty() => {
                Some(format!("net:{}", ip.trim()))
            }
            _ => self.printer_model.as_deref().map(|m| {
                let name = m.split(':').next().unwrap_or(m).trim();
                format!("usb:{name}")
            }),
        }
    }

    /// Snapshot current printer-scoped preferences into `saved_printer_profiles`.
    pub fn remember_current_printer_profile(&mut self) {
        if let Some(key) = self.current_printer_profile_key() {
            let prefs = crate::session_prefs::PrinterProfilePrefs::from_state(self);
            self.saved_printer_profiles.insert(key, prefs);
        }
    }

    /// Restore remembered preferences for the currently connected printer, if
    /// saved in a previous session or before disconnecting.
    pub fn restore_printer_profile(&mut self, quality_modes: bool) {
        let Some(key) = self.current_printer_profile_key() else {
            return;
        };
        let Some(prefs) = self.saved_printer_profiles.get(&key).cloned() else {
            return;
        };
        let prefs = prefs.sanitized();
        if quality_modes {
            self.print_quality = prefs.print_quality;
        } else {
            self.print_quality = PrintQuality::Standard;
        }
        self.print_preview.cut_mode = prefs.cut_mode;
        self.print_preview.margin = prefs.margin_preset;
        if !self.printer_target.is_bluetooth() {
            self.auto_cut = prefs.auto_cut;
        }
        self.zoom_fit = prefs.zoom_fit;
        if !prefs.zoom_fit {
            self.zoom = prefs.zoom;
        }
        if prefs.calibration_enabled {
            self.calibration_enabled = true;
            self.calibration.name = prefs.calibration_name;
            self.calibration.offset_mm = prefs.calibration_offset_mm;
        }
    }

    pub fn add_symbol(&mut self, symbol: &str) {
        if let Some(index) = self.selected_element {
            let inserted = match &mut self.elements[index] {
                LabelElement::Text { content, .. } => {
                    content.push_str(symbol);
                    true
                }
                LabelElement::Object(LabelObject {
                    content: ObjectContent::Text { content, .. },
                    ..
                }) => {
                    content.push_str(symbol);
                    true
                }
                _ => false,
            };
            if inserted {
                self.mark_dirty();
                return;
            }
        }
        let element = if self.is_free_layout() {
            let height = self.printable_height_mm() * 0.8;
            let mut object = LabelObject::text(
                symbol.to_string(),
                self.default_object_frame(height, self.printable_height_mm()),
            );
            object.content_box = Some(content_box_for_frame(&object.frame));
            object.content_box.as_mut().unwrap().height_mm = height;
            object.layout = Some(Default::default());
            object.frame.y_mm = (self.printable_height_mm()
                - object.content_box.as_ref().unwrap().height_mm
                - object.layout.as_ref().unwrap().padding_mm * 2.0)
                .max(0.0)
                / 2.0;
            LabelElement::Object(object)
        } else {
            LabelElement::Text {
                content: symbol.to_string(),
                font_size: None,
                align: TextAlign::Left,
                rotation: 0.0,
                flip_h: false,
                flip_v: false,
                text_box: None,
            }
        };
        self.add_element(element);
    }

    pub fn add_image_bytes(&mut self, path: Option<std::path::PathBuf>, bytes: Vec<u8>) -> bool {
        let element = if self.is_free_layout() {
            let layer = match ptouch_render::image_loader::load_layer_from_reader(
                std::io::Cursor::new(&bytes),
                &Default::default(),
            ) {
                Ok(layer) => layer,
                Err(error) => {
                    self.status_message = error.to_string();
                    return false;
                }
            };
            let mut object = LabelObject::text(
                "",
                self.default_object_frame(10.0, self.printable_height_mm()),
            );
            object.content = ObjectContent::Image {
                path,
                image_data: bytes,
                bitmap: Some(layer.ink),
                preserve_alpha: true,
                coverage: layer.coverage.map(Box::new),
                tone: Default::default(),
            };
            let ObjectContent::Image {
                bitmap: Some(bitmap),
                ..
            } = &object.content
            else {
                return false;
            };
            // Fit the original aspect ratio inside a useful initial footprint.
            let aspect = f64::from(bitmap.width()) / f64::from(bitmap.height().max(1));
            let height = (self.printable_height_mm() * 0.8).min(40.0 / aspect);
            object.frame.width_mm = (height * aspect).max(25.4 / f64::from(self.target_dpi()));
            object.frame.height_mm = height.max(25.4 / f64::from(self.target_dpi()));
            object.frame.y_mm = (self.printable_height_mm() - object.frame.height_mm) / 2.0;
            object.content_box = Some(content_box_for_frame(&object.frame));
            object.layout = Some(Default::default());
            LabelElement::Object(object)
        } else {
            let element = LabelElement::image_from_bytes(path, bytes);
            if matches!(element, LabelElement::Image { bitmap: None, .. }) {
                return false;
            }
            element
        };
        self.add_element(element);
        true
    }

    pub fn add_line(&mut self) {
        if !self.is_free_layout() {
            return;
        }
        let thickness = 0.3_f64.max(25.4 / f64::from(self.target_dpi()));
        let length = (self.printable_height_mm() * 0.8).min(20.0).max(thickness);
        let mut frame = self.default_object_frame(length, thickness);
        frame.y_mm = (self.printable_height_mm() - thickness).max(0.0) / 2.0;
        self.add_element(LabelElement::Object(LabelObject {
            scene: None,
            sequence: None,
            border: None,
            content_box: Some(content_box_for_frame(&frame)),
            layout: Some(ptouch_render::object_layout::LayoutOptions {
                width: ptouch_render::object_layout::WidthSizing::Fixed,
                ..Default::default()
            }),
            frame,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            content: ObjectContent::Line {
                pattern: Default::default(),
            },
        }));
    }

    pub fn add_cut_mark(&mut self) {
        let element = if self.is_free_layout() {
            let frame = self.default_object_frame(1.27, self.printable_height_mm());
            LabelElement::Object(LabelObject {
                scene: None,
                sequence: None,
                border: None,
                content_box: Some(content_box_for_frame(&frame)),
                layout: Some(ptouch_render::object_layout::LayoutOptions {
                    padding_mm: 0.0,
                    ..Default::default()
                }),
                frame,
                rotation: 0.0,
                flip_h: false,
                flip_v: false,
                content: ObjectContent::CutMark,
            })
        } else {
            LabelElement::CutMark
        };
        self.add_element(element);
    }

    /// Conversion is explicit: opening or saving an older label never changes
    /// its flow layout. The shared renderer resolves positions for all callers.
    pub fn convert_to_free_layout(&mut self) -> ptouch_render::Result<()> {
        let mut document = self.document();
        document.convert_to_free_layout(
            self.tape_width_px,
            self.target_dpi(),
            &mut TextRenderer::new(),
        )?;
        self.document_version = document.version;
        self.elements = document.elements;
        self.mark_dirty();
        Ok(())
    }

    pub fn ensure_tracks_nonempty(&mut self) {
        if self.tracks.is_empty() {
            let id = self.next_track_id.max(1);
            self.next_track_id = id + 1;
            self.tracks
                .push(crate::tracks::LabelTrack::new(id, "Label 1"));
            self.active_track = 0;
        } else if self.active_track >= self.tracks.len() {
            self.active_track = self.tracks.len() - 1;
        }
        // Never allow an absorbed bottom-half track of a 2x joined pair to remain active.
        if self.active_track > 0 && self.tracks[self.active_track - 1].joined_with_next {
            self.active_track -= 1;
        }
    }

    /// Copy the active editor fields into `self.tracks[self.active_track]`.
    pub fn sync_active_track_out(&mut self) {
        self.ensure_tracks_nonempty();
        let t = &mut self.tracks[self.active_track];
        t.elements = self.elements.clone();
        t.manual_width_mm = self.manual_width_mm;
        t.custom_margins = self.custom_margins;
        t.equal_margins = self.equal_margins;
        t.margin_left_mm = self.margin_left_mm;
        t.margin_right_mm = self.margin_right_mm;
        t.flip_h = self.overall_flip_h;
        t.flip_v = self.overall_flip_v;
        t.preview_bitmap = self.preview_bitmap.clone();
        t.preview_texture = self.preview_texture.clone();
        t.preview_bounds = self.preview_bounds.clone();
        t.preview_content_bounds = self.preview_content_bounds.clone();
        t.preview_diagnostics = self.preview_diagnostics.clone();
        t.needs_rerender = self.needs_rerender;
    }

    /// Load `self.tracks[self.active_track]` into the active editor fields.
    pub fn sync_active_track_in(&mut self) {
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.ensure_tracks_nonempty();
        let t = &self.tracks[self.active_track];
        self.elements = t.elements.clone();
        self.manual_width_mm = t.manual_width_mm;
        self.custom_margins = t.custom_margins;
        self.equal_margins = t.equal_margins;
        self.margin_left_mm = t.margin_left_mm;
        self.margin_right_mm = t.margin_right_mm;
        self.overall_flip_h = t.flip_h;
        self.overall_flip_v = t.flip_v;
        self.preview_bitmap = t.preview_bitmap.clone();
        self.preview_texture = t.preview_texture.clone();
        self.preview_bounds = t.preview_bounds.clone();
        self.preview_content_bounds = t.preview_content_bounds.clone();
        self.preview_diagnostics = t.preview_diagnostics.clone();
        self.needs_rerender = t.needs_rerender;
    }

    /// Active left/right margins in mm (`(0.0, 0.0)` when custom margins are disabled).
    pub fn effective_margins_mm(&self) -> (f64, f64) {
        if self.custom_margins {
            let l = self.margin_left_mm.clamp(0.0, 100.0);
            let r = if self.equal_margins {
                l
            } else {
                self.margin_right_mm.clamp(0.0, 100.0)
            };
            (l, r)
        } else {
            (0.0, 0.0)
        }
    }

    /// Usable inner width (mm) between custom left and right margins when a
    /// manual label width is set.
    pub fn usable_width_mm(&self) -> Option<f64> {
        let mw = self.manual_width_mm?;
        let (ml, mr) = self.effective_margins_mm();
        Some((mw - ml - mr).max(2.0))
    }

    /// Current usable inner width (mm) of the active label (manual width minus
    /// margins if manual, otherwise rendered bitmap width minus margins).
    pub fn active_usable_width_mm(&self) -> f64 {
        if let Some(u) = self.usable_width_mm() {
            return u;
        }
        let (ml, mr) = self.effective_margins_mm();
        let dpi = f64::from(self.target_dpi().max(1));
        let total = self
            .preview_bitmap
            .as_ref()
            .map(|b| f64::from(b.width()) * 25.4 / dpi)
            .unwrap_or(f64::from(crate::tracks::EMPTY_LABEL_DISPLAY_MM));
        (total - ml - mr).max(2.0)
    }

    /// Enforce custom left/right margins on all freely positioned objects of
    /// the active label when `custom_margins` is enabled and a manual width is
    /// set: oversized objects are scaled down proportionally to fit between the
    /// two margin lines, and X positions are clamped inside `[0, usable_w - w]`.
    pub fn enforce_custom_margins(&mut self) {
        if !self.custom_margins {
            return;
        }
        let Some(usable_w) = self.usable_width_mm() else {
            return;
        };
        let mut changed = false;
        let max_h = self.printable_height_mm();
        for el in &mut self.elements {
            let Some(obj) = el.as_object_mut() else {
                continue;
            };
            if obj.scene.as_ref().is_some_and(|s| s.anchor.is_some()) {
                continue;
            }
            if !obj
                .layout
                .as_ref()
                .is_some_and(|p| p.placement == ptouch_render::object_layout::Placement::Free)
            {
                continue;
            }
            let (sin, cos) = f64::from(obj.rotation).to_radians().sin_cos();
            let cur_w = obj.content_box.as_ref().map_or(obj.frame.width_mm, |c| {
                c.width_mm * cos.abs() + c.height_mm * sin.abs()
            });
            if cur_w > usable_w + 1e-4 && cur_w > 0.1 {
                let scale = (usable_w / cur_w).clamp(0.05, 1.0);
                if let Some(c) = &mut obj.content_box {
                    c.width_mm *= scale;
                    c.height_mm *= scale;
                }
                obj.frame.width_mm *= scale;
                obj.frame.height_mm = (obj.frame.height_mm * scale).min(max_h);
                if let ObjectContent::Text {
                    font_size: Some(sz),
                    styles,
                    ..
                } = &mut obj.content
                {
                    *sz = (*sz * scale as f32).clamp(1.0, 512.0);
                    for span in styles {
                        if let Some(s) = &mut span.style.font_size {
                            *s = (*s * scale as f32).clamp(1.0, 512.0);
                        }
                    }
                }
                changed = true;
            }
            let new_w = obj.content_box.as_ref().map_or(obj.frame.width_mm, |c| {
                c.width_mm * cos.abs() + c.height_mm * sin.abs()
            });
            let max_x = (usable_w - new_w).max(0.0);
            if obj.frame.x_mm > max_x + 1e-4 {
                obj.frame.x_mm = max_x;
                changed = true;
            }
            let max_y = (max_h - obj.frame.height_mm).max(0.0);
            if obj.frame.y_mm > max_y + 1e-4 {
                obj.frame.y_mm = max_y;
                changed = true;
            }
        }
        if changed {
            self.mark_dirty();
            self.print_preview.needs_refresh = true;
        }
    }

    /// Effective printable tape height in pixels for a track (doubled when
    /// joined with the next track into a double-height span).
    pub fn track_tape_width_px(&self, idx: usize) -> u32 {
        let joined = self
            .tracks
            .get(idx)
            .is_some_and(|t| t.joined_with_next && idx + 1 < self.tracks.len());
        if joined {
            self.tape_width_px.saturating_mul(2)
        } else {
            self.tape_width_px
        }
    }

    /// Effective printable tape height in pixels for the active track.
    pub fn active_tape_width_px(&self) -> u32 {
        self.track_tape_width_px(self.active_track)
    }

    /// True when the print quality selector (including `180×360 High-Res`)
    /// should be available: either the connected printer supports quality
    /// modes, or we are editing offline so the user can design at their
    /// printer's `180×360` resolution without powering it on.
    pub fn can_use_quality_modes(&self) -> bool {
        self.printer_quality_modes || !self.printer_connected
    }

    /// True when 180×360 DPI High-Res printing & preview mode is active on a
    /// 180-DPI vertical printhead (e.g., PT-E560BT), online or offline.
    pub fn is_high_res_180x360(&self) -> bool {
        self.can_use_quality_modes()
            && self.target_dpi() == 180
            && self.print_quality == PrintQuality::HighRes
    }

    /// Horizontal/display DPI used for canvas preview scaling and rulers
    /// (`360` when `180×360 High-Res` is active, otherwise `target_dpi()`).
    pub fn preview_render_dpi(&self) -> u16 {
        if self.is_high_res_180x360() {
            360
        } else {
            self.target_dpi()
        }
    }

    /// Display vertical height in square screen pixels for the active track
    /// (`2 × active_tape_width_px` in `180×360 High-Res` so rectangular thermal
    /// dots display at true 1:1 physical proportions).
    pub fn preview_display_tape_px(&self) -> u32 {
        if self.is_high_res_180x360() {
            self.active_tape_width_px().saturating_mul(2)
        } else {
            self.active_tape_width_px()
        }
    }

    /// True if track `idx` is the absorbed bottom half of track `idx - 1`.
    pub fn is_track_absorbed_by_prev(&self, idx: usize) -> bool {
        idx > 0
            && self
                .tracks
                .get(idx - 1)
                .is_some_and(|prev| prev.joined_with_next)
    }

    /// Proportionally rescale all objects across all label tracks when the
    /// inserted tape cartridge height changes (e.g. swapping 24 mm -> 12 mm).
    pub fn rescale_all_tracks_for_tape_height(
        &mut self,
        old_printable_h_mm: f64,
        new_printable_h_mm: f64,
    ) {
        if !old_printable_h_mm.is_finite()
            || !new_printable_h_mm.is_finite()
            || old_printable_h_mm <= 0.0
            || new_printable_h_mm <= 0.0
        {
            return;
        }
        let scale = new_printable_h_mm / old_printable_h_mm;
        if !scale.is_finite() || (scale - 1.0).abs() < 1e-4 {
            return;
        }
        self.sync_active_track_out();
        let track_count = self.tracks.len();
        for (idx, track) in self.tracks.iter_mut().enumerate() {
            let max_h = if track.joined_with_next && idx + 1 < track_count {
                new_printable_h_mm * 2.0
            } else {
                new_printable_h_mm
            };
            if let Some(w) = &mut track.manual_width_mm {
                *w = (*w * scale).clamp(
                    crate::tracks::MIN_MANUAL_WIDTH_MM,
                    crate::tracks::MAX_MANUAL_WIDTH_MM,
                );
            }
            for element in &mut track.elements {
                match element {
                    LabelElement::Object(obj) => {
                        obj.frame.x_mm = (obj.frame.x_mm * scale).max(0.0);
                        obj.frame.y_mm = (obj.frame.y_mm * scale).max(0.0);
                        obj.frame.width_mm = (obj.frame.width_mm * scale).max(0.5);
                        obj.frame.height_mm = (obj.frame.height_mm * scale).clamp(0.5, max_h);
                        if obj.frame.y_mm + obj.frame.height_mm > max_h {
                            obj.frame.y_mm = (max_h - obj.frame.height_mm).max(0.0);
                        }
                        if let Some(cbox) = &mut obj.content_box {
                            cbox.width_mm = (cbox.width_mm * scale).max(0.5);
                            cbox.height_mm = (cbox.height_mm * scale).clamp(0.5, max_h);
                            cbox.offset_x_mm *= scale;
                            cbox.offset_y_mm *= scale;
                        }
                        if let Some(border) = &mut obj.border {
                            border.width_mm = (border.width_mm * scale).clamp(0.15, 5.0);
                            border.padding_mm = (border.padding_mm * scale).clamp(0.0, 10.0);
                        }
                        match &mut obj.content {
                            ObjectContent::Text {
                                font_size, styles, ..
                            } => {
                                if let Some(sz) = font_size {
                                    *sz = (*sz * scale as f32).clamp(3.0, 200.0);
                                }
                                for span in styles {
                                    if let Some(sz) = &mut span.style.font_size {
                                        *sz = (*sz * scale as f32).clamp(3.0, 200.0);
                                    }
                                }
                            }
                            ObjectContent::Shape { style } => {
                                if style.stroke_width_mm > 0.0 {
                                    style.stroke_width_mm =
                                        (style.stroke_width_mm * scale).clamp(0.15, 10.0);
                                }
                            }
                            ObjectContent::Frame { style } => {
                                style.stroke_width_mm =
                                    (style.stroke_width_mm * scale).clamp(0.15, 10.0);
                                style.corner_size_mm =
                                    (style.corner_size_mm * scale).clamp(0.0, 20.0);
                            }
                            ObjectContent::Table { table } => {
                                for col in &mut table.columns_mm {
                                    *col = (*col * scale).max(1.0);
                                }
                                for row in &mut table.rows_mm {
                                    *row = (*row * scale).max(1.0);
                                }
                                if table.outer_border_mm > 0.0 {
                                    table.outer_border_mm =
                                        (table.outer_border_mm * scale).clamp(0.15, 5.0);
                                }
                                if table.inner_grid_mm > 0.0 {
                                    table.inner_grid_mm =
                                        (table.inner_grid_mm * scale).clamp(0.15, 5.0);
                                }
                                table.cell_padding_mm =
                                    (table.cell_padding_mm * scale).clamp(0.0, 10.0);
                                for cell in &mut table.cells {
                                    if let Some(sz) = &mut cell.font_size {
                                        *sz = (*sz * scale as f32).clamp(3.0, 200.0);
                                    }
                                }
                            }
                            ObjectContent::Image { .. }
                            | ObjectContent::Line { .. }
                            | ObjectContent::Barcode { .. }
                            | ObjectContent::CutMark
                            | ObjectContent::Padding => {}
                        }
                    }
                    LabelElement::Text { font_size, .. } => {
                        if let Some(sz) = font_size {
                            *sz = (*sz * scale as f32).clamp(3.0, 200.0);
                        }
                    }
                    LabelElement::Padding { pixels } => {
                        *pixels = ((*pixels as f64 * scale).round() as u32).max(1);
                    }
                    LabelElement::Image { .. } | LabelElement::CutMark => {}
                }
            }
            track.needs_rerender = true;
        }
        self.sync_active_track_in();
        self.zoom_fit = true;
        self.mark_dirty();
        self.mark_all_tracks_dirty();
        self.print_preview.needs_refresh = true;
    }

    /// Mark every track dirty (e.g. after tape width, DPI, or font change).
    pub fn mark_all_tracks_dirty(&mut self) {
        for track in &mut self.tracks {
            track.needs_rerender = true;
        }
        self.needs_rerender = true;
    }

    /// Switch the active label track to `idx`.
    pub fn activate_track(&mut self, idx: usize) {
        self.ensure_tracks_nonempty();
        if idx >= self.tracks.len() {
            return;
        }
        let target_idx = if self.is_track_absorbed_by_prev(idx) {
            idx - 1
        } else {
            idx
        };
        if target_idx == self.active_track {
            return;
        }
        self.sync_active_track_out();
        self.tracks[self.active_track].history = std::mem::take(&mut self.history);
        self.active_track = target_idx;
        self.sync_active_track_in();
        self.select_canvas_target(None);
        self.selection.clear();
        self.selected_element = None;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.history = std::mem::take(&mut self.tracks[target_idx].history);
        self.output_range = Default::default();
        self.print_preview.needs_refresh = true;
    }

    /// Add a new blank label directly below the last track and activate it.
    pub fn add_track(&mut self) {
        self.sync_active_track_out();
        let id = self.next_track_id.max(1);
        self.next_track_id = id + 1;
        let name = format!("Label {}", self.tracks.len() + 1);
        let mut track = crate::tracks::LabelTrack::new(id, name);
        track.custom_margins = self.custom_margins;
        track.equal_margins = self.equal_margins;
        track.margin_left_mm = self.margin_left_mm;
        track.margin_right_mm = self.margin_right_mm;
        self.tracks.push(track);
        let new_idx = self.tracks.len() - 1;
        self.activate_track(new_idx);
        self.status_message = format!("Added {}", self.tracks[new_idx].name);
    }

    /// Duplicate track `idx` right below it and activate the copy.
    pub fn duplicate_track(&mut self, idx: usize) {
        self.sync_active_track_out();
        if idx >= self.tracks.len() {
            return;
        }
        let id = self.next_track_id.max(1);
        self.next_track_id = id + 1;
        let src = &self.tracks[idx];
        let mut copy = crate::tracks::LabelTrack::new(id, format!("{} Copy", src.name));
        copy.elements = src.elements.clone();
        copy.manual_width_mm = src.manual_width_mm;
        copy.custom_margins = src.custom_margins;
        copy.equal_margins = src.equal_margins;
        copy.margin_left_mm = src.margin_left_mm;
        copy.margin_right_mm = src.margin_right_mm;
        copy.flip_h = src.flip_h;
        copy.flip_v = src.flip_v;
        copy.needs_rerender = true;
        let joined = src.joined_with_next && idx + 1 < self.tracks.len();
        let insert_at = idx + 1 + usize::from(joined);
        copy.joined_with_next = joined;
        self.tracks.insert(insert_at, copy);
        if joined {
            let mut bottom = crate::tracks::LabelTrack::new(
                self.next_track_id,
                format!("{} Copy", self.tracks[idx + 1].name),
            );
            self.next_track_id += 1;
            bottom.manual_width_mm = self.tracks[idx + 1].manual_width_mm;
            self.tracks.insert(insert_at + 1, bottom);
        }
        if self.active_track >= insert_at {
            self.active_track += 1 + usize::from(joined);
        }
        self.activate_track(insert_at);
        self.status_message = format!("Duplicated {}", self.tracks[insert_at].name);
    }

    /// Delete track `idx` (or clear it if it is the sole track).
    pub fn delete_track(&mut self, idx: usize) {
        self.sync_active_track_out();
        if idx >= self.tracks.len() {
            return;
        }
        let first = if self.is_track_absorbed_by_prev(idx) {
            idx - 1
        } else {
            idx
        };
        let count = if self.tracks[first].joined_with_next && first + 1 < self.tracks.len() {
            2
        } else {
            1
        };
        self.tracks[self.active_track].history = std::mem::take(&mut self.history);
        let removed: Vec<_> = self.tracks.drain(first..first + count).collect();
        self.status_message = format!("Removed {}. Restore it from File.", removed[0].name);
        let placeholder = self.tracks.is_empty().then_some(self.next_track_id);
        self.removed_track = Some((first, removed, placeholder));
        let previous = self.active_track;
        self.ensure_tracks_nonempty();
        let next = if previous >= first + count {
            previous - count
        } else {
            previous.min(first)
        };
        self.select_after_structure_change(next.min(self.tracks.len() - 1));
    }

    pub fn restore_removed_track(&mut self) {
        let Some((index, removed, placeholder)) = self.removed_track.take() else {
            return;
        };
        self.sync_active_track_out();
        self.tracks[self.active_track].history = std::mem::take(&mut self.history);
        if self.tracks.len() == 1
            && Some(self.tracks[0].id) == placeholder
            && self.tracks[0].elements.is_empty()
            && self.manual_width_mm.is_none()
            && !self.custom_margins
            && self.tracks[0].name == "Label 1"
        {
            self.tracks.clear();
        }
        let mut at = index.min(self.tracks.len());
        if at > 0 && self.tracks[at - 1].joined_with_next {
            at += 1;
        }
        self.tracks.splice(at..at, removed);
        self.select_after_structure_change(at);
        self.status_message = "Label restored".into();
    }

    pub fn select_after_structure_change(&mut self, index: usize) {
        self.active_track = if self.is_track_absorbed_by_prev(index) {
            index - 1
        } else {
            index
        };
        self.sync_active_track_in();
        self.select_canvas_target(None);
        self.selection.clear();
        self.selected_element = None;
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.history = std::mem::take(&mut self.tracks[self.active_track].history);
        self.output_range = Default::default();
        self.print_preview.needs_refresh = true;
    }

    /// Set or clear manual label width (disabling/enabling auto-width) on track `idx`.
    pub fn set_track_manual_width(&mut self, idx: usize, width_mm: Option<f64>) {
        self.sync_active_track_out();
        if idx >= self.tracks.len() {
            return;
        }
        let clamped = width_mm.map(|w| {
            w.clamp(
                crate::tracks::MIN_MANUAL_WIDTH_MM,
                crate::tracks::MAX_MANUAL_WIDTH_MM,
            )
        });
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.tracks[idx].manual_width_mm = clamped;
        self.tracks[idx].needs_rerender = true;
        if idx == self.active_track {
            self.manual_width_mm = clamped;
            self.output_range = Default::default();
            if self.custom_margins && clamped.is_some() {
                self.enforce_custom_margins();
            }
            self.needs_rerender = true;
        }
        self.print_preview.needs_refresh = true;
    }

    /// Join track `idx` with track `idx + 1` into a single double-height label,
    /// or split a joined pair back into two separate labels.
    pub fn toggle_join_track(&mut self, idx: usize) {
        self.sync_active_track_out();
        if idx + 1 >= self.tracks.len() {
            return;
        }
        let strip_h_mm = self.single_strip_printable_height_mm();
        if self.tracks[idx].joined_with_next {
            // Split: move elements whose center sits in the bottom half back to idx + 1.
            self.tracks[idx].joined_with_next = false;
            let mut keep_top = Vec::new();
            let mut move_bot = Vec::new();
            for mut el in std::mem::take(&mut self.tracks[idx].elements) {
                let in_bottom = el.as_object().is_some_and(|o| {
                    let cy = o.frame.y_mm + o.frame.height_mm * 0.5;
                    cy >= strip_h_mm
                });
                if in_bottom {
                    if let Some(o) = el.as_object_mut() {
                        o.frame.y_mm = (o.frame.y_mm - strip_h_mm).max(0.0);
                    }
                    move_bot.push(el);
                } else {
                    if let Some(o) = el.as_object_mut() {
                        o.frame.height_mm = o.frame.height_mm.min(strip_h_mm);
                        o.frame.y_mm = o.frame.y_mm.min((strip_h_mm - o.frame.height_mm).max(0.0));
                    }
                    keep_top.push(el);
                }
            }
            self.tracks[idx].elements = keep_top;
            self.tracks[idx + 1].elements.extend(move_bot);
            self.tracks[idx].needs_rerender = true;
            self.tracks[idx + 1].needs_rerender = true;
            self.tracks[self.active_track].history = std::mem::take(&mut self.history);
            self.tracks[idx].history = Default::default();
            self.tracks[idx + 1].history = Default::default();
            self.select_after_structure_change(idx);
            self.print_preview.needs_refresh = true;
            self.status_message = format!(
                "Split {} and {} back into two separate labels",
                self.tracks[idx].name,
                self.tracks[idx + 1].name
            );
        } else {
            // Ensure idx is not itself absorbed by idx - 1, and idx + 1 is not joined downward.
            if self.is_track_absorbed_by_prev(idx) || self.tracks[idx + 1].joined_with_next {
                self.status_message =
                    "Only two adjacent unjoined labels can be snapped together.".into();
                return;
            }
            let mut bottom_els = std::mem::take(&mut self.tracks[idx + 1].elements);
            for el in &mut bottom_els {
                if let Some(o) = el.as_object_mut() {
                    o.frame.y_mm += strip_h_mm;
                }
            }
            self.tracks[idx].elements.extend(bottom_els);
            self.tracks[idx].joined_with_next = true;
            self.tracks[idx].needs_rerender = true;
            self.tracks[idx + 1].needs_rerender = true;
            self.tracks[self.active_track].history = std::mem::take(&mut self.history);
            self.tracks[idx].history = Default::default();
            self.tracks[idx + 1].history = Default::default();
            self.select_after_structure_change(idx);
            self.select_canvas_target(None);
            self.selection.clear();
            self.selected_element = None;
            self.editor_generation = self.editor_generation.wrapping_add(1);
            self.selection_revision = self.selection_revision.wrapping_add(1);
            self.needs_rerender = true;
            self.mark_all_tracks_dirty();
            self.print_preview.needs_refresh = true;
            self.status_message = format!(
                "Joined {} + {} into one double-height label (prints as Top + Bottom strips)",
                self.tracks[idx].name,
                self.tracks[idx + 1].name
            );
        }
    }

    /// Copy selected element(s) (and their attached scene children) into the
    /// in-app element clipboard for Ctrl+V paste at the mouse pointer.
    pub fn copy_selected_to_clipboard(&mut self) -> bool {
        let mut selected = self.selected_indices();
        if selected.is_empty()
            && let Some(idx) = self.selected_element
            && idx < self.elements.len()
        {
            selected.push(idx);
        }
        if selected.is_empty() {
            return false;
        }
        let mut all = std::collections::BTreeSet::new();
        for idx in selected {
            all.insert(idx);
            all.extend(ptouch_render::scene::children(&self.elements, idx));
        }
        self.clipboard_elements = all
            .into_iter()
            .filter_map(|i| self.elements.get(i).cloned())
            .collect();
        let n = self.clipboard_elements.len();
        self.status_message = format!(
            "Copied {} element{} — press Ctrl+V on any label to paste at mouse pointer",
            n,
            if n == 1 { "" } else { "s" }
        );
        !self.clipboard_elements.is_empty()
    }

    /// Paste copied elements at the current mouse pointer position on the
    /// hovered label (or shifted +3 mm on the active label if pointer is off-canvas).
    pub fn paste_from_clipboard_at_pointer(&mut self) -> bool {
        if self.clipboard_elements.is_empty() {
            return false;
        }
        let mut clones = self.clipboard_elements.clone();
        // Switch active track if the user is hovering a different label.
        let target_pos = self.last_canvas_pointer_mm;
        if let Some((track_idx, _, _)) = target_pos
            && track_idx < self.tracks.len()
            && track_idx != self.active_track
            && !self.is_track_absorbed_by_prev(track_idx)
        {
            self.activate_track(track_idx);
        }
        let max_h = self.printable_height_mm();
        // Compute bounding origin of copied objects so multi-element paste keeps relative layout.
        let min_x = clones
            .iter()
            .filter_map(|e| e.as_object().map(|o| o.frame.x_mm))
            .fold(f64::INFINITY, f64::min);
        let min_y = clones
            .iter()
            .filter_map(|e| e.as_object().map(|o| o.frame.y_mm))
            .fold(f64::INFINITY, f64::min);
        let origin_x = if min_x.is_finite() { min_x } else { 0.0 };
        let origin_y = if min_y.is_finite() { min_y } else { 0.0 };

        let mut next_scene_id = self
            .elements
            .iter()
            .filter_map(|e| e.as_object()?.scene.as_ref().map(|s| s.id))
            .max()
            .unwrap_or(0)
            + 1;
        let mut id_remap = std::collections::HashMap::new();
        for el in &clones {
            if let Some(id) = el.as_object().and_then(|o| o.scene.as_ref().map(|s| s.id)) {
                id_remap.insert(id, next_scene_id);
                next_scene_id += 1;
            }
        }

        let start_idx = self.elements.len();
        for el in &mut clones {
            if let Some(o) = el.as_object_mut() {
                o.sequence = None;
                o.frame.position = PositionMode::Absolute;
                if let Some(layout) = &mut o.layout {
                    layout.placement = ptouch_render::object_layout::Placement::Free;
                    layout.padding_mm = 0.0;
                }
                if let Some(c) = &mut o.content_box {
                    c.offset_x_mm = 0.0;
                    c.offset_y_mm = 0.0;
                }
                if let Some((_, px, py)) = target_pos {
                    let rel_x = o.frame.x_mm - origin_x;
                    let rel_y = o.frame.y_mm - origin_y;
                    o.frame.x_mm = (px + rel_x).max(0.0);
                    let max_y = (max_h - o.frame.height_mm).max(0.0);
                    o.frame.y_mm = (py + rel_y - o.frame.height_mm * 0.5).clamp(0.0, max_y);
                } else {
                    o.frame.x_mm = (o.frame.x_mm + 3.0).max(0.0);
                }
                if let Some(scene) = &mut o.scene {
                    if let Some(&new_id) = id_remap.get(&scene.id) {
                        scene.id = new_id;
                    }
                    if let Some(anchor) = &mut scene.anchor {
                        if let Some(&new_host) = id_remap.get(&anchor.target) {
                            anchor.target = new_host;
                        } else {
                            scene.anchor = None;
                        }
                    }
                }
            }
            self.elements.push(el.clone());
        }
        let pasted_indices: Vec<usize> = (start_idx..self.elements.len()).collect();
        if let Some(&first) = pasted_indices.first() {
            self.set_selected_indices(&pasted_indices, Some(first));
        }
        self.mark_dirty();
        self.status_message = format!(
            "Pasted {} element{}{}",
            pasted_indices.len(),
            if pasted_indices.len() == 1 { "" } else { "s" },
            if target_pos.is_some() {
                " at mouse pointer"
            } else {
                ""
            }
        );
        true
    }

    /// Paste raw PNG bytes from the system clipboard as a new image at the
    /// mouse pointer on the hovered (or active) label.
    pub fn paste_image_bytes_at_pointer(&mut self, png_bytes: Vec<u8>) -> bool {
        let target_pos = self.last_canvas_pointer_mm;
        if let Some((track_idx, _, _)) = target_pos
            && track_idx < self.tracks.len()
            && track_idx != self.active_track
            && !self.is_track_absorbed_by_prev(track_idx)
        {
            self.activate_track(track_idx);
        }
        if !self.add_image_bytes(None, png_bytes) {
            return false;
        }
        if let Some((_, px, py)) = target_pos
            && let Some(idx) = self.selected_element
        {
            let max_h = self.printable_height_mm();
            if let Some(obj) = self.elements.get_mut(idx).and_then(|e| e.as_object_mut()) {
                obj.frame.x_mm = px.max(0.0);
                obj.frame.y_mm = (py - obj.frame.height_mm * 0.5)
                    .clamp(0.0, (max_h - obj.frame.height_mm).max(0.0));
            }
            if self.custom_margins {
                self.enforce_custom_margins();
            }
            self.mark_dirty();
        }
        self.status_message =
            "Pasted image from clipboard (adjust Shading & Blackpoint on the right)".into();
        true
    }

    /// Move an element (and any attached scene children) from `from_track` to
    /// `to_track` at `(new_x_mm, new_y_mm)`, activating `to_track` and selecting
    /// the moved element.
    pub fn move_element_to_track(
        &mut self,
        from_track: usize,
        element_idx: usize,
        to_track: usize,
        new_x_mm: f64,
        new_y_mm: f64,
    ) -> Option<usize> {
        self.sync_active_track_out();
        if from_track >= self.tracks.len()
            || to_track >= self.tracks.len()
            || from_track == to_track
            || element_idx >= self.tracks[from_track].elements.len()
        {
            return None;
        }

        // Collect the moved element plus any children anchored to its scene ID.
        let host_id = self.tracks[from_track].elements[element_idx]
            .as_object()
            .and_then(|o| o.scene.as_ref())
            .map(|s| s.id);

        let mut remove_indices = vec![element_idx];
        if let Some(hid) = host_id {
            for (i, el) in self.tracks[from_track].elements.iter().enumerate() {
                if i != element_idx
                    && el
                        .as_object()
                        .and_then(|o| o.scene.as_ref())
                        .and_then(|s| s.anchor.as_ref())
                        .is_some_and(|a| a.target == hid)
                {
                    remove_indices.push(i);
                }
            }
        }
        remove_indices.sort_unstable();

        // Extract in forward order, then remove in reverse order.
        let mut moved: Vec<LabelElement> = remove_indices
            .iter()
            .map(|&i| self.tracks[from_track].elements[i].clone())
            .collect();
        for &i in remove_indices.iter().rev() {
            self.tracks[from_track].elements.remove(i);
        }

        // Position the moved primary element at the drop coordinates in `to_track`.
        let clamped_x = new_x_mm.max(0.0);
        let clamped_y = new_y_mm.clamp(0.0, self.printable_height_mm().max(1.0));
        if let Some(primary) = moved.first_mut() {
            match primary {
                LabelElement::Object(obj) => {
                    obj.frame.position = PositionMode::Absolute;
                    obj.frame.x_mm = clamped_x;
                    obj.frame.y_mm = clamped_y;
                    obj.sequence = None;
                    if let Some(scene) = &mut obj.scene {
                        scene.anchor = None;
                    }
                }
                LabelElement::Text { text_box, .. } => {
                    let frame = text_box.get_or_insert_with(TextBox::default);
                    frame.position = PositionMode::Absolute;
                    frame.x_mm = clamped_x;
                    frame.y_mm = clamped_y;
                }
                _ => {}
            }
        }

        // Avoid scene ID collisions in the destination track.
        let mut next_scene_id = self.tracks[to_track]
            .elements
            .iter()
            .filter_map(LabelElement::as_object)
            .filter_map(|o| o.scene.as_ref().map(|s| s.id))
            .max()
            .unwrap_or(0)
            + 1;
        let mut remapped_host: Option<(u64, u64)> = None;
        for (k, el) in moved.iter_mut().enumerate() {
            if let Some(obj) = el.as_object_mut()
                && let Some(scene) = &mut obj.scene
            {
                let old_id = scene.id;
                let new_id = next_scene_id;
                next_scene_id += 1;
                scene.id = new_id;
                if k == 0 {
                    remapped_host = Some((old_id, new_id));
                } else if let Some((old_h, new_h)) = remapped_host
                    && let Some(anchor) = &mut scene.anchor
                    && anchor.target == old_h
                {
                    anchor.target = new_h;
                }
            }
        }

        let new_primary_idx = self.tracks[to_track].elements.len();
        self.tracks[to_track].elements.extend(moved);
        self.tracks[from_track].needs_rerender = true;
        self.tracks[to_track].needs_rerender = true;

        // Activate destination track and select the dropped object.
        self.active_track = to_track;
        self.sync_active_track_in();
        self.selected_element = Some(new_primary_idx);
        self.selection.clear();
        self.select_canvas_target(Some(CanvasTarget {
            element: new_primary_idx,
            edit: CanvasEditTarget::Content,
        }));
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.selection_revision = self.selection_revision.wrapping_add(1);
        self.history = Default::default();
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.print_preview.needs_refresh = true;
        self.status_message = format!("Moved object to {}", self.tracks[to_track].name);
        Some(new_primary_idx)
    }

    /// Build a [`LabelDocument`] for track `idx` using global tape/dpi/font settings.
    pub fn track_document(&self, idx: usize) -> LabelDocument {
        if idx == self.active_track {
            return self.document();
        }
        let t = &self.tracks[idx];
        let version = t
            .elements
            .iter()
            .fold(self.document_version, |version, element| {
                version.max(element.minimum_version())
            });
        LabelDocument {
            version,
            tape_width_mm: self.tape_width_mm,
            dpi: self.design_dpi,
            font_name: self.font_name.clone(),
            font_margin: self.font_margin,
            flip_h: t.flip_h,
            flip_v: t.flip_v,
            elements: t.elements.clone(),
        }
    }

    /// True when at least one track contains printable elements.
    pub fn any_printable_track(&self) -> bool {
        if !self.elements.is_empty() {
            return true;
        }
        self.tracks
            .iter()
            .enumerate()
            .any(|(i, t)| i != self.active_track && t.has_printable_elements())
    }

    /// Reset tracks to a single track synced from the active single document.
    pub fn reset_tracks_from_single_doc(&mut self) {
        let mut t = crate::tracks::LabelTrack::new(1, "Label 1");
        t.elements = self.elements.clone();
        t.flip_h = self.overall_flip_h;
        t.flip_v = self.overall_flip_v;
        t.manual_width_mm = None;
        t.needs_rerender = true;
        self.removed_track = None;
        self.tracks = vec![t];
        self.active_track = 0;
        self.next_track_id = 2;
        self.manual_width_mm = None;
        self.custom_margins = false;
        self.equal_margins = true;
        self.margin_left_mm = 2.0;
        self.margin_right_mm = 2.0;
        self.pending_delete_track = None;
    }

    /// Populate all tracks from a loaded multi-track project.
    pub fn load_tracks(&mut self, loaded: Vec<crate::tracks::LoadedTrack>, active: usize) {
        self.removed_track = None;
        self.tracks.clear();
        let mut next_id = 1u64;
        for lt in loaded {
            let mut t = crate::tracks::LabelTrack::new(next_id, lt.name);
            next_id += 1;
            t.elements = lt.elements;
            t.manual_width_mm = lt.manual_width_mm;
            t.custom_margins = lt.custom_margins;
            t.equal_margins = lt.equal_margins;
            t.margin_left_mm = lt.margin_left_mm;
            t.margin_right_mm = lt.margin_right_mm;
            t.joined_with_next = lt.joined_with_next;
            t.flip_h = lt.flip_h;
            t.flip_v = lt.flip_v;
            t.needs_rerender = true;
            self.tracks.push(t);
        }
        self.next_track_id = next_id;
        self.ensure_tracks_nonempty();
        self.active_track = active.min(self.tracks.len() - 1);
        self.sync_active_track_in();
        self.pending_delete_track = None;
        self.mark_all_tracks_dirty();
    }

    pub fn is_printer_busy(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.network_discovering {
            return true;
        }
        self.operation_in_progress
            || self.connecting
            || self.bluetooth_discovering
            || self.printer_needs_check
    }

    pub fn printer_ready_for_output(&self) -> bool {
        self.printer_connected
            && !self.is_printer_busy()
            && self.printer_media_error.is_none()
            && (self.printer_target.is_usb()
                || (self.printer_target.is_bluetooth() && !cfg!(target_os = "linux"))
                || self
                    .preview_status
                    .as_ref()
                    .is_some_and(|status| status.media_width == self.tape_width_mm))
            && self.printer_device.as_ref().is_none_or(|info| {
                ptouch_core::tape::find_tape_for_device(self.tape_width_mm, info).is_some()
            })
    }

    pub fn available_tapes(&self) -> &'static [ptouch_core::tape::TapeInfo] {
        if (self.printer_connected || self.preview_uses_printer)
            && let Some(info) = &self.printer_device
        {
            return ptouch_core::tape::supported_tapes_for_device(info);
        }
        ptouch_core::tape::supported_tapes(self.target_dpi())
    }

    pub fn apply_usb_connection(
        &mut self,
        info: ptouch_core::DeviceInfo,
        status: Option<ptouch_core::PrinterStatus>,
        error: Option<String>,
    ) {
        let initial_blank = self.elements.is_empty()
            && self.document_session.current_path().is_none()
            && !self.document_session.is_modified(&self.document());
        let old_geometry = (self.target_dpi(), self.tape_width_mm, self.tape_width_px);
        let old_preview_dpi = self.preview_render_dpi();
        let was_connected = self.printer_connected;
        self.printer_connected = true;
        self.last_connected_target = Some(self.printer_target.clone());
        self.preview_status = None;
        self.preview_uses_printer = true;
        self.connecting = false;
        self.printer_max_px = info.max_px;
        self.printer_dpi = info.dpi;
        self.printer_quality_modes = false;
        self.print_quality = PrintQuality::Standard;
        self.printer_model = Some(info.name.to_string());
        if !was_connected {
            self.restore_printer_profile(false);
        }
        self.remember_current_printer_profile();
        self.printer_device = Some(info);
        self.printer_manual_tape = status.is_none();
        self.printer_media_error = error;
        if let Some(status) = status {
            if status.media_width > 0 {
                self.tape_width_mm = status.media_width;
            }
            if !matches!(status.media_type, 0x01 | 0x03) {
                self.printer_media_error = Some("PT-E550W currently supports TZe tape only".into());
            }
        }
        self.printer_status = Some(self.printer_media_error.clone().unwrap_or_else(|| {
            if self.printer_manual_tape {
                "Connected. Check the selected TZe tape width.".into()
            } else {
                "Connected".into()
            }
        }));
        self.update_tape_pixels();
        let new_preview_dpi = self.preview_render_dpi();
        self.rescale_zoom_for_dpi(old_preview_dpi, new_preview_dpi);
        if old_geometry != (self.target_dpi(), self.tape_width_mm, self.tape_width_px)
            || new_preview_dpi != old_preview_dpi
        {
            self.mark_all_tracks_dirty();
            self.print_preview.needs_refresh = true;
        }
        if initial_blank {
            self.document_session.reset(&self.document());
        }
    }

    pub fn request_printer_status(&mut self) {
        if self.is_printer_busy() || self.printer_cmd_tx.is_none() {
            return;
        }
        self.connecting = true;
        if self
            .printer_cmd_tx
            .as_ref()
            .unwrap()
            .send(PrinterCommand::Poll(self.printer_target.clone()))
            .is_err()
        {
            self.connecting = false;
            self.printer_connected = false;
            self.printer_model = None;
            self.printer_status =
                Some("Printer connection is unavailable. Restart the program.".into());
        }
    }

    #[cfg(any(target_os = "linux", target_os = "macos", test))]
    pub fn request_bluetooth_discovery(&mut self) {
        if self.is_printer_busy() || self.printer_cmd_tx.is_none() {
            return;
        }
        self.bluetooth_discovery_error = None;
        self.bluetooth_discovering = true;
        if self
            .printer_cmd_tx
            .as_ref()
            .unwrap()
            .send(PrinterCommand::DiscoverBluetooth)
            .is_err()
        {
            self.bluetooth_discovering = false;
            self.bluetooth_discovery_error =
                Some("Bluetooth is unavailable. Restart the program.".into());
            self.printer_connected = false;
            self.printer_model = None;
            self.printer_status =
                Some("Printer connection is unavailable. Restart the program.".into());
        }
    }

    /// A connected wireless printer supplies both the width and the printable area.
    pub fn apply_layout_tape(&mut self, width_mm: u8) {
        if self.printer_target.is_usb() || !self.printer_connected {
            self.tape_width_mm = width_mm;
            self.update_tape_pixels();
        }
    }

    /// Update the tape width in pixels based on the current tape_width_mm
    /// and the connected printer's resolution.
    pub fn update_tape_pixels(&mut self) {
        if (self.printer_connected || self.preview_uses_printer)
            && let Some(info) = &self.printer_device
        {
            if let Some(tape) = ptouch_core::tape::find_tape_for_device(self.tape_width_mm, info) {
                self.tape_width_px = u32::from(tape.pixels);
            }
            return;
        }
        if let Some(tape) = ptouch_core::tape::find_tape(self.tape_width_mm, self.target_dpi()) {
            let px = u32::from(tape.pixels);
            self.tape_width_px = if (self.printer_connected || self.preview_uses_printer)
                && self.printer_max_px > 0
            {
                px.min(u32::from(self.printer_max_px))
            } else {
                px
            };
        }
    }

    /// Mark the preview as needing re-render.
    pub fn mark_dirty(&mut self) {
        self.edit_revision = self.edit_revision.wrapping_add(1);
        self.needs_rerender = true;
    }

    pub fn history_step(&mut self, redo: bool) {
        if let Some(snapshot) = self.history.step(redo) {
            self.restore_document(snapshot.document);
            self.set_selected_indices(&snapshot.selection_set, snapshot.selection);
            self.status_message = if redo { "Redo" } else { "Undo" }.into();
        }
    }

    pub fn restore_document(&mut self, doc: LabelDocument) {
        let same_content = self.elements.len() == doc.elements.len()
            && self.elements.iter().zip(&doc.elements).all(|(a, b)| {
                match (a.as_object(), b.as_object()) {
                    (Some(a), Some(b)) => a.content == b.content,
                    _ => false,
                }
            });
        let generation = self.editor_generation;
        self.document_version = doc.version;
        self.elements = doc.elements;
        self.design_dpi = doc.dpi;
        self.font_name = doc.font_name;
        self.font_margin = doc.font_margin;
        self.overall_flip_h = doc.flip_h;
        self.overall_flip_v = doc.flip_v;
        self.apply_layout_tape(doc.tape_width_mm);
        self.validate_selection();
        if same_content {
            self.editor_generation = generation;
        }
        self.canvas_hover_target = None;
        self.canvas_drag_target = None;
        self.mark_dirty();
    }

    /// Ensure the selected element index is valid.
    pub fn validate_selection(&mut self) {
        self.editor_generation = self.editor_generation.wrapping_add(1);
        self.selection_revision = self.selection_revision.wrapping_add(1);
        if let Some(idx) = self.selected_element
            && idx >= self.elements.len()
        {
            self.selected_element = if self.elements.is_empty() {
                None
            } else {
                Some(self.elements.len() - 1)
            };
        }
    }
}

/// Both v2 text boxes and newer objects define physical template slots.
fn slot_frame(element: &LabelElement) -> Option<&TextBox> {
    match element {
        LabelElement::Object(object) => Some(&object.frame),
        LabelElement::Text { text_box, .. } => text_box.as_ref(),
        _ => None,
    }
}

fn slot_frame_mut(element: &mut LabelElement) -> Option<&mut TextBox> {
    match element {
        LabelElement::Object(object) => Some(&mut object.frame),
        LabelElement::Text { text_box, .. } => text_box.as_mut(),
        _ => None,
    }
}

fn content_box_for_frame(frame: &TextBox) -> ContentBox {
    ContentBox {
        width_mm: frame.width_mm,
        height_mm: frame.height_mm,
        offset_x_mm: 0.0,
        offset_y_mm: 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(windows)]
    #[test]
    fn usbprint_labels_include_the_selected_model_and_verification() {
        let target = PrinterTarget::UsbPrint {
            instance_id: "printer-a".into(),
            model: "PT-P700",
            verified: true,
        };
        assert_eq!(target.label(), "PT-P700 (USBPRINT) printer-a");
        let target = PrinterTarget::UsbPrint {
            instance_id: "printer-b".into(),
            model: "PT-18R",
            verified: false,
        };
        assert_eq!(target.label(), "PT-18R (USBPRINT, experimental) printer-b");
    }

    #[test]
    fn new_sequence_in_a_v13_document_still_has_default_spacing() {
        let mut state = AppState {
            document_version: 13,
            ..Default::default()
        };
        state.add_text();
        let mut object = state.elements[0].as_object().unwrap().clone();
        object.layout.as_mut().unwrap().placement = ptouch_render::object_layout::Placement::Flow;
        state.apply_object_edit(0, object).unwrap();
        state.add_text();
        assert_eq!(state.elements[1].as_object().unwrap().frame.gap_mm, 3.0);
    }

    #[test]
    fn spacing_upgrade_also_prepares_other_implicit_sequences() {
        let mut state = AppState {
            document_version: 11,
            ..Default::default()
        };
        for i in 0..3 {
            let mut object = LabelObject::text(
                format!("P{i}"),
                TextBox {
                    x_mm: if i == 2 { 100.0 } else { 0.0 },
                    position: if i == 1 {
                        PositionMode::Relative
                    } else {
                        PositionMode::Absolute
                    },
                    gap_mm: if i == 1 { 2.8 } else { 0.0 },
                    ..Default::default()
                },
            );
            object.sequence = if i < 2 { Some(1) } else { None };
            object.content_box = Some(content_box_for_frame(&object.frame));
            object.layout = Some(ptouch_render::object_layout::LayoutOptions {
                placement: ptouch_render::object_layout::Placement::Flow,
                width: ptouch_render::object_layout::WidthSizing::Fixed,
                constrain: false,
                padding_mm: 0.0,
            });
            state.elements.push(LabelElement::Object(object));
        }
        state.document().to_toml_string().unwrap();
        let original = state.document();
        assert!(state.delete_element(0));
        assert_eq!(state.document_version, 13);
        let implicit = state.elements[1].as_object().unwrap();
        assert!(implicit.sequence.is_some());
        assert_eq!(implicit.frame.gap_mm, 3.0);
        let mut limited = AppState {
            document_version: 11,
            elements: original.elements,
            ..Default::default()
        };
        for element in &mut limited.elements {
            let object = element.as_object_mut().unwrap();
            if object.sequence.is_some() {
                object.sequence = Some(i64::MAX as u64);
            }
        }
        let before = limited.document();
        assert!(!limited.delete_element(0));
        assert_eq!(limited.document(), before);
        assert_eq!(limited.edit_revision, 0);
        // An explicit sequence mixed with legacy pixel elements requires the
        // existing conversion path, never the raw legacy list permutation.
        limited
            .elements
            .insert(1, LabelElement::Padding { pixels: 1 });
        let mixed = limited.document();
        assert!(!limited.reorder_object(0, 2));
        assert_eq!(limited.document(), mixed);
        assert_eq!(limited.edit_revision, 0);
    }

    #[test]
    fn explicit_absolute_and_relative_switches_split_and_join_the_same_members() {
        let mut state = AppState {
            elements: (0..3)
                .map(|i| {
                    LabelElement::Object(LabelObject::text(
                        "P",
                        TextBox {
                            position: if i == 0 {
                                PositionMode::Absolute
                            } else {
                                PositionMode::Relative
                            },
                            gap_mm: 3.0,
                            ..TextBox::default()
                        },
                    ))
                })
                .collect(),
            ..Default::default()
        };
        ptouch_render::sequence::materialize(&mut state.elements).unwrap();
        let positions: Vec<_> = (0..3).map(|i| state.element_rect_mm(i).unwrap()).collect();
        let mut object = state.elements[1].as_object().unwrap().clone();
        object.frame.position = PositionMode::Absolute;
        object.frame.x_mm = positions[1].0;
        state.apply_object_edit(1, object).unwrap();
        assert_eq!(state.flow_chain(0), Some(vec![0]));
        assert_eq!(state.flow_chain(1), Some(vec![1, 2]));
        let mut object = state.elements[1].as_object().unwrap().clone();
        object.frame.position = PositionMode::Relative;
        state.apply_object_edit(1, object).unwrap();
        assert_eq!(state.flow_chain(0), Some(vec![0, 1, 2]));
        for (i, position) in positions.iter().enumerate() {
            assert_eq!(state.element_rect_mm(i).unwrap(), *position);
        }
    }

    #[test]
    fn editing_an_old_free_anchor_unlinks_its_implicit_followers() {
        let mut state = AppState {
            elements: (0..3)
                .map(|i| {
                    LabelElement::Object(LabelObject::text(
                        "P",
                        TextBox {
                            position: if i == 0 {
                                PositionMode::Absolute
                            } else {
                                PositionMode::Relative
                            },
                            gap_mm: 3.0,
                            ..TextBox::default()
                        },
                    ))
                })
                .collect(),
            ..Default::default()
        };
        let object = state.elements[0].as_object_mut().unwrap();
        object.layout = Some(Default::default());
        object.content_box = Some(content_box_for_frame(&object.frame));
        let mut moved = object.clone();
        moved.frame.x_mm = 2.0;
        state.apply_object_edit(0, moved).unwrap();
        assert!(state.slot_followers(0).is_empty());
        assert_eq!(state.element_rect_mm(1).unwrap().0, 13.0);
        assert_eq!(state.element_rect_mm(2).unwrap().0, 26.0);
    }

    #[test]
    fn interleaved_free_rows_do_not_capture_add_duplicate_delete_or_layout_hints() {
        let mut state = AppState {
            elements: (0..4)
                .map(|i| {
                    LabelElement::Object(LabelObject::text(
                        format!("P{i}"),
                        TextBox {
                            position: if i == 0 || i == 3 {
                                PositionMode::Absolute
                            } else {
                                PositionMode::Relative
                            },
                            x_mm: if i == 3 { 90.0 } else { 5.0 },
                            gap_mm: 2.8,
                            ..TextBox::default()
                        },
                    ))
                })
                .collect(),
            ..Default::default()
        };
        assert!(state.reorder_object(3, 1));
        assert!(state.slot_followers(1).is_empty());
        assert_eq!(state.slot_related(2), vec![0, 3]);
        assert_eq!(state.element_rect_mm(2).unwrap().0, 17.8);
        let doc = state.document();
        assert!(state.duplicate_element(0));
        let copy = state.elements[1].as_object().unwrap();
        assert_eq!(copy.frame.gap_mm, 2.8);
        state.restore_document(doc.clone());
        assert!(state.delete_element(0));
        assert_eq!(state.element_rect_mm(1).unwrap().0, 5.0);
        assert_eq!(state.element_rect_mm(0).unwrap().0, 90.0);
        state.restore_document(doc.clone());
        assert!(state.delete_element(1));
        assert_eq!(state.element_rect_mm(1).unwrap().0, 17.8);
        state.restore_document(doc);
        state.selected_element = Some(1);
        state.add_text();
        assert_eq!(state.elements.len(), 5);
        assert!(state.elements[4].as_object().unwrap().sequence.is_none());
        assert_eq!(state.element_rect_mm(2).unwrap().0, 17.8);
        assert_eq!(state.element_rect_mm(3).unwrap().0, 30.6);
    }

    #[test]
    fn thin_rotated_lines_fit_exact_allocations_without_panicking() {
        use ptouch_render::object_layout::{LayoutOptions, Placement, WidthSizing};
        for angle in [0.0_f32, 90.0, 180.0, 270.0] {
            for flip_h in [false, true] {
                for flip_v in [false, true] {
                    let vertical = angle == 90.0 || angle == 270.0;
                    let mut line = LabelObject::text(
                        "",
                        TextBox {
                            width_mm: if vertical { 2.0 } else { 8.7 },
                            height_mm: 10.0,
                            ..TextBox::default()
                        },
                    );
                    line.content = ObjectContent::Line {
                        pattern: Default::default(),
                    };
                    line.content_box = Some(ContentBox {
                        width_mm: 8.7,
                        height_mm: 0.3,
                        offset_x_mm: 0.0,
                        offset_y_mm: 0.0,
                    });
                    line.layout = Some(LayoutOptions {
                        placement: Placement::Flow,
                        width: WidthSizing::Fixed,
                        constrain: true,
                        padding_mm: 0.0,
                    });
                    line.rotation = angle;
                    line.flip_h = flip_h;
                    line.flip_v = flip_v;
                    let state = AppState {
                        elements: vec![LabelElement::Object(line.clone())],
                        ..Default::default()
                    };
                    let mut candidate = line.clone();
                    candidate.frame.width_mm = if vertical { 0.3 } else { 8.7 };
                    candidate.frame.height_mm = if vertical { 8.7 } else { 0.3 };
                    state.constrain_transform(0, &line, &mut candidate).unwrap();
                    let mut doc = state.document();
                    doc.elements[0] = LabelElement::Object(candidate.clone());
                    ptouch_render::document::render_document(
                        &doc,
                        76,
                        180,
                        &mut TextRenderer::new(),
                    )
                    .unwrap();
                    candidate.frame.width_mm -= 0.001;
                    assert!(state.constrain_transform(0, &line, &mut candidate).is_err());
                    assert_eq!(state.elements[0].as_object().unwrap(), &line);
                }
            }
        }
    }

    #[test]
    fn free_positioning_detaches_followers_and_undo_restores_membership() {
        use ptouch_render::object_layout::{LayoutOptions, Placement, WidthSizing};
        for index in 0..3 {
            let mut state = AppState {
                elements: (0..3)
                    .map(|i| {
                        let mut object = LabelObject::text(
                            format!("P{i}"),
                            TextBox {
                                width_mm: 10.0,
                                height_mm: 8.0,
                                x_mm: 5.0,
                                gap_mm: 3.0,
                                position: if i == 0 {
                                    PositionMode::Absolute
                                } else {
                                    PositionMode::Relative
                                },
                                ..TextBox::default()
                            },
                        );
                        object.layout = Some(LayoutOptions {
                            placement: Placement::Flow,
                            width: WidthSizing::Fixed,
                            constrain: true,
                            padding_mm: 0.0,
                        });
                        object.content_box = Some(ContentBox {
                            width_mm: 8.0,
                            height_mm: 6.0,
                            offset_x_mm: 0.0,
                            offset_y_mm: 0.0,
                        });
                        LabelElement::Object(object)
                    })
                    .collect(),
                ..Default::default()
            };
            let before = state.document();
            let positions: Vec<_> = (0..3)
                .map(|i| state.element_rect_mm(i).unwrap().0)
                .collect();
            state
                .history
                .observe(before.clone(), Some(index), false, false, 0.0);
            let original = state.elements[index].as_object().unwrap().clone();
            let mut free = original.clone();
            free.frame.x_mm = positions[index];
            free.layout = Some(LayoutOptions::default());
            let mut resolved_before = original;
            resolved_before.frame.x_mm = positions[index];
            state
                .constrain_transform(index, &resolved_before, &mut free)
                .unwrap();
            state.apply_object_edit(index, free).unwrap();
            for (i, position) in positions.iter().enumerate() {
                if i != index {
                    assert_eq!(state.element_rect_mm(i).unwrap().0, *position);
                }
            }
            let mut moved = state.elements[index].as_object().unwrap().clone();
            moved.frame.x_mm += 2.0;
            state.apply_object_edit(index, moved).unwrap();
            for (i, position) in positions.iter().enumerate() {
                if i != index {
                    assert_eq!(state.element_rect_mm(i).unwrap().0, *position);
                }
            }
            state
                .history
                .observe(state.document(), Some(index), false, false, 1.0);
            state.history_step(false);
            assert_eq!(state.document(), before);
            state.history_step(true);
            assert!(
                state.elements[index]
                    .as_object()
                    .unwrap()
                    .sequence
                    .is_none()
            );
            let doc = state.document();
            assert_eq!(
                LabelDocument::from_toml_str(&doc.to_toml_string().unwrap()).unwrap(),
                doc
            );
        }
    }

    #[test]
    fn new_printed_lines_duplicate_with_their_pattern_and_mirrors() {
        let mut state = AppState::default();
        state.add_line();
        let line = state.elements[0].as_object_mut().unwrap();
        line.flip_h = true;
        line.flip_v = true;
        let ObjectContent::Line { pattern } = &mut line.content else {
            panic!("printed line")
        };
        pattern.kind = ptouch_render::stroke::PatternKind::Dashed;
        let original = line.clone();
        assert!(state.duplicate_selected());
        let copy = state.elements[1].as_object().unwrap();
        assert_eq!(copy.content, original.content);
        assert!(copy.flip_h && copy.flip_v);
        assert!(copy.frame.x_mm >= original.frame.x_mm + original.frame.width_mm);
        let document = state.document();
        assert_eq!(document.version, 9);
        let rendered =
            ptouch_render::document::render_document(&document, 76, 180, &mut TextRenderer::new())
                .unwrap();
        assert_eq!(rendered.bounds.len(), 2);
        assert!(rendered.bitmap.is_some());

        let mut legacy = AppState {
            document_version: 1,
            ..Default::default()
        };
        let before = legacy.document();
        legacy.add_line();
        assert_eq!(
            legacy.document(),
            before,
            "adding a line must not implicitly convert a legacy layout"
        );
    }

    #[test]
    fn selecting_and_hovering_targets_never_pin_or_change_the_saved_layout() {
        let mut state = AppState {
            document_version: 3,
            elements: vec![LabelElement::Object(LabelObject::text(
                "PORT1",
                TextBox::default(),
            ))],
            needs_rerender: false,
            ..AppState::default()
        };
        let before = state.document().to_toml_string().unwrap();
        for edit in [CanvasEditTarget::Content, CanvasEditTarget::Slot] {
            let target = CanvasTarget { element: 0, edit };
            state.select_canvas_target(Some(target));
            assert_eq!(state.selected_canvas_target(), Some(target));
            state.canvas_hover_target = Some(target);
            state.canvas_drag_target = Some(target);
            assert!(state.canvas_hint().unwrap().starts_with("Dragging"));
        }
        state.select_canvas_target(None);
        assert!(state.selected_canvas_target().is_none());
        state.select_canvas_target(Some(CanvasTarget {
            element: 99,
            edit: CanvasEditTarget::Slot,
        }));
        assert!(state.selected_canvas_target().is_none());
        assert_eq!(state.document().to_toml_string().unwrap(), before);
        assert_eq!(state.document_version, 3);
        assert!(!state.needs_rerender);
        assert!(state.elements[0].as_object().unwrap().content_box.is_none());
    }

    #[test]
    fn slot_relationships_stop_at_absolute_slots_and_exclude_the_target() {
        let mut state = AppState::default();
        for position in [
            PositionMode::Absolute,
            PositionMode::Relative,
            PositionMode::Relative,
            PositionMode::Absolute,
            PositionMode::Relative,
        ] {
            state.elements.push(LabelElement::Object(LabelObject::text(
                "",
                TextBox {
                    position,
                    ..TextBox::default()
                },
            )));
        }
        state.elements.push(LabelElement::CutMark);
        state.elements.push(LabelElement::Object(LabelObject::text(
            "",
            TextBox {
                position: PositionMode::Relative,
                ..TextBox::default()
            },
        )));
        assert_eq!(state.slot_followers(0), [1, 2]);
        assert_eq!(state.slot_related(0), [1, 2]);
        assert_eq!(state.slot_related(1), [0, 2]);
        assert_eq!(state.slot_related(2), [1]);
        assert_eq!(state.slot_related(3), [4]);
        assert_eq!(state.slot_related(4), [3]);
        assert_eq!(state.slot_related(6), [5]);
        assert!(state.slot_followers(4).is_empty());
        assert!(state.slot_followers(99).is_empty());
        assert!(state.slot_related(99).is_empty());
    }

    #[test]
    fn v2_text_slot_relationships_and_hints_preserve_the_original_format() {
        let boxed_text = |position| LabelElement::Text {
            content: "PORT".into(),
            font_size: None,
            align: TextAlign::Center,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            text_box: Some(TextBox {
                x_mm: 5.0,
                gap_mm: 3.0,
                position,
                ..TextBox::default()
            }),
        };
        let mut state = AppState {
            document_version: 2,
            elements: vec![
                boxed_text(PositionMode::Absolute),
                boxed_text(PositionMode::Relative),
                boxed_text(PositionMode::Relative),
                LabelElement::Padding { pixels: 20 },
                boxed_text(PositionMode::Relative),
                boxed_text(PositionMode::Absolute),
                boxed_text(PositionMode::Relative),
            ],
            needs_rerender: false,
            ..AppState::default()
        };
        let before = state.document().to_toml_string().unwrap();
        state.select_canvas_target(Some(CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Slot,
        }));
        assert_eq!(state.slot_followers(0), [1, 2]);
        assert_eq!(state.slot_related(0), [1, 2]);
        assert_eq!(state.slot_related(1), [0, 2]);
        assert_eq!(state.slot_related(2), [1]);
        assert!(state.slot_followers(2).is_empty());
        assert_eq!(state.slot_related(4), [3]);
        assert!(state.slot_followers(4).is_empty());
        assert_eq!(state.slot_related(5), [6]);
        assert!(state.canvas_hint().unwrap().contains("2 following objects"));
        assert_eq!(state.element_rect_mm(2), Some((31.0, 0.0, 10.0, 8.0)));
        assert_eq!(state.document().to_toml_string().unwrap(), before);
        assert_eq!(state.document().version, 2);
        assert_eq!(state.document_version, 2);
        assert!(!state.needs_rerender);
        assert!(
            state
                .elements
                .iter()
                .all(|element| element.as_object().is_none())
        );
    }

    #[test]
    fn canvas_hints_prioritize_drag_then_hover_then_selection_and_explain_effects() {
        let mut state = AppState {
            elements: vec![
                LabelElement::Object(LabelObject::text("A", TextBox::default())),
                LabelElement::Object(LabelObject::text(
                    "B",
                    TextBox {
                        position: PositionMode::Relative,
                        ..TextBox::default()
                    },
                )),
            ],
            status_message: "Render error: keep this visible".into(),
            ..AppState::default()
        };
        let selected = CanvasTarget {
            element: 1,
            edit: CanvasEditTarget::Slot,
        };
        let hovered = CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Content,
        };
        let dragged = CanvasTarget {
            element: 0,
            edit: CanvasEditTarget::Slot,
        };
        state.select_canvas_target(Some(selected));
        let hint = state.canvas_hint().unwrap();
        assert!(hint.starts_with("Selected object 2 · Layout:"));
        assert!(hint.contains("0 following objects"));
        assert!(hint.contains("Drag to reorder; use handles for size and gap."));
        state.canvas_hover_target = Some(hovered);
        let hint = state.canvas_hint().unwrap();
        assert!(hint.starts_with("Candidate object 1 · Content:"));
        assert!(hint.contains("Move, resize or rotate content"));
        assert!(hint.contains("Click to select."));
        state.canvas_drag_target = Some(dragged);
        let hint = state.canvas_hint().unwrap();
        assert!(hint.starts_with("Dragging object 1 · Layout:"));
        assert!(hint.contains("1 following object"));
        state.overall_flip_h = true;
        assert!(
            state
                .canvas_hint()
                .unwrap()
                .contains("Turn off label horizontal mirroring")
        );
        state.canvas_drag_target = None;
        state.canvas_hover_target = None;
        state.elements[0] = LabelElement::CutMark;
        assert!(state.canvas_hint().unwrap().contains("Legacy layout"));
        assert_eq!(state.status_message, "Render error: keep this visible");
    }

    #[test]
    fn duplicates_insert_into_relative_chains_without_moving_absolute_anchors() {
        let object = |x, position, gap| {
            LabelElement::Object(LabelObject::text(
                "PORT",
                TextBox {
                    x_mm: x,
                    position,
                    gap_mm: gap,
                    ..Default::default()
                },
            ))
        };
        let mut state = AppState {
            elements: vec![
                object(5.0, PositionMode::Absolute, 3.0),
                object(0.0, PositionMode::Relative, 2.8),
                object(100.0, PositionMode::Absolute, 3.0),
            ],
            selected_element: Some(0),
            canvas_edit_target: CanvasEditTarget::Slot,
            ..Default::default()
        };
        assert!(state.duplicate_selected());
        assert_eq!(state.selected_element, Some(1));
        assert_eq!(state.canvas_edit_target, CanvasEditTarget::Slot);
        for (i, x) in [5.0, 17.8, 30.6, 100.0].into_iter().enumerate() {
            assert!((state.element_rect_mm(i).unwrap().0 - x).abs() < 1e-10);
        }
        assert!(state.duplicate_element(2));
        assert!((state.element_rect_mm(3).unwrap().0 - 43.4).abs() < 1e-10);
        assert_eq!(state.element_rect_mm(4).unwrap().0, 100.0);
        assert!(!state.duplicate_element(999));
    }

    #[test]
    fn delete_then_duplicate_free_row_appends_without_overlaps_and_undoes() {
        use ptouch_render::object_layout::{LayoutOptions, WidthSizing};

        for version in [2, 6, 7] {
            let mut state = AppState {
                document_version: version,
                elements: (0..5)
                    .map(|i| {
                        let frame = TextBox {
                            x_mm: f64::from(i) * 17.5,
                            width_mm: 14.5,
                            height_mm: 10.0,
                            ..Default::default()
                        };
                        let content = format!("PORT {i}\nDEVICE {i}");
                        if version == 2 {
                            LabelElement::Text {
                                content,
                                font_size: None,
                                align: TextAlign::Center,
                                rotation: 0.0,
                                flip_h: false,
                                flip_v: false,
                                text_box: Some(frame),
                            }
                        } else {
                            let mut object = LabelObject::text(content, frame);
                            if version == 7 {
                                object.content_box = Some(content_box_for_frame(&object.frame));
                                object.layout = Some(LayoutOptions {
                                    width: WidthSizing::Fixed,
                                    ..Default::default()
                                });
                            }
                            LabelElement::Object(object)
                        }
                    })
                    .collect(),
                ..Default::default()
            };
            let initial = state.document();
            state
                .history
                .observe(initial.clone(), Some(0), false, false, 0.0);
            assert!(state.delete_element(0));
            let deleted = state.document();
            state
                .history
                .observe(deleted.clone(), Some(1), false, false, 1.0);

            assert!(state.duplicate_element(1));
            assert_eq!(state.selected_element, Some(4));
            assert_eq!(&state.elements[..4], deleted.elements.as_slice());
            assert_eq!(state.element_rect_mm(4).unwrap().0, 87.5);
            let mut expected_copy = deleted.elements[1].clone();
            match &mut expected_copy {
                LabelElement::Text { text_box, .. } => text_box.as_mut().unwrap().x_mm = 87.5,
                LabelElement::Object(object) => object.frame.x_mm = 87.5,
                _ => unreachable!(),
            }
            assert_eq!(state.elements[4], expected_copy);
            let duplicated = state.document();
            assert_eq!(duplicated.version, version);
            LabelDocument::from_toml_str(&duplicated.to_toml_string().unwrap()).unwrap();
            state
                .history
                .observe(duplicated.clone(), Some(4), false, false, 2.0);

            state.history_step(false);
            assert_eq!(state.document(), deleted);
            state.history_step(false);
            assert_eq!(state.document(), initial);
            state.history_step(true);
            state.history_step(true);
            assert_eq!(state.document(), duplicated);
            assert!(state.reorder_object(4, 1));
            assert_eq!(state.elements[1], expected_copy);
            assert_eq!(state.element_rect_mm(1).unwrap().0, 87.5);
        }
    }

    #[test]
    fn deleting_sequence_anchor_preserves_its_origin_and_next_row() {
        for version in [2, 6, 7] {
            for relative_anchor in [false, true] {
                let mut elements: Vec<_> = (0..5)
                    .map(|i| {
                        LabelElement::Object(LabelObject::text(
                            format!("PORT {i}"),
                            TextBox {
                                position: if i == 1 || i == 2 || i == 0 && relative_anchor {
                                    PositionMode::Relative
                                } else {
                                    PositionMode::Absolute
                                },
                                x_mm: if i == 0 {
                                    5.0
                                } else {
                                    100.0 + f64::from(i) * 20.0
                                },
                                gap_mm: if i == 0 { 5.0 } else { 2.8 },
                                ..Default::default()
                            },
                        ))
                    })
                    .collect();
                if version == 2 {
                    for element in &mut elements {
                        let object = element.as_object().unwrap();
                        *element = LabelElement::Text {
                            content: "PORT".into(),
                            font_size: None,
                            align: TextAlign::Center,
                            rotation: 0.0,
                            flip_h: false,
                            flip_v: false,
                            text_box: Some(object.frame.clone()),
                        };
                    }
                }
                let mut state = AppState {
                    document_version: version,
                    elements,
                    selected_element: Some(2),
                    ..Default::default()
                };
                let first_x = state.element_rect_mm(0).unwrap().0;
                let independent = state.elements[3..].to_vec();
                assert!(!state.delete_element(999));
                assert!(state.delete_element(0));
                assert_eq!(state.selected_element, Some(1));
                assert_eq!(state.element_rect_mm(0).unwrap().0, first_x);
                assert!((state.element_rect_mm(1).unwrap().0 - (first_x + 12.8)).abs() < 1e-9);
                assert_eq!(&state.elements[2..], independent.as_slice());
                assert_eq!(state.document().version, version);
            }
        }
    }

    #[test]
    fn deleting_sequence_after_an_independent_object_keeps_the_anchor() {
        let mut state = AppState {
            elements: vec![
                LabelElement::Object(LabelObject::text("FREE", TextBox::default())),
                LabelElement::Object(LabelObject::text(
                    "A",
                    TextBox {
                        x_mm: 100.0,
                        ..Default::default()
                    },
                )),
                LabelElement::Object(LabelObject::text(
                    "B",
                    TextBox {
                        position: PositionMode::Relative,
                        gap_mm: 2.8,
                        ..Default::default()
                    },
                )),
            ],
            ..Default::default()
        };
        assert!(state.delete_element(1));
        assert_eq!(state.element_rect_mm(1).unwrap().0, 100.0);
        assert!(state.duplicate_element(1));
        // The remaining v3 object is now independent and duplicates at the end.
        assert_eq!(state.element_rect_mm(2).unwrap().0, 113.0);
    }

    #[test]
    fn free_copy_does_not_reanchor_following_legacy_elements() {
        let mut state = AppState {
            document_version: 3,
            elements: vec![
                LabelElement::Object(LabelObject::text("A", TextBox::default())),
                LabelElement::Padding { pixels: 20 },
                LabelElement::Object(LabelObject::text(
                    "B",
                    TextBox {
                        x_mm: 50.0,
                        ..Default::default()
                    },
                )),
            ],
            ..Default::default()
        };
        let before = state.elements.clone();
        assert!(state.duplicate_element(0));
        assert_eq!(&state.elements[..3], before.as_slice());
        assert_eq!(state.selected_element, Some(3));
        assert_eq!(state.element_rect_mm(3).unwrap().0, 63.0);
    }

    #[test]
    fn duplicate_sequence_supports_legacy_boxes_and_free_anchors() {
        use ptouch_render::object_layout::{LayoutOptions, Placement};

        for version in [2, 7] {
            let mut elements = vec![
                LabelElement::Object(LabelObject::text(
                    "A",
                    TextBox {
                        x_mm: 5.0,
                        ..Default::default()
                    },
                )),
                LabelElement::Object(LabelObject::text(
                    "B",
                    TextBox {
                        position: PositionMode::Relative,
                        gap_mm: 2.8,
                        ..Default::default()
                    },
                )),
            ];
            if version == 2 {
                for element in &mut elements {
                    let object = element.as_object().unwrap();
                    let ObjectContent::Text { content, .. } = &object.content else {
                        unreachable!()
                    };
                    *element = LabelElement::Text {
                        content: content.clone(),
                        font_size: None,
                        align: TextAlign::Center,
                        rotation: 0.0,
                        flip_h: false,
                        flip_v: false,
                        text_box: Some(object.frame.clone()),
                    };
                }
            } else {
                let first = elements[0].as_object_mut().unwrap();
                first.content_box = Some(content_box_for_frame(&first.frame));
                first.layout = Some(LayoutOptions::default());
            }
            let mut state = AppState {
                document_version: version,
                elements,
                ..Default::default()
            };
            assert!(state.duplicate_element(0));
            for (i, x) in [5.0, 17.8, 30.6].into_iter().enumerate() {
                assert!((state.element_rect_mm(i).unwrap().0 - x).abs() < 1e-9);
            }
            if version == 7 {
                assert_eq!(
                    state.elements[1]
                        .as_object()
                        .unwrap()
                        .layout
                        .as_ref()
                        .unwrap()
                        .placement,
                    Placement::Flow
                );
            }
            let saved = state.document().to_toml_string().unwrap();
            assert_eq!(
                LabelDocument::from_toml_str(&saved).unwrap().version,
                version
            );
        }
    }

    #[test]
    fn duplicate_all_object_types_keeps_content_transforms_and_embedded_images() {
        let image = LabelObject::image_from_bytes(None, br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><rect width="8" height="8"/></svg>"#.to_vec(), TextBox::default());
        for content in [
            ObjectContent::Text {
                content: "{{port}}".into(),
                font_size: Some(9.0),
                line_spacing: ptouch_render::text::DEFAULT_LINE_SPACING,
                styles: vec![ptouch_render::styled_text::StyleSpan {
                    start: 0,
                    end: 1,
                    style: ptouch_render::styled_text::TextStyle {
                        font_size: Some(18.0),
                        bold: true,
                        ..Default::default()
                    },
                }],
                align: TextAlign::Right,
                vertical: true,
                effect: ptouch_render::text::TextEffect::Shadow,
            },
            image.content,
            ObjectContent::CutMark,
            ObjectContent::Padding,
        ] {
            let object = LabelObject {
                scene: None,
                sequence: None,
                border: None,
                layout: None,
                frame: TextBox {
                    x_mm: 5.0,
                    ..Default::default()
                },
                content_box: Some(ContentBox {
                    width_mm: 7.0,
                    height_mm: 3.0,
                    offset_x_mm: 0.8,
                    offset_y_mm: -0.2,
                }),
                rotation: 30.0,
                flip_h: true,
                flip_v: true,
                content,
            };
            let mut state = AppState {
                document_version: 4,
                elements: vec![LabelElement::Object(object.clone())],
                selected_element: Some(0),
                ..Default::default()
            };
            assert!(state.duplicate_selected());
            let saved = state.document().to_toml_string().unwrap();
            let restored = LabelDocument::from_toml_str(&saved).unwrap();
            let copy = restored.elements[1].as_object().unwrap();
            assert_eq!(copy.content_box, object.content_box);
            assert_eq!(
                (copy.rotation, copy.flip_h, copy.flip_v),
                (30.0, true, true)
            );
            assert_eq!(copy.frame.x_mm, 18.0);
            let mut normalized = restored.clone();
            normalized.elements[1].as_object_mut().unwrap().frame = object.frame.clone();
            let mut first = normalized.clone();
            first.elements.truncate(1);
            normalized.elements.remove(0);
            assert_eq!(
                normalized.to_toml_string().unwrap(),
                first.to_toml_string().unwrap()
            );
            if let ObjectContent::Image {
                bitmap, image_data, ..
            } = &copy.content
            {
                assert!(bitmap.is_some());
                assert!(!image_data.is_empty());
            }
        }
    }

    #[test]
    fn duplication_keeps_legacy_versions_and_does_not_pin_auto_fit_objects() {
        let legacy = LabelElement::Text {
            content: "PORT".into(),
            font_size: None,
            align: TextAlign::Center,
            rotation: 0.0,
            flip_h: false,
            flip_v: false,
            text_box: None,
        };
        let mut boxed = legacy.clone();
        if let LabelElement::Text { text_box, .. } = &mut boxed {
            *text_box = Some(TextBox {
                x_mm: 5.0,
                ..Default::default()
            });
        }
        for (version, elements) in [
            (
                1,
                vec![
                    legacy,
                    LabelElement::CutMark,
                    LabelElement::Padding { pixels: 20 },
                ],
            ),
            (2, vec![boxed]),
            (
                3,
                vec![LabelElement::Object(LabelObject::text(
                    "PORT",
                    TextBox::default(),
                ))],
            ),
        ] {
            for index in 0..elements.len() {
                let mut state = AppState {
                    document_version: version,
                    elements: elements.clone(),
                    selected_element: Some(index),
                    ..Default::default()
                };
                assert!(state.duplicate_selected());
                let restored =
                    LabelDocument::from_toml_str(&state.document().to_toml_string().unwrap())
                        .unwrap();
                assert_eq!(restored.version, version);
                assert_eq!(restored.elements.len(), elements.len() + 1);
                if let Some(object) = restored.elements[index + 1].as_object() {
                    assert!(object.content_box.is_none());
                }
            }
        }
    }

    #[test]
    fn line_spacing_upgrades_render_and_save_together_and_survives_duplication() {
        let mut state = AppState::default();
        let mut old = LabelObject::text("Label", TextBox::default());
        old.content_box = Some(content_box_for_frame(&old.frame));
        state.elements.push(LabelElement::Object(old));
        state.selected_element = Some(0);
        assert_eq!(state.document().version, 4);
        if let ObjectContent::Text { line_spacing, .. } =
            &mut state.elements[0].as_object_mut().unwrap().content
        {
            *line_spacing = 0.9;
        }
        assert_eq!(state.document().version, 5);
        assert!(state.duplicate_selected());
        let saved = state.document().to_toml_string().unwrap();
        let restored = LabelDocument::from_toml_str(&saved).unwrap();
        assert_eq!(restored.version, 5);
        for element in &restored.elements {
            assert!(
                matches!(element.as_object().unwrap().content, ObjectContent::Text { line_spacing, .. } if line_spacing == 0.9)
            );
        }
        for element in &mut state.elements {
            if let ObjectContent::Text { line_spacing, .. } =
                &mut element.as_object_mut().unwrap().content
            {
                *line_spacing = ptouch_render::text::DEFAULT_LINE_SPACING;
            }
        }
        assert_eq!(state.document().version, 4);
        assert!(
            !state
                .document()
                .to_toml_string()
                .unwrap()
                .contains("line_spacing")
        );
    }

    #[test]
    fn new_objects_have_independent_frames_after_the_furthest_right_edge() {
        let mut state = AppState::default();
        assert_eq!(state.document_version, DEFAULT_DOCUMENT_VERSION);
        state.add_text();
        state.add_text();
        let first = state.elements[0].as_object_mut().unwrap();
        first.frame.x_mm = 40.0;
        state.add_text();
        let width = state.elements[0].as_object().unwrap().frame.width_mm;
        for element in &state.elements {
            let object = element.as_object().unwrap();
            let content = object.content_box.as_ref().unwrap();
            assert!((content.height_mm / state.printable_height_mm() - 0.8).abs() < 1e-9);
            assert_eq!(object.frame.height_mm, content.height_mm);
            assert_eq!(object.frame.position, PositionMode::Absolute);
        }
        assert_eq!(state.element_rect_mm(1).unwrap().0, width + 3.0);
        assert_eq!(state.element_rect_mm(2).unwrap().0, 40.0 + width + 3.0);
        assert!(state.needs_rerender);
    }

    #[test]
    fn mixed_v3_documents_still_offer_explicit_conversion() {
        let mut state = AppState::default();
        state.add_text();
        state.elements.push(LabelElement::CutMark);
        assert!(!state.is_free_layout());
        state.convert_to_free_layout().unwrap();
        assert!(state.is_free_layout());
    }

    #[test]
    fn relative_frames_resolve_in_millimeters_without_preview_rounding() {
        let mut state = AppState::default();
        for _ in 0..300 {
            let frame = TextBox {
                position: PositionMode::Relative,
                gap_mm: 3.0,
                ..TextBox::default()
            };
            state
                .elements
                .push(LabelElement::Object(LabelObject::text("", frame)));
        }
        assert!(state.preview_bounds.is_empty());
        assert_eq!(state.element_rect_mm(299), Some((3890.0, 0.0, 10.0, 8.0)));
        assert_eq!(state.default_object_frame(10.0, 8.0).x_mm, 3903.0);
    }

    #[test]
    fn initial_image_frame_fits_tape_preserves_aspect_and_embeds_bytes() {
        use std::io::Cursor;
        let source = image::GrayImage::from_pixel(200, 100, image::Luma([0]));
        let mut bytes = Cursor::new(Vec::new());
        source
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let bytes = bytes.into_inner();
        let mut state = AppState::default();
        assert!(state.add_image_bytes(None, bytes.clone()));
        let object = state.elements[0].as_object().unwrap();
        let content = object.content_box.as_ref().unwrap();
        assert!((content.width_mm / content.height_mm - 2.0).abs() < 1e-9);
        assert!((object.frame.height_mm - state.printable_height_mm() * 0.8).abs() < 1e-9);
        let ObjectContent::Image {
            image_data, bitmap, ..
        } = &object.content
        else {
            panic!()
        };
        assert_eq!(*image_data, bytes);
        assert!(bitmap.is_some());
        let count = state.elements.len();
        assert!(!state.add_image_bytes(None, b"invalid image".to_vec()));
        assert_eq!(state.elements.len(), count);
    }

    #[test]
    fn every_new_object_fits_narrow_tape_height() {
        let mut state = AppState {
            tape_width_px: 32,
            tape_width_mm: 6,
            ..AppState::default()
        };
        state.add_text();
        state.add_cut_mark();
        for element in &state.elements {
            let object = element.as_object().unwrap();
            let frame = &object.frame;
            let content = object.content_box.as_ref().unwrap();
            assert!(content.height_mm <= frame.height_mm);
            assert!(frame.height_mm <= state.printable_height_mm());
            assert!(frame.y_mm + frame.height_mm <= state.printable_height_mm() + 1e-9);
        }
    }

    #[test]
    fn first_object_edit_pins_preview_geometry_without_changing_its_slot() {
        let slot = TextBox {
            x_mm: 5.0,
            ..TextBox::default()
        };
        let mut state = AppState {
            document_version: 3,
            elements: vec![LabelElement::Object(LabelObject::text(
                "PORT1",
                slot.clone(),
            ))],
            needs_rerender: false,
            ..AppState::default()
        };
        assert_eq!(state.canvas_edit_target, CanvasEditTarget::Content);
        assert_eq!(
            state.resolved_content_box(0),
            Some(content_box_for_frame(&slot))
        );
        let actual = ContentBox {
            width_mm: 8.7,
            height_mm: 3.9,
            offset_x_mm: -0.2,
            offset_y_mm: 0.1,
        };
        state.preview_content_bounds.push(ContentGeometry {
            element_index: 0,
            corners: [[0.0; 2]; 4],
            edit_box: actual.clone(),
        });
        assert_eq!(state.resolved_content_box(0), Some(actual.clone()));
        assert_eq!(state.document_version, 3);
        assert!(!state.needs_rerender);
        assert_eq!(state.pin_content_box(0), Some(actual.clone()));
        assert_eq!(state.document_version, 4);
        assert!(state.needs_rerender);
        assert_eq!(state.elements[0].as_object().unwrap().frame, slot);
        // Once manual, a stale preview must never replace the stored geometry.
        state.preview_content_bounds[0].edit_box.width_mm = 1.0;
        assert_eq!(state.resolved_content_box(0), Some(actual));
        assert!(state.resolved_content_box(1).is_none());
    }

    #[test]
    fn manual_geometry_upgrades_document_and_survives_save_without_moving_slot() {
        let mut state = AppState {
            document_version: 3,
            ..AppState::default()
        };
        let mut object = LabelObject::text("PORT1", TextBox::default());
        let content_box = ContentBox {
            width_mm: 12.3,
            height_mm: 4.5,
            offset_x_mm: -1.2,
            offset_y_mm: 0.7,
        };
        object.content_box = Some(content_box.clone());
        object.rotation = 45.0;
        state.elements.push(LabelElement::Object(object));
        let document = state.document();
        assert_eq!(document.version, 4);
        let reopened = LabelDocument::from_toml_str(&document.to_toml_string().unwrap()).unwrap();
        assert_eq!(reopened.version, 4);
        let object = reopened.elements[0].as_object().unwrap();
        assert_eq!(object.content_box, Some(content_box));
        assert_eq!(object.frame, TextBox::default());
        assert_eq!(object.rotation, 45.0);
    }

    #[test]
    fn explicit_legacy_conversion_does_not_enable_independent_object_sizing() {
        let mut state = AppState {
            document_version: 1,
            elements: vec![LabelElement::CutMark, LabelElement::Padding { pixels: 20 }],
            ..AppState::default()
        };
        state.convert_to_free_layout().unwrap();
        assert!(state.is_free_layout());
        assert!(
            state
                .elements
                .iter()
                .all(|element| element.as_object().unwrap().content_box.is_none())
        );
    }
    fn small_free(text: &str, x: f64, y: f64) -> LabelElement {
        let mut object = LabelObject::text(
            text,
            TextBox {
                width_mm: 4.0,
                height_mm: 2.0,
                x_mm: x,
                y_mm: y,
                ..Default::default()
            },
        );
        object.content_box = Some(ContentBox {
            width_mm: 4.0,
            height_mm: 2.0,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        });
        object.layout = Some(ptouch_render::object_layout::LayoutOptions {
            width: ptouch_render::object_layout::WidthSizing::Fixed,
            ..Default::default()
        });
        LabelElement::Object(object)
    }

    #[test]
    fn free_geometry_has_no_hidden_allocation_and_clamps_at_printable_edge() {
        let state = AppState {
            document_version: 7,
            elements: vec![small_free("A", 2.0, 1.0)],
            ..Default::default()
        };
        let before = state.elements[0].as_object().unwrap();
        let mut rotated = before.clone();
        rotated.rotation = 90.0;
        assert!(!state.constrain_transform(0, before, &mut rotated).unwrap());
        assert!((rotated.frame.width_mm - 2.0).abs() < 1e-9);
        assert!((rotated.frame.height_mm - 4.0).abs() < 1e-9);
        assert!((rotated.frame.x_mm - 3.0).abs() < 1e-9);
        assert!(rotated.frame.y_mm.abs() < 1e-9);
        let mut moved = before.clone();
        moved.content_box.as_mut().unwrap().offset_x_mm = -20.0;
        moved.content_box.as_mut().unwrap().offset_y_mm = -20.0;
        assert!(state.constrain_transform(0, before, &mut moved).unwrap());
        assert_eq!((moved.frame.x_mm, moved.frame.y_mm), (0.0, 0.0));
        assert_eq!(
            (
                moved.content_box.as_ref().unwrap().offset_x_mm,
                moved.content_box.as_ref().unwrap().offset_y_mm
            ),
            (0.0, 0.0)
        );
    }

    #[test]
    fn swapping_positions_and_template_content_are_distinct_operations() {
        let mut state = AppState {
            document_version: 7,
            elements: vec![small_free("A", 2.0, 1.0), small_free("B", 20.0, 2.0)],
            ..Default::default()
        };
        assert!(state.swap_positions(0, 1));
        assert_eq!(state.elements[0].as_object().unwrap().frame.x_mm, 20.0);
        assert!(
            matches!(&state.elements[0].as_object().unwrap().content,ObjectContent::Text{content,..} if content=="A")
        );
        let height = state.printable_height_mm();
        for element in &mut state.elements {
            AppState::use_flow_allocation(element.as_object_mut().unwrap(), height);
        }
        let frames: Vec<_> = state
            .elements
            .iter()
            .map(|e| e.as_object().unwrap().frame.clone())
            .collect();
        let border = ptouch_render::stroke::BorderStyle {
            padding_mm: 0.1,
            ..Default::default()
        };
        state.elements[0].as_object_mut().unwrap().border = Some(border.clone());
        assert!(!state.can_swap_positions(0, 1));
        assert!(state.swap_content(0, 1));
        assert!(state.elements[0].as_object().unwrap().border.is_none());
        assert_eq!(state.elements[1].as_object().unwrap().border, Some(border));
        assert_eq!(
            state
                .elements
                .iter()
                .map(|e| e.as_object().unwrap().frame.clone())
                .collect::<Vec<_>>(),
            frames
        );
        assert!(
            matches!(&state.elements[0].as_object().unwrap().content,ObjectContent::Text{content,..} if content=="B")
        );
    }
    #[test]
    fn scene_rectangles_ignore_attached_rows_even_before_preview_resolution() {
        use ptouch_render::scene::{self, Anchor};
        let mut host = small_free("host", 5.0, 1.0);
        let mut next = small_free("next", 0.0, 1.0);
        for element in [&mut host, &mut next] {
            let object = element.as_object_mut().unwrap();
            object.layout = None;
            object.frame.width_mm = 10.0;
        }
        next.as_object_mut().unwrap().frame.position = PositionMode::Relative;
        next.as_object_mut().unwrap().frame.gap_mm = 3.0;
        let mut state = AppState {
            document_version: 12,
            elements: vec![host, small_free("child", 500.0, 50.0), next],
            ..Default::default()
        };
        scene::enable(&mut state.elements).unwrap();
        state.elements[1]
            .as_object_mut()
            .unwrap()
            .scene
            .as_mut()
            .unwrap()
            .anchor = Some(Anchor {
            gap_center: None,
            target: 1,
            horizontal: 1.0,
            vertical: 0.0,
            offset_x_mm: -1.0,
            offset_y_mm: 0.0,
        });
        assert_eq!(state.element_rect_mm(2).unwrap().0, 18.0);
        assert_eq!(state.element_rect_mm(1).unwrap().0, 10.0);
        // Host-after-child order and stale raster/cache geometry are irrelevant.
        let child = state.elements.remove(1);
        state.elements.insert(0, child);
        assert_eq!(state.element_rect_mm(0).unwrap().0, 10.0);
        assert_eq!(state.element_rect_mm(2).unwrap().0, 18.0);
        assert!(state.element_rect_mm(99).is_none());
    }

    #[test]
    fn scene_position_swaps_validate_host_children_atomically_and_undo_together() {
        use ptouch_render::scene::{self, Anchor};
        let mut state = AppState {
            document_version: 12,
            elements: vec![
                small_free("host", 10.0, 1.0),
                small_free("other", 0.0, 1.0),
                small_free("child", 8.0, 1.0),
            ],
            selected_element: Some(0),
            edit_revision: 10,
            selection_revision: 7,
            editor_generation: 9,
            needs_rerender: false,
            ..Default::default()
        };
        scene::enable(&mut state.elements).unwrap();
        state.elements[2]
            .as_object_mut()
            .unwrap()
            .scene
            .as_mut()
            .unwrap()
            .anchor = Some(Anchor {
            gap_center: None,
            target: 1,
            horizontal: 0.0,
            vertical: 0.0,
            offset_x_mm: -2.0,
            offset_y_mm: 0.0,
        });
        let before = state.document();
        assert!(!state.can_swap_positions(0, 2));
        assert!(!state.can_swap_positions(1, 2));
        assert!(!state.swap_positions(0, 1));
        assert_eq!(state.document(), before);
        assert_eq!(state.selected_element, Some(0));
        assert_eq!(state.edit_revision, 10);
        assert_eq!(state.selection_revision, 7);
        assert_eq!(state.editor_generation, 9);
        assert!(!state.needs_rerender);

        state.elements[2]
            .as_object_mut()
            .unwrap()
            .scene
            .as_mut()
            .unwrap()
            .anchor
            .as_mut()
            .unwrap()
            .offset_x_mm = 1.0;
        let before = state.document();
        let metadata: Vec<_> = state
            .elements
            .iter()
            .map(|element| element.as_object().unwrap().scene.clone())
            .collect();
        state
            .history
            .observe(before.clone(), Some(0), false, false, 0.0);
        assert!(state.swap_positions(0, 1));
        let world = scene::world_frames(&state.elements).unwrap();
        assert_eq!(world[0].x_mm, 0.0);
        assert_eq!(world[1].x_mm, 10.0);
        assert_eq!(world[2].x_mm, 1.0);
        assert_eq!(
            state
                .elements
                .iter()
                .map(|element| element.as_object().unwrap().scene.clone())
                .collect::<Vec<_>>(),
            metadata
        );
        let after = state.document();
        state
            .history
            .observe(after.clone(), Some(0), false, false, 1.0);
        state.history_step(false);
        assert_eq!(state.document(), before);
        state.history_step(true);
        assert_eq!(state.document(), after);
    }

    #[test]
    fn scene_content_swaps_keep_alpha_caches_with_source_and_identity_with_allocation() {
        use ptouch_render::{
            object_layout::Placement,
            scene::{self, Anchor},
        };
        let mut state = AppState {
            document_version: 12,
            elements: vec![
                small_free("text", 2.0, 1.0),
                small_free("image", 12.0, 1.0),
                small_free("child", 2.0, 1.0),
            ],
            ..Default::default()
        };
        let image = state.elements[1].as_object_mut().unwrap();
        image.content = ObjectContent::Image {
            path: None,
            image_data: br#"<svg xmlns="http://www.w3.org/2000/svg" width="4" height="2"><rect width="2" height="2" fill="white"/><rect x="2" width="2" height="2" fill="black"/></svg>"#.to_vec(),
            bitmap: None,
            preserve_alpha: true,
            coverage: None,
            tone: Default::default(),
        };
        for element in &mut state.elements[..2] {
            element
                .as_object_mut()
                .unwrap()
                .layout
                .as_mut()
                .unwrap()
                .placement = Placement::Flow;
        }
        scene::enable(&mut state.elements).unwrap();
        state.elements[2]
            .as_object_mut()
            .unwrap()
            .scene
            .as_mut()
            .unwrap()
            .anchor = Some(Anchor {
            gap_center: None,
            target: 1,
            horizontal: 0.0,
            vertical: 0.0,
            offset_x_mm: 0.0,
            offset_y_mm: 0.0,
        });
        let mut decoded = state.document();
        decoded.decode_image_caches().unwrap();
        state.elements = decoded.elements;
        let image_content = state.elements[1].as_object().unwrap().content.clone();
        assert!(matches!(
            &image_content,
            ObjectContent::Image {
                preserve_alpha: true,
                bitmap: Some(_),
                coverage: Some(_),
                ..
            }
        ));
        let metadata: Vec<_> = state
            .elements
            .iter()
            .map(|element| element.as_object().unwrap().scene.clone())
            .collect();
        let positions = scene::world_frames(&state.elements).unwrap();
        assert!(state.swap_content(0, 1));
        assert_eq!(
            state.elements[0].as_object().unwrap().content,
            image_content
        );
        assert!(matches!(&state.elements[1].as_object().unwrap().content,
            ObjectContent::Text { content, .. } if content == "text"));
        assert_eq!(scene::world_frames(&state.elements).unwrap(), positions);
        assert_eq!(
            state
                .elements
                .iter()
                .map(|element| element.as_object().unwrap().scene.clone())
                .collect::<Vec<_>>(),
            metadata
        );
    }

    #[test]
    fn rejected_scene_content_swap_keeps_complete_document_and_ui_revisions() {
        use ptouch_render::{object_layout::Placement, scene};
        let mut state = AppState {
            document_version: 12,
            elements: vec![
                small_free("tight", 0.0, 1.0),
                small_free("overflow", 12.0, 1.0),
            ],
            selected_element: Some(1),
            edit_revision: 4,
            selection_revision: 5,
            editor_generation: 6,
            needs_rerender: false,
            ..Default::default()
        };
        for element in &mut state.elements {
            let object = element.as_object_mut().unwrap();
            object.layout.as_mut().unwrap().placement = Placement::Flow;
            object.frame.width_mm = 8.0;
            object.frame.height_mm = 8.0;
        }
        let overflow = state.elements[1].as_object_mut().unwrap();
        overflow.layout.as_mut().unwrap().constrain = false;
        overflow.content_box.as_mut().unwrap().width_mm = 6.0;
        overflow.content_box.as_mut().unwrap().height_mm = 6.0;
        overflow.rotation = 45.0;
        scene::enable(&mut state.elements).unwrap();
        let before = state.document();
        assert!(!state.swap_content(0, 1));
        assert_eq!(state.document(), before);
        assert_eq!(state.selected_element, Some(1));
        assert_eq!(state.edit_revision, 4);
        assert_eq!(state.selection_revision, 5);
        assert_eq!(state.editor_generation, 6);
        assert!(!state.needs_rerender);
    }
}
