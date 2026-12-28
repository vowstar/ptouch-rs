// SPDX-License-Identifier: MIT
// SPDX-FileCopyrightText: 2026 Huang Rui <vowstar@gmail.com>

//! Command-line tool for Brother P-Touch label printers.
//!
//! Supports printing text labels, images, or combinations of both.
//! Can also export labels to image files (PNG, JPEG, BMP, etc.) for preview.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Read};
use std::net::IpAddr;
use std::path::Path;
use std::process;

use clap::parser::ValueSource;
use clap::{ArgMatches, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use log::debug;
use ptouch_core::network::{NetworkJob, NetworkPrinter};

#[cfg(any(target_os = "linux", target_os = "macos"))]
use ptouch_core::BluetoothDevice;
use ptouch_core::device::{self, DeviceFlags, DeviceInfo};
use ptouch_core::error::PtouchError;
use ptouch_core::protocol::PrintQuality;
use ptouch_core::tape;
use ptouch_core::transport::{PtouchDevice, UsbLocation};
use ptouch_core::{PrinterInfo, PrinterStatus};

use ptouch_render::bitmap::LabelBitmap;
use ptouch_render::document::{self, LabelDocument};
use ptouch_render::image_loader;
use ptouch_render::output_range::{OutputRange, apply_output_range};
use ptouch_render::raster;
use ptouch_render::studio_project::{Page, parse_studio_project};
use ptouch_render::text::{TextAlign, TextRenderer};

mod launch_help;

// ---------------------------------------------------------------------------
// CLI argument definitions
// ---------------------------------------------------------------------------

#[derive(Parser)]
#[command(name = "ptouch", version, about = "Brother P-Touch command-line tool", after_help = launch_help::HELP)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
// Print carries many options; it is constructed once at startup, so the size
// difference between subcommands does not matter here.
#[allow(clippy::large_enum_variant)]
enum Commands {
    /// Print labels with text, images, or both
    Print(PrintArgs),
    /// Import a Brother P-touch Editor (.lbx) file into a native .ptl layout
    Import(ImportArgs),
    /// Show printer and tape information
    Info(InfoArgs),
    /// List supported printer models
    List,
    /// Diagnose USB discovery, architecture, and Windows driver bindings
    Doctor {
        /// Emit a versioned JSON report
        #[arg(long)]
        json: bool,
        /// Also test open/claim/release without detaching drivers or sending commands
        #[arg(long)]
        probe: bool,
    },
    /// List supported paired printers on Linux or all paired devices on macOS
    BluetoothList,
    /// Show how to open the label editor
    Gui,
}

#[derive(clap::Args, Clone)]
struct PrintArgs {
    /// Select a USB bus/address from `ptouch doctor` (changes on reconnect)
    #[arg(long, value_name = "BUS:ADDRESS", conflicts_with = "bluetooth")]
    usb: Option<UsbLocation>,

    /// Select a Windows P-touch USBPRINT instance ID from `ptouch doctor`
    #[arg(long, value_name = "INSTANCE_ID", conflicts_with_all = ["bluetooth", "usb"])]
    usbprint: Option<String>,

    /// Print to a paired PT-P710BT, PT-D610BT or PT-E560BT on Linux, or PT-P300BT on macOS
    #[arg(long, value_name = "ADDRESS")]
    bluetooth: Option<String>,

    /// Send a job to a PT-P900W over Wi-Fi (experimental). Check with ptouch info --network IP first
    #[arg(long, value_name = "IP", conflicts_with_all = ["usb", "usbprint", "bluetooth", "media_width", "tape_width", "output", "csv", "list_vars", "precut"])]
    network: Option<IpAddr>,

    /// Text lines to print (each argument = one line, max 4)
    #[arg(value_name = "TEXT")]
    text: Vec<String>,

    /// Print a saved layout file (.ptl) or Brother P-touch (.lbx) file.
    /// The layout is authoritative; ad-hoc content flags (text, --image,
    /// --font, --size, --align, --margin, --cut, --pad) are ignored with a warning.
    #[arg(short = 'l', long, value_name = "FILE")]
    layout: Option<String>,

    /// Choose a project label by number (1-based). Defaults to the saved selection.
    #[arg(long, requires = "layout", value_name = "NUMBER")]
    track: Option<usize>,

    /// Set a layout placeholder value (repeatable): --set name=Alice
    #[arg(long = "set", value_name = "KEY=VALUE")]
    set: Vec<String>,

    /// Print one label per CSV row ('-' for stdin). Headers name the placeholders.
    /// USB and Linux Bluetooth printers finish after the last copy unless --chain is set.
    /// With --output, include '{n}' for the row number.
    #[arg(long, value_name = "FILE")]
    csv: Option<String>,

    /// List the placeholders a layout declares, then exit
    #[arg(long)]
    list_vars: bool,

    /// Render placeholders with no value as blank instead of erroring
    #[arg(long)]
    allow_missing: bool,

    /// Print one uncorrected 75 mm calibration strip. Use top and bottom separately.
    #[arg(long, value_enum, conflicts_with_all = ["layout", "text", "image", "range", "flip_h", "flip_v", "calibration", "offset_mm", "chain", "cut", "pad", "copies"])]
    vernier: Option<StripArg>,

    /// Print an image file
    #[arg(short = 'i', long)]
    image: Option<String>,

    /// Binarization mode for images
    #[arg(long, value_enum, default_value = "auto")]
    binarize: BinarizeArg,

    /// Export to PNG file instead of printing
    #[arg(short = 'o', long)]
    output: Option<String>,

    /// Print or export a ruler interval in millimeters after all label mirrors
    #[arg(long, num_args = 2, value_names = ["START_MM", "END_MM"], allow_hyphen_values = true)]
    range: Option<Vec<f64>>,

    /// Font name
    #[arg(short = 'f', long, default_value = "DejaVuSans")]
    font: String,

    /// Font size in points (auto-detected if not set)
    #[arg(short = 's', long)]
    size: Option<f32>,

    /// Font top/bottom margin in pixels
    #[arg(short = 'm', long, default_value = "0")]
    margin: u32,

    /// Text alignment
    #[arg(short = 'a', long, value_enum, default_value = "left")]
    align: AlignArg,

    /// Force tape width in pixels (use with -o for image export without printer)
    #[arg(short = 'w', long)]
    tape_width: Option<u32>,

    /// Installed TZe width in mm when PT-E550W cannot report it (3.5, 6, 9, 12, 18, 24)
    #[arg(long, value_name = "MM", value_parser = parse_media_width,
        conflicts_with_all = ["output", "tape_width", "bluetooth"])]
    media_width: Option<u8>,

    /// Add a cut mark
    #[arg(short = 'c', long)]
    cut: bool,

    /// Add padding in pixels
    #[arg(short = 'p', long)]
    pad: Option<u32>,

    /// Mirror the whole label left-right (horizontal). With --layout, the
    /// layout's saved flip wins and this is ignored with a warning.
    #[arg(long)]
    flip_h: bool,

    /// Mirror the whole label top-bottom (vertical). With --layout, the
    /// layout's saved flip wins and this is ignored with a warning.
    #[arg(long)]
    flip_v: bool,

    /// Skip final feed and cut. On Wi-Fi, keep copies on one strip (add --half-cut for peelable labels)
    #[arg(long)]
    chain: bool,

    /// Shift the whole label along the tape; negative removes blank space only
    #[arg(long, allow_hyphen_values = true, conflicts_with = "calibration")]
    offset_mm: Option<f64>,

    /// Apply a saved printer calibration profile (.toml), including to exports
    #[arg(long, value_name = "FILE")]
    calibration: Option<String>,

    /// Request a cut before each label, even on USB models with unverified precut support
    #[arg(long)]
    precut: bool,

    /// Half-cut between labels (keep backing intact) on PT-P900W Wi-Fi and
    /// TZe page-settings printers (PT-E560BT / PT-P710BT / PT-E550W class).
    /// Unavailable on fabric iron-on, heat shrink, and non-laminated tapes.
    #[arg(long)]
    half_cut: bool,

    /// Disable cutting on supported USB or Bluetooth printers for tapes that need scissors
    #[arg(long, conflicts_with_all = ["network", "precut", "half_cut"])]
    special_tape: bool,

    /// Print quality (high and draft need a printer with quality modes)
    #[arg(long, value_enum, default_value = "standard")]
    quality: QualityArg,

    /// Number of copies (1 to 100 on PT-P900W Wi-Fi)
    #[arg(long, default_value = "1")]
    copies: u32,

    /// Maximum seconds to send one label and wait for the printer
    #[arg(long = "job-timeout", alias = "timeout", default_value = "600", value_parser = clap::value_parser!(u32).range(1..))]
    timeout: u32,

    /// Enable debug output
    #[arg(long)]
    debug: bool,
}

#[derive(clap::Args, Clone)]
struct ImportArgs {
    /// Input Brother P-touch Editor .lbx file
    #[arg(value_name = "INPUT")]
    input: String,

    /// Output .ptl path (defaults to <input-stem>.ptl; use '-' for stdout)
    #[arg(short = 'o', long, value_name = "FILE")]
    output: Option<String>,

    /// Sheet name to import when the .lbx contains multiple sheets
    #[arg(long, value_name = "NAME")]
    sheet: Option<String>,
}

#[derive(clap::Args)]
struct InfoArgs {
    /// Select a USB bus/address from `ptouch doctor` (changes on reconnect)
    #[arg(long, value_name = "BUS:ADDRESS", conflicts_with = "bluetooth")]
    usb: Option<UsbLocation>,

    /// Select a Windows P-touch USBPRINT instance ID from `ptouch doctor`
    #[arg(long, value_name = "INSTANCE_ID", conflicts_with_all = ["bluetooth", "usb"])]
    usbprint: Option<String>,

    /// Read status from a paired PT-P710BT, PT-D610BT or PT-E560BT on Linux, or PT-P300BT on macOS
    #[arg(long, value_name = "ADDRESS")]
    bluetooth: Option<String>,

    /// Check a PT-P900W over Wi-Fi without printing (experimental, requires SNMP)
    #[arg(long, value_name = "IP", conflicts_with_all = ["usb", "usbprint", "bluetooth"])]
    network: Option<IpAddr>,

    /// Show raw status codes, phase and printer capabilities
    #[arg(long)]
    debug: bool,

    /// Network status timeout in seconds
    #[arg(long, default_value = "3", value_parser = clap::value_parser!(u32).range(1..))]
    timeout: u32,
}

fn parse_media_width(value: &str) -> Result<u8, String> {
    match value {
        "3.5" | "4" => Ok(4),
        "6" => Ok(6),
        "9" => Ok(9),
        "12" => Ok(12),
        "18" => Ok(18),
        "24" => Ok(24),
        _ => Err("select a TZe width: 3.5, 6, 9, 12, 18 or 24 mm".into()),
    }
}

fn validate_selected_media(
    width: Option<u8>,
    status: Option<&PrinterStatus>,
) -> Result<(), PtouchError> {
    if let (Some(selected), Some(status)) = (width, status)
        && status.media_width > 0
        && selected != status.media_width
    {
        return Err(PtouchError::StatusError(format!(
            "Selected TZe width is {selected} mm, but the printer reports {} mm",
            status.media_width
        )));
    }
    Ok(())
}

fn usb_precut_warning(args: &PrintArgs, device: &DeviceInfo) -> Option<String> {
    if !args.precut || args.output.is_some() {
        return None;
    }
    // Some manual-cutter profiles also set HAS_PRECUT for the mode command.
    let model = device.name;
    match model {
        "PT-E310BT" if args.is_finite_batch() => {
            Some("Use the PT-E310BT manual cutter at each prompt to continue printing.".into())
        }
        "PT-1230PC" | "PT-D410" | "PT-D450" | "PT-D460BT" | "PT-E310BT" => Some(format!(
            "The {model} has a manual cutter. Cut the tape by hand after printing."
        )),
        _ if !device.flags.contains(DeviceFlags::HAS_PRECUT) => {
            Some(format!("Precut support is unverified on the {model}."))
        }
        _ => None,
    }
}

/// The printer selected by the CLI. USB remains the default target.
enum CliDevice {
    Network(NetworkPrinter, std::time::Duration),
    Usb(PtouchDevice),
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    Bluetooth(BluetoothDevice),
}

impl CliDevice {
    fn open(
        network: Option<IpAddr>,
        timeout: u32,
        bluetooth: Option<&str>,
        usb: Option<UsbLocation>,
        usbprint: Option<&str>,
    ) -> Result<Self, PtouchError> {
        if let Some(ip) = network {
            let timeout = std::time::Duration::from_secs(u64::from(timeout));
            return NetworkPrinter::probe(ip, timeout).map(|device| Self::Network(device, timeout));
        }
        if let Some(id) = usbprint {
            #[cfg(windows)]
            {
                return PtouchDevice::open_usbprint(id).map(Self::Usb);
            }
            #[cfg(not(windows))]
            {
                let _ = id;
                return Err(PtouchError::UnsupportedOperation(
                    "--usbprint is available on Windows only",
                ));
            }
        }
        if let Some(address) = bluetooth {
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            {
                return BluetoothDevice::open(address).map(Self::Bluetooth);
            }
            #[cfg(not(any(target_os = "linux", target_os = "macos")))]
            {
                let _ = address;
                return Err(PtouchError::UnsupportedOperation(
                    "--bluetooth requires Linux or macOS",
                ));
            }
        }
        usb.map_or_else(PtouchDevice::open_first, PtouchDevice::open_at)
            .map(Self::Usb)
    }

    fn prepare_print(
        &mut self,
        manual_width: Option<u8>,
        args: &PrintArgs,
    ) -> Result<(), PtouchError> {
        let timeout = std::time::Duration::from_secs(u64::from(args.timeout));
        match self {
            Self::Network(device, job_timeout) => {
                *job_timeout = timeout;
                device.check_ready()
            }
            Self::Usb(device) => {
                device.set_job_timeout(timeout)?;
                device.prepare_print(manual_width)?;
                if let Some(message) = usb_precut_warning(args, device.device_info()) {
                    eprintln!("WARN: {message}");
                }
                Ok(())
            }
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => {
                validate_bluetooth_print_options(
                    args,
                    device.supports_chain(),
                    device.supports_precut(),
                    device.flags().contains(DeviceFlags::HOST_CUT_MODE),
                )?;
                device.set_job_timeout(timeout)?;
                device.init()
            }
        }
    }

    fn query_info(&mut self) -> Result<PrinterInfo, PtouchError> {
        match self {
            Self::Network(device, _) => Ok(device.info().clone()),
            Self::Usb(device) => device.query_info(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.query_info(),
        }
    }

    fn status(&self) -> Option<&PrinterStatus> {
        match self {
            Self::Network(device, _) => device.info().status.as_ref(),
            Self::Usb(device) => device.status(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.status(),
        }
    }

    fn tape_width_px(&self) -> Option<u16> {
        match self {
            Self::Network(device, _) => device.info().tape_width_px,
            Self::Usb(device) => device.tape_width_px(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.tape_width_px(),
        }
    }

    fn dpi(&self) -> u16 {
        match self {
            Self::Network(device, _) => device.info().dpi,
            Self::Usb(device) => device.device_info().dpi,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.dpi(),
        }
    }

    fn raster_width_px(&self) -> u16 {
        match self {
            Self::Network(device, _) => device.info().raster_width_px,
            Self::Usb(device) => device.max_px(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.raster_width_px(),
        }
    }

    fn close(self) -> Result<(), PtouchError> {
        match self {
            Self::Network(..) => Ok(()),
            Self::Usb(device) => device.close(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.close(),
        }
    }
}

impl PrintArgs {
    fn is_finite_batch(&self) -> bool {
        !self.chain && (self.csv.is_some() || self.copies > 1)
    }

    fn network_job(&self) -> NetworkJob {
        NetworkJob {
            copies: self.copies,
            half_cut: self.half_cut,
            chain: self.chain,
        }
    }
}

/// Operations used by label output, separate from discovery and connection setup.
trait PrintDevice {
    fn feed_dpi(&self, args: &PrintArgs) -> u16;
    fn supports_chain(&self) -> bool;
    fn print_raster(
        &mut self,
        lines: &[Vec<u8>],
        chain_print: bool,
        args: &PrintArgs,
    ) -> Result<(), PtouchError>;
}

impl PrintDevice for CliDevice {
    fn feed_dpi(&self, args: &PrintArgs) -> u16 {
        let flags = match self {
            Self::Network(..) => DeviceFlags::empty(),
            Self::Usb(device) => device.device_info().flags,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.flags(),
        };
        if args.quality == QualityArg::High && flags.contains(DeviceFlags::HOST_CUT_MODE) {
            360
        } else {
            self.dpi()
        }
    }

    fn supports_chain(&self) -> bool {
        match self {
            Self::Network(..) => true,
            Self::Usb(_) => true,
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.supports_chain(),
        }
    }

    fn print_raster(
        &mut self,
        lines: &[Vec<u8>],
        chain_print: bool,
        args: &PrintArgs,
    ) -> Result<(), PtouchError> {
        let quality = args.quality.to_print_quality();
        let precut = args.precut;
        let half_cut = args.half_cut;
        let special_tape = args.special_tape;
        let opts = ptouch_core::protocol::JobOptions {
            chain_print,
            precut,
            half_cut,
            special_tape,
            quality,
            ..Default::default()
        };
        match self {
            Self::Network(device, timeout) => device.send_job(lines, args.network_job(), *timeout),
            Self::Usb(device) if precut && !half_cut => {
                if args.is_finite_batch() {
                    device.print_batch_page_with_precut(lines, chain_print, quality)
                } else {
                    device.print_raster_with_precut(lines, chain_print, quality)
                }
            }
            Self::Usb(device) => device.print_raster_job(lines, opts),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            Self::Bluetooth(device) => device.print_raster_job(lines, None, opts),
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum AlignArg {
    Left,
    Center,
    Right,
}

impl AlignArg {
    fn to_text_align(self) -> TextAlign {
        match self {
            AlignArg::Left => TextAlign::Left,
            AlignArg::Center => TextAlign::Center,
            AlignArg::Right => TextAlign::Right,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
enum QualityArg {
    Standard,
    High,
    Draft,
}

impl QualityArg {
    fn to_print_quality(self) -> PrintQuality {
        match self {
            QualityArg::Standard => PrintQuality::Standard,
            QualityArg::High => PrintQuality::HighRes,
            QualityArg::Draft => PrintQuality::Draft,
        }
    }
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum StripArg {
    Top,
    Bottom,
}

#[derive(ValueEnum, Clone, Copy, Debug)]
enum BinarizeArg {
    Auto,
    Threshold,
    Dither,
    Atkinson,
    Bayer,
    Halftone,
    Hybrid,
}

impl BinarizeArg {
    fn to_binarize_mode(self) -> image_loader::BinarizeMode {
        match self {
            BinarizeArg::Auto => image_loader::BinarizeMode::Auto,
            BinarizeArg::Threshold => image_loader::BinarizeMode::Threshold,
            BinarizeArg::Dither => image_loader::BinarizeMode::Dither,
            BinarizeArg::Atkinson => image_loader::BinarizeMode::Atkinson,
            BinarizeArg::Bayer => image_loader::BinarizeMode::Bayer,
            BinarizeArg::Halftone => image_loader::BinarizeMode::Halftone,
            BinarizeArg::Hybrid => image_loader::BinarizeMode::Hybrid,
        }
    }
}

// ---------------------------------------------------------------------------
// Main entry point
// ---------------------------------------------------------------------------

fn main() {
    #[cfg(windows)]
    {
        if let Some(code) = ptouch_core::usbprint::run_worker_from_args() {
            process::exit(code);
        }
        if let Err(error) = std::env::current_exe()
            .map_err(|e| e.to_string())
            .and_then(|path| {
                ptouch_core::usbprint::configure_worker(path).map_err(|e| e.to_string())
            })
        {
            eprintln!("Cannot configure USBPRINT: {error}");
            process::exit(1);
        }
    }
    let matches = Cli::command().get_matches();
    let cli = match Cli::from_arg_matches(&matches) {
        Ok(cli) => cli,
        Err(e) => e.exit(),
    };

    match cli.command {
        Commands::List => execute_list(),
        Commands::Doctor { json, probe } => {
            let report = ptouch_core::diagnostics::doctor(probe);
            if json {
                match serde_json::to_string_pretty(&report) {
                    Ok(json) => println!("{json}"),
                    Err(error) => {
                        eprintln!("Cannot serialize diagnostic report: {error}");
                        process::exit(1);
                    }
                }
            } else {
                println!(
                    "P-Touch {} | {} | executable {} | native {} | libusb {}",
                    report.version,
                    report.os,
                    report.process_arch,
                    report.native_arch.as_deref().unwrap_or("unknown"),
                    report.libusb_version
                );
                for device in &report.devices {
                    println!(
                        "USB {} {}:{} {}",
                        device.location,
                        device.vid,
                        device.pid,
                        device.model.unwrap_or("Unknown Brother model")
                    );
                    if let Some(error) = &device.configuration_error {
                        println!("  Configuration: {error}");
                    }
                    println!("  Open: {} {}", device.open.status, device.open.detail);
                    println!("  Claim: {} {}", device.claim.status, device.claim.detail);
                }
                for binding in &report.windows_bindings {
                    println!(
                        "PnP {} | driver {}",
                        binding.instance_id,
                        binding.service.as_deref().unwrap_or("unknown")
                    );
                }
                for printer in &report.usbprint_devices {
                    let availability = if printer.verified {
                        ""
                    } else {
                        " (experimental)"
                    };
                    println!(
                        "USBPRINT {}{availability} | {}",
                        printer.model, printer.instance_id
                    );
                    println!("  Open: {} {}", printer.open.status, printer.open.detail);
                    println!("  Select with --usbprint '{}'", printer.instance_id);
                }
                for error in &report.errors {
                    println!("Discovery error: {error}");
                }
                if report.devices.is_empty() && report.windows_bindings.is_empty() {
                    println!("No Brother USB devices detected.");
                }
                println!(
                    "No printer commands sent. Use --json for the full report; --probe also tests open/claim/release."
                );
            }
        }
        Commands::BluetoothList => {
            if let Err(e) = execute_bluetooth_list() {
                eprintln!("Error: {}", e);
                process::exit(1);
            }
        }
        Commands::Gui => execute_gui(),
        Commands::Import(args) => {
            if let Err(e) = execute_import(&args) {
                eprintln!("Error: {}", e);
                process::exit(1);
            }
        }
        Commands::Info(args) => {
            init_logging(args.debug);
            if let Err(e) = execute_info(&args) {
                eprintln!("Error: {}", e);
                process::exit(1);
            }
        }
        Commands::Print(args) => {
            init_logging(args.debug);
            // When a layout drives the label, ad-hoc content flags do not
            // apply; collect the ones the user typed so we can warn.
            let ignored = if args.layout.is_some() {
                ignored_content_flags(&matches)
            } else {
                Vec::new()
            };
            if let Err(e) = execute_print(&args, &ignored) {
                eprintln!("Error: {}", e);
                process::exit(1);
            }
        }
    }
}

/// Ad-hoc content flags overridden when `--layout` is set. Keep in sync with
/// `PrintArgs`; the `content_flag_ids_resolve` test guards against renames.
const CONTENT_FLAG_IDS: &[&str] = &[
    "text", "image", "font", "size", "align", "margin", "cut", "pad", "flip_h", "flip_v",
];

/// Return the display names of content flags the user explicitly passed on the
/// command line (defaults do not count), for the warn-and-ignore message.
fn ignored_content_flags(matches: &ArgMatches) -> Vec<String> {
    let Some(sub) = matches.subcommand_matches("print") else {
        return Vec::new();
    };
    CONTENT_FLAG_IDS
        .iter()
        .filter(|id| sub.value_source(id) == Some(ValueSource::CommandLine))
        .map(|id| {
            if *id == "text" {
                "TEXT".to_string()
            } else {
                // clap derives long flags with hyphens (flip_h -> --flip-h).
                format!("--{}", id.replace('_', "-"))
            }
        })
        .collect()
}

/// Parse `--set KEY=VALUE` arguments into a map. Errors on an entry with no `=`.
fn parse_set_args(set: &[String]) -> Result<BTreeMap<String, String>, Box<dyn std::error::Error>> {
    let mut values = BTreeMap::new();
    for entry in set {
        let (key, value) = entry
            .split_once('=')
            .ok_or_else(|| format!("invalid --set '{}' (expected KEY=VALUE)", entry))?;
        values.insert(key.to_string(), value.to_string());
    }
    Ok(values)
}

/// Check provided values against the placeholders a layout declares.
///
/// Warns once about values that the layout does not use, and (unless
/// `allow_missing`) errors when a declared placeholder has no value.
fn validate_vars(
    declared: &[String],
    provided: &BTreeSet<String>,
    allow_missing: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let declared_set: BTreeSet<&String> = declared.iter().collect();

    let unused: Vec<&String> = provided
        .iter()
        .filter(|name| !declared_set.contains(name))
        .collect();
    if !unused.is_empty() {
        let names: Vec<&str> = unused.iter().map(|s| s.as_str()).collect();
        eprintln!(
            "WARN: value(s) not used by the layout: {}",
            names.join(", ")
        );
    }

    if !allow_missing {
        let missing: Vec<&str> = declared
            .iter()
            .filter(|name| !provided.contains(*name))
            .map(|s| s.as_str())
            .collect();
        if !missing.is_empty() {
            return Err(format!(
                "missing value(s) for placeholder(s): {} (pass --set or --allow-missing)",
                missing.join(", ")
            )
            .into());
        }
    }
    Ok(())
}

/// Initialize env_logger with optional debug level.
fn init_logging(debug: bool) {
    let level = if debug { "debug" } else { "warn" };
    let mut builder =
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or(level));
    if debug {
        builder.filter_module("ptouch_core::session", log::LevelFilter::Debug);
    }
    builder.format_timestamp(None).init();
}

// ---------------------------------------------------------------------------
// Subcommand: list
// ---------------------------------------------------------------------------

/// Print a table of all supported printer models.
fn execute_list() {
    let devices = device::supported_devices();
    println!(
        "Supported Brother P-Touch USB printers ({} models):",
        devices.len()
    );
    println!();
    println!(
        "  {:<30} {:>6} {:>6} {:>4}  Max Pixels",
        "Model", "VID", "PID", "DPI"
    );
    println!("  {}", "-".repeat(70));
    for dev in devices {
        let flags = format_flags(dev);
        println!(
            "  {:<30} 0x{:04x} 0x{:04x} {:>4}  {:>6}  {}",
            dev.name, dev.vid, dev.pid, dev.dpi, dev.max_px, flags
        );
    }
    println!(
        "\nWi-Fi (experimental): PT-P900W at 360 DPI. For example, ptouch info --network 192.0.2.10"
    );
}

/// List paired devices and the stable addresses accepted by `--bluetooth`.
fn execute_bluetooth_list() -> Result<(), PtouchError> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let devices = BluetoothDevice::paired_devices()?;
        if devices.is_empty() {
            println!("No paired Bluetooth devices found.");
        } else {
            println!("Paired Bluetooth devices:");
            for device in devices {
                println!("  {}  {}", device.address, device.name);
            }
        }
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        Err(PtouchError::UnsupportedOperation(
            "bluetooth-list requires Linux or macOS",
        ))
    }
}

/// Format device flags into a human-readable string.
fn format_flags(dev: &DeviceInfo) -> String {
    let mut parts = Vec::new();
    if dev.flags.contains(DeviceFlags::RASTER_PACKBITS) {
        parts.push("packbits");
    }
    if dev.flags.contains(DeviceFlags::HAS_PRECUT) {
        parts.push("precut");
    }
    if dev.flags.contains(DeviceFlags::P700_INIT) {
        parts.push("p700-init");
    }
    if dev.flags.contains(DeviceFlags::USE_INFO_CMD) {
        parts.push("info-cmd");
    }
    if dev.flags.contains(DeviceFlags::PLITE) {
        parts.push("plite");
    }
    if dev.flags.contains(DeviceFlags::UNSUP_RASTER) {
        parts.push("no-raster");
    }
    if dev.flags.contains(DeviceFlags::D460BT_MAGIC) {
        parts.push("d460bt");
    }
    if dev.flags.contains(DeviceFlags::WAIT_FOR_RECEIVE_READY) {
        parts.push("wait-ready");
    }
    if dev.flags.contains(DeviceFlags::AUTO_STATUS_NOTIFICATION) {
        parts.push("auto-status");
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!("[{}]", parts.join(", "))
    }
}

// ---------------------------------------------------------------------------
// Subcommand: gui
// ---------------------------------------------------------------------------

/// Print a message directing users to the GUI application.
fn execute_gui() {
    println!("{}", launch_help::gui_instructions());
}

// ---------------------------------------------------------------------------
// Subcommand: info
// ---------------------------------------------------------------------------

/// Open the printer and display status and tape information.
fn execute_info(args: &InfoArgs) -> Result<(), Box<dyn std::error::Error>> {
    let mut dev = CliDevice::open(
        args.network,
        args.timeout,
        args.bluetooth.as_deref(),
        args.usb,
        args.usbprint.as_deref(),
    )?;
    let info = dev.query_info()?;
    if let CliDevice::Network(printer, _) = &dev {
        match printer.check_ready() {
            Ok(()) => println!("PT-P900W ready over Wi-Fi. No label sent."),
            Err(e) => println!("Cannot print yet. {e}"),
        }
    }
    dev.close()?;
    write_info(
        &mut io::stdout().lock(),
        &info,
        args.bluetooth.is_some() || args.network.is_some(),
        args.debug,
    )?;
    Ok(())
}

fn write_info(
    out: &mut impl io::Write,
    info: &PrinterInfo,
    show_raster_width: bool,
    debug: bool,
) -> io::Result<()> {
    let Some(status) = &info.status else {
        writeln!(out, "Model: {} (USB connected)", info.model_name)?;
        return writeln!(
            out,
            "Tape status unavailable. Select the installed TZe width before printing."
        );
    };

    writeln!(out, "Printer Information")?;
    writeln!(out, "  Model:          {}", info.model_name)?;
    if debug {
        writeln!(out, "  Model byte:     0x{:02x}", status.model_code)?;
    }
    writeln!(out, "  Status:         {}", status.status_type_name())?;
    writeln!(out, "  Media type:     {}", status.media_type_name())?;
    if info.model_name == "PT-P900W" && status.media_width == 4 {
        writeln!(out, "  Media width:    3.5 mm")?;
    } else {
        writeln!(out, "  Media width:    {} mm", status.media_width)?;
    }
    writeln!(out, "  Tape color:     {}", status.tape_color_name())?;
    writeln!(out, "  Text color:     {}", status.text_color_name())?;

    if status.has_error() || status.status_type == 2 {
        writeln!(out, "  Errors:         {}", status.error_description())?;
    }

    writeln!(out)?;
    writeln!(out, "Tape Details")?;
    if let Some(px) = info.tape_width_px {
        writeln!(out, "  Tape width:     {px} px")?;
    } else {
        writeln!(out, "  Tape width:     unknown")?;
    }
    if show_raster_width {
        writeln!(out, "  Raster width:   {} px", info.raster_width_px)?;
    } else {
        writeln!(out, "  Max printable:  {} px", info.raster_width_px)?;
    }
    writeln!(out, "  Resolution:     {} DPI", info.dpi)?;
    if let Some(tape) = info.tape {
        if info.model_name == "PT-P900W" {
            writeln!(out, "  Edge margin:    {:.2} mm", tape.margin_mm)?;
        } else {
            writeln!(out, "  Tape size:      {} mm", tape.width_mm)?;
            writeln!(out, "  Margin:         {:.1} mm", tape.margin_mm)?;
        }
    }

    if debug {
        writeln!(out)?;
        writeln!(out, "Diagnostics")?;
        writeln!(out, "  Status code:    0x{:02x}", status.status_type)?;
        writeln!(
            out,
            "  Error bytes:    0x{:02x} 0x{:02x}",
            status.error_info_1, status.error_info_2
        )?;
        writeln!(
            out,
            "  Media codes:    type 0x{:02x}, tape 0x{:02x}, text 0x{:02x}",
            status.media_type, status.tape_color, status.text_color
        )?;
        writeln!(
            out,
            "  Phase:          {} (0x{:02x}, 0x{:04x})",
            status.phase_description(),
            status.phase_type,
            status.phase_number()
        )?;
        writeln!(
            out,
            "  Notification:   {} (0x{:02x})",
            status.notification_name(),
            status.notification_number
        )?;
        write!(out, "  Mode:           0x{:02x}", status.mode)?;
        if let (Some(cut), Some(mirror)) = (status.mode_auto_cut(), status.mode_mirror()) {
            write!(out, " (auto-cut bit {cut}, mirror bit {mirror})")?;
        }
        writeln!(out)?;
        writeln!(out, "  Profile flags:  {:?}", info.flags)?;
        writeln!(out, "  Supports chain: {}", info.supports_chain)?;
        writeln!(out, "  Supports precut: {}", info.supports_precut)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Subcommand: print
// ---------------------------------------------------------------------------

/// Build a label from a layout file or ad-hoc text/images, then print or save.
fn execute_print(args: &PrintArgs, ignored: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.network.is_some() {
        args.network_job().validate()?;
        if args.quality != QualityArg::Standard {
            return Err("PT-P900W Wi-Fi supports standard quality only. Omit --quality.".into());
        }
    }
    // Reject an invalid interval before loading profiles or opening a device.
    resolve_output_range(args)?;
    // Resolve a file once so all copies/CSV rows use the same correction.
    let mut resolved_args = args.clone();
    resolved_args.offset_mm = resolve_calibration(args)?;
    resolved_args.calibration = None;
    let args = &resolved_args;

    if args.tape_width == Some(0) {
        eprintln!("Error: --tape-width must be greater than 0");
        process::exit(1);
    }

    // Layout-only modifiers make no sense without a layout.
    if args.layout.is_none()
        && (!args.set.is_empty() || args.csv.is_some() || args.list_vars || args.allow_missing)
    {
        eprintln!("Error: --set, --csv, --list-vars, and --allow-missing require --layout");
        process::exit(1);
    }

    // macOS supports one Bluetooth profile and can reject its options before connecting.
    #[cfg(target_os = "macos")]
    if args.bluetooth.is_some() {
        validate_bluetooth_print_options(args, false, false, false)?;
    }

    if let Some(layout_path) = args.layout.as_deref() {
        if !ignored.is_empty() {
            eprintln!("WARN: --layout is set; ignoring: {}", ignored.join(", "));
        }
        return print_layout(args, layout_path);
    }

    // Validate arguments
    if args.text.is_empty() && args.image.is_none() && args.vernier.is_none() {
        eprintln!("Error: nothing to print (provide text, --image, --layout, or --vernier)");
        process::exit(1);
    }

    if args.text.len() > 4 {
        eprintln!("Error: at most 4 text lines are supported");
        process::exit(1);
    }

    if args.tape_width.is_some() && args.output.is_none() {
        eprintln!("Error: --tape-width requires --output");
        process::exit(1);
    }

    // Determine the print width and optionally open the device
    let (print_width, max_px, mut device): (u32, u16, Option<CliDevice>) =
        if let Some(w) = args.tape_width {
            // PNG-only mode, no printer needed
            debug!("PNG-only mode with forced tape width: {} px", w);
            (w, w as u16, None)
        } else {
            // Connect to the printer
            debug!("Connecting to printer...");
            let mut dev = CliDevice::open(
                args.network,
                args.timeout.min(5),
                args.bluetooth.as_deref(),
                args.usb,
                args.usbprint.as_deref(),
            )?;
            dev.prepare_print(args.media_width, args)?;
            validate_selected_media(args.media_width, dev.status())?;
            if dev.status().is_none() {
                eprintln!("Using manually selected TZe tape width");
            }
            // Preparation resolves detected or explicitly selected media.
            let width = dev.tape_width_px().ok_or_else(|| {
                PtouchError::StatusError("Could not determine tape width".to_string())
            })?;
            let max = dev.raster_width_px();
            debug!("Printer tape width: {} px, max: {} px", width, max);
            (u32::from(width), max, Some(dev))
        };

    let dpi = device.as_ref().map_or(180, |dev| dev.dpi());
    let feed_dpi = device
        .as_ref()
        .filter(|_| args.output.is_none())
        .map_or(dpi, |dev| dev.feed_dpi(args));
    let bitmap = if let Some(strip) = args.vernier {
        use ptouch_render::vernier::{VernierStrip, render_vernier_strip};
        if !(24..=4096).contains(&print_width) {
            return Err("Calibration needs a printable height of 24 to 4096 dots".into());
        }
        let strip = match strip {
            StripArg::Top => VernierStrip::TopNormal,
            StripArg::Bottom => VernierStrip::BottomRotated180,
        };
        render_vernier_strip(strip, print_width, dpi, feed_dpi)
    } else {
        build_label(args, print_width, feed_dpi != dpi)?.mirrored(args.flip_h, args.flip_v)
    };
    emit_label(&bitmap, args, max_px, feed_dpi, device.as_mut())?;

    if let Some(dev) = device {
        dev.close()?;
    }

    Ok(())
}

fn resolve_calibration(args: &PrintArgs) -> Result<Option<f64>, Box<dyn std::error::Error>> {
    use ptouch_render::calibration::PrintCalibration;
    if let Some(path) = &args.calibration {
        return Ok(Some(
            PrintCalibration::from_toml(&std::fs::read_to_string(path)?)?.offset_mm,
        ));
    }
    if let Some(offset_mm) = args.offset_mm {
        PrintCalibration {
            name: "Command line".into(),
            offset_mm,
        }
        .validate()?;
    }
    Ok(args.offset_mm)
}

fn resolve_output_range(args: &PrintArgs) -> ptouch_render::Result<Option<OutputRange>> {
    match args.range.as_deref() {
        None => Ok(None),
        Some([start, end]) => OutputRange::new(*start, *end).map(Some),
        Some(_) => Err(ptouch_render::RenderError::Layout(
            "A range must have a start and an end.".into(),
        )),
    }
}

/// Every single label and CSV row uses the same output order.
fn prepare_output(
    bitmap: &LabelBitmap,
    args: &PrintArgs,
    dpi: u16,
) -> Result<LabelBitmap, Box<dyn std::error::Error>> {
    let cropped = apply_output_range(bitmap, dpi, resolve_output_range(args)?)?;
    Ok(ptouch_render::calibration::apply_calibration(
        &cropped,
        dpi,
        args.offset_mm,
    )?)
}

#[cfg(any(test, target_os = "linux", target_os = "macos"))]
fn validate_bluetooth_print_options(
    args: &PrintArgs,
    supports_chain: bool,
    supports_precut: bool,
    supports_high_res: bool,
) -> Result<(), PtouchError> {
    if args.chain && !supports_chain {
        return Err(PtouchError::UnsupportedOperation(
            "This printer cannot chain labels (--chain)",
        ));
    }
    if args.precut && !supports_precut {
        return Err(PtouchError::UnsupportedOperation(
            "This printer has a manual cutter (--precut)",
        ));
    }
    if args.quality == QualityArg::Draft || (args.quality == QualityArg::High && !supports_high_res)
    {
        return Err(PtouchError::UnsupportedOperation(
            "This Bluetooth printer does not support the selected quality. Use --quality standard.",
        ));
    }
    Ok(())
}

fn execute_import(args: &ImportArgs) -> Result<(), Box<dyn std::error::Error>> {
    let input_path = Path::new(&args.input);
    let options = ptouch_render::lbx::LbxImportOptions {
        sheet: args.sheet.clone(),
        ..Default::default()
    };
    let result = ptouch_render::lbx::import_lbx_path_with_options(input_path, &options)?;
    for warning in &result.warnings {
        eprintln!("WARN: {}", warning);
    }
    let toml_text = result.document.to_toml_string()?;
    if args.output.as_deref() == Some("-") {
        print!("{}", toml_text);
        return Ok(());
    }
    let output_path = args
        .output
        .as_ref()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| input_path.with_extension("ptl"));
    std::fs::write(&output_path, toml_text)?;
    eprintln!(
        "Imported '{}' (sheet '{}', {} mm tape, {} element(s)) -> '{}'",
        input_path.display(),
        result.sheet_name,
        result.document.tape_width_mm,
        result.document.elements.len(),
        output_path.display()
    );
    Ok(())
}

/// Load a `.ptl` or `.lbx` layout, render it, and either print it or save as an image.
fn print_layout(args: &PrintArgs, layout_path: &str) -> Result<(), Box<dyn std::error::Error>> {
    let path = Path::new(layout_path);
    let is_lbx = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("lbx"));
    let mut page = Page::default();
    let mut doc = if is_lbx {
        if args.track.is_some_and(|n| n != 1) {
            return Err("A Brother layout has one label".into());
        }
        let imported = ptouch_render::lbx::import_lbx_path(path)?;
        for warning in &imported.warnings {
            eprintln!("WARN: {}", warning);
        }
        imported.document
    } else {
        let text = std::fs::read_to_string(path)?;
        let project = parse_studio_project(&text)?;
        let number = args.track.unwrap_or(project.active_track + 1);
        let count = project.tracks.len();
        if !(1..=count).contains(&number) {
            return Err(format!("Choose a label from 1 to {count} with --track").into());
        }
        let track = &project.tracks[number - 1];
        page = track.page();
        let mut doc = project.document;
        if count > 1 {
            eprintln!("Selected label {number} of {count} (use --track to change)");
            track.apply_to(&mut doc);
        }
        doc
    };

    if args.list_vars {
        for name in doc.placeholders() {
            println!("{}", name);
        }
        return Ok(());
    }

    if let Some(csv_path) = args.csv.as_deref() {
        return print_layout_batch(args, doc, csv_path, page);
    }

    // Fill placeholders from --set values, rejecting missing ones by default.
    let values = parse_set_args(&args.set)?;
    let provided: BTreeSet<String> = values.keys().cloned().collect();
    validate_vars(&doc.placeholders(), &provided, args.allow_missing)?;
    doc.apply_values(&values);

    let (print_width, max_px, mut device) = resolve_layout_target(args, &doc)?;
    let target_dpi = device.as_ref().map_or(doc.dpi, |dev| dev.dpi());
    let feed_dpi = device.as_ref().map_or(target_dpi, |dev| dev.feed_dpi(args));
    let bitmap = render_layout(&doc, print_width, target_dpi, feed_dpi, page)?;
    emit_label(&bitmap, args, max_px, feed_dpi, device.as_mut())?;

    if let Some(dev) = device {
        dev.close()?;
    }

    Ok(())
}

/// Print one label per CSV row, substituting the header columns (plus any
/// `--set` constants) into the layout placeholders.
fn print_layout_batch(
    args: &PrintArgs,
    doc: LabelDocument,
    csv_path: &str,
    page: Page,
) -> Result<(), Box<dyn std::error::Error>> {
    if let Some(output) = &args.output
        && !output.contains("{n}")
    {
        eprintln!("Error: with --csv, --output must contain '{{n}}' (e.g. label-{{n}}.png)");
        process::exit(1);
    }

    let base = parse_set_args(&args.set)?;
    let reader: Box<dyn Read> = if csv_path == "-" {
        Box::new(io::stdin())
    } else {
        Box::new(File::open(csv_path)?)
    };
    let mut rdr = csv::Reader::from_reader(reader);
    let headers: Vec<String> = rdr.headers()?.iter().map(|s| s.to_string()).collect();

    // Validate the placeholders against the CSV columns plus any --set keys.
    let mut provided: BTreeSet<String> = headers.iter().cloned().collect();
    provided.extend(base.keys().cloned());
    validate_vars(&doc.placeholders(), &provided, args.allow_missing)?;

    let (print_width, max_px, mut device) = resolve_layout_target(args, &doc)?;
    let target_dpi = device.as_ref().map_or(doc.dpi, |dev| dev.dpi());
    let feed_dpi = device.as_ref().map_or(target_dpi, |dev| dev.feed_dpi(args));

    let labels = rdr.records().enumerate().map(|(index, record)| {
        let record = record?;
        let row: Vec<String> = record.iter().map(|s| s.to_string()).collect();
        let values = build_row_values(&base, &headers, &row);
        let mut row_doc = doc.clone();
        row_doc.apply_values(&values);
        let bitmap = render_layout(&row_doc, print_width, target_dpi, feed_dpi, page)?;
        prepare_output(&bitmap, args, feed_dpi)
            .map_err(|error| format!("CSV row {}: {error}", index + 1).into())
    });
    let count = emit_batch(labels, args, max_px, device.as_mut())?;

    if let Some(dev) = device {
        dev.close()?;
    }

    if count == 0 {
        eprintln!("WARN: CSV had no data rows; nothing printed");
    } else {
        println!("Processed {} row(s)", count);
    }
    Ok(())
}

/// Look ahead one CSV row to choose where a chained strip ends.
fn emit_batch(
    labels: impl Iterator<Item = Result<LabelBitmap, Box<dyn std::error::Error>>>,
    args: &PrintArgs,
    max_px: u16,
    mut device: Option<&mut impl PrintDevice>,
) -> Result<usize, Box<dyn std::error::Error>> {
    let mut labels = labels.peekable();
    let chain_rows =
        args.output.is_none() && device.as_ref().is_some_and(|dev| dev.supports_chain());
    let mut count = 0;

    while let Some(label) = labels.next() {
        let bitmap = label?;
        // Finish the last valid row before reporting a later local error.
        // An explicit --chain keeps the strip open even on the last row.
        let is_last_row = !chain_rows || args.chain || !matches!(labels.peek(), Some(Ok(_)));
        count += 1;
        if let Some(output) = &args.output {
            let path = output.replace("{n}", &count.to_string());
            bitmap.save(Path::new(&path))?;
            println!("Saved row {} to '{}'", count, path);
        } else if let Some(dev) = device.as_mut() {
            // A transport failure returns directly; never retry a printed page.
            print_to_device(*dev, &bitmap, max_px, args, is_last_row)?;
        } else {
            return Err("no output destination (use --output or connect a printer)".into());
        }
    }
    Ok(count)
}

/// Merge `--set` constants with one CSV row's columns (row values win).
fn build_row_values(
    base: &BTreeMap<String, String>,
    headers: &[String],
    record: &[String],
) -> BTreeMap<String, String> {
    let mut values = base.clone();
    for (header, value) in headers.iter().zip(record.iter()) {
        values.insert(header.clone(), value.clone());
    }
    values
}

/// Render a (placeholder-resolved) layout document to a single bitmap.
fn render_layout(
    doc: &LabelDocument,
    print_width: u32,
    target_dpi: u16,
    feed_dpi: u16,
    page: Page,
) -> Result<LabelBitmap, Box<dyn std::error::Error>> {
    let mut renderer = TextRenderer::new();
    let (bitmap, diagnostics) = if feed_dpi != target_dpi {
        ptouch_render::layout::render_high_res_page(doc.clone(), print_width, &mut renderer, page)?
    } else {
        let rendered = document::render_document_with_margins(
            doc,
            print_width,
            target_dpi,
            &mut renderer,
            page.width_mm,
            page.left_mm,
            page.right_mm,
        )?;
        (rendered.bitmap, rendered.diagnostics)
    };
    for diagnostic in diagnostics {
        eprintln!("WARN: {diagnostic}");
    }
    Ok(bitmap.ok_or_else(|| PtouchError::SendFailed("layout produced no output".to_string()))?)
}

/// Resolve the print width, max pixels, and optional device for a layout.
///
///   - `--tape-width`: forced PNG width (requires `--output`)
///   - `--output` only: PNG export at the saved width, no printer needed
///   - otherwise: print at the printer's actual width, warn on mismatch
fn resolve_layout_target(
    args: &PrintArgs,
    doc: &LabelDocument,
) -> Result<(u32, u16, Option<CliDevice>), Box<dyn std::error::Error>> {
    // Offline export renders at the resolution the layout was designed at;
    // printing uses the printer's own status-derived width.
    let saved_px = tape::find_tape(doc.tape_width_mm, doc.dpi).map(|t| u32::from(t.pixels));

    if let Some(w) = args.tape_width {
        if args.output.is_none() {
            eprintln!("Error: --tape-width requires --output");
            process::exit(1);
        }
        Ok((w, w as u16, None))
    } else if args.output.is_some() {
        let w = saved_px.ok_or_else(|| {
            PtouchError::StatusError("unknown saved tape width; pass --tape-width".to_string())
        })?;
        Ok((w, w as u16, None))
    } else {
        let mut dev = CliDevice::open(
            args.network,
            args.timeout.min(5),
            args.bluetooth.as_deref(),
            args.usb,
            args.usbprint.as_deref(),
        )?;
        dev.prepare_print(args.media_width.or(Some(doc.tape_width_mm)), args)?;
        validate_selected_media(args.media_width, dev.status())?;
        if dev.status().is_none() {
            eprintln!("Using manually selected TZe tape width");
        }
        let printer_px = u32::from(dev.tape_width_px().ok_or_else(|| {
            PtouchError::StatusError("Could not determine tape width".to_string())
        })?);
        // Warn on a real tape width mismatch. A pixel difference alone just
        // means the printer resolution differs from the design resolution,
        // and the refit to printer_px already handles that.
        let printer_mm = dev.status().map(|s| s.media_width).unwrap_or(0);
        if printer_mm > 0 && printer_mm != doc.tape_width_mm {
            eprintln!(
                "WARN: layout saved for {}mm, printer has {}mm; refitting to printer tape",
                doc.tape_width_mm, printer_mm
            );
        } else if printer_mm == 0 && saved_px.is_some_and(|s| s != printer_px) {
            eprintln!(
                "WARN: layout saved for {}mm tape; refitting to the printer tape",
                doc.tape_width_mm
            );
        }
        let max = dev.raster_width_px();
        Ok((printer_px, max, Some(dev)))
    }
}

/// Save a rendered label to an image file or print it to the device.
fn emit_label(
    bitmap: &LabelBitmap,
    args: &PrintArgs,
    max_px: u16,
    dpi: u16,
    device: Option<&mut CliDevice>,
) -> Result<(), Box<dyn std::error::Error>> {
    let corrected = prepare_output(bitmap, args, dpi)?;
    let bitmap = &corrected;

    if let Some(ref output_path) = args.output {
        bitmap.save(Path::new(output_path))?;
        let tape_mm = bitmap.width() as f64 / f64::from(dpi) * 25.4;
        println!(
            "Saved to '{}' ({}x{} px, {:.1} mm of tape)",
            output_path,
            bitmap.width(),
            bitmap.height(),
            tape_mm
        );
    } else if let Some(dev) = device {
        print_to_device(dev, bitmap, max_px, args, true)?;
    } else {
        eprintln!("Error: no output destination (use --output or connect a printer)");
        process::exit(1);
    }
    Ok(())
}

/// Compose a label bitmap from text, image, cut marks, and padding.
fn build_label(
    args: &PrintArgs,
    print_width: u32,
    high_res: bool,
) -> Result<LabelBitmap, Box<dyn std::error::Error>> {
    // Compose at square pixels, then reduce only the axis across the print head.
    let scale = if high_res { 2 } else { 1 };
    let print_width = print_width * scale;
    let mut result: Option<LabelBitmap> = None;

    // Render text if provided
    if !args.text.is_empty() {
        let mut renderer = TextRenderer::new();
        let lines: Vec<&str> = args.text.iter().map(|s| s.as_str()).collect();
        let align = args.align.to_text_align();

        debug!(
            "Rendering {} text line(s), font={}, size={:?}, margin={}, align={:?}",
            lines.len(),
            args.font,
            args.size,
            args.margin,
            args.align
        );

        let text_bitmap = renderer.render_text(
            &lines,
            print_width,
            &args.font,
            args.size.map(|size| size * scale as f32),
            args.margin.saturating_mul(scale),
            align,
        )?;

        result = Some(append_bitmap(result, text_bitmap));
    }

    // Load and append image if provided
    if let Some(ref img_path) = args.image {
        debug!("Loading image: {}", img_path);
        let options = image_loader::ImageToneOptions {
            binarize: args.binarize.to_binarize_mode(),
            ..Default::default()
        }
        .to_load_options(Some(print_width));
        let img_bitmap = image_loader::load_image(Path::new(img_path), &options)?;
        result = Some(append_bitmap(result, img_bitmap));
    }

    // Add cut mark if requested
    if args.cut {
        debug!("Adding cut mark");
        let mark = make_cutmark(print_width);
        result = Some(append_bitmap(result, mark));
    }

    // Add padding if requested
    if let Some(pad_px) = args.pad {
        debug!("Adding {} px padding", pad_px);
        let pad = make_padding(print_width, pad_px.saturating_mul(scale));
        result = Some(append_bitmap(result, pad));
    }

    let label = result.ok_or_else(|| PtouchError::SendFailed("No content to render".into()))?;
    Ok(if high_res {
        label.downsample_vertical_2x(print_width / 2)
    } else {
        label
    })
}

/// Append a new bitmap to an existing one, or return the new bitmap if there
/// is no existing bitmap yet.
fn append_bitmap(existing: Option<LabelBitmap>, new: LabelBitmap) -> LabelBitmap {
    match existing {
        Some(prev) => prev.append(&new),
        None => new,
    }
}

/// Create a cut mark bitmap: a dashed vertical line.
///
/// The mark is 1 pixel wide with alternating black/white dots across the
/// tape height.
fn make_cutmark(print_width: u32) -> LabelBitmap {
    let mut bmp = LabelBitmap::new(1, print_width);
    for y in 0..print_width {
        // Alternating 2-pixel dashes
        if (y / 2) % 2 == 0 {
            bmp.set_pixel(0, y, true);
        }
    }
    bmp
}

/// Create a blank padding bitmap of the given width (in the print direction).
fn make_padding(print_width: u32, pad_px: u32) -> LabelBitmap {
    LabelBitmap::new(pad_px, print_width)
}

/// Send the label bitmap to the printer.
fn print_to_device(
    dev: &mut impl PrintDevice,
    bitmap: &LabelBitmap,
    max_px: u16,
    args: &PrintArgs,
    is_last_row: bool,
) -> Result<(), Box<dyn std::error::Error>> {
    let raster_lines = raster::bitmap_to_raster_lines(bitmap, max_px);

    // The network driver streams every page in a single job. Never run
    // that job inside the per-copy loop used by USB and Bluetooth.
    if let Some(ip) = args.network {
        dev.print_raster(&raster_lines, args.chain, args)?;
        let labels = if args.copies == 1 {
            "one label".into()
        } else {
            format!("{} labels", args.copies)
        };
        println!(
            "Sent {labels} to PT-P900W at {ip}. Check the printer before sending another job."
        );
        if args.chain {
            println!(
                "Chain printing defers the final feed and cut. Use the printer’s Feed & Cut button to finish."
            );
        }
        return Ok(());
    }
    let total_copies = args.copies.max(1);
    for copy_idx in 0..total_copies {
        let is_last = is_last_row && copy_idx == total_copies - 1;
        // Defer the final feed until the last copy of the last row.
        // A requested precut still applies to every copy.
        let chain_print = dev.supports_chain() && (args.chain || !is_last);

        debug!(
            "Printing copy {}/{} ({} raster lines, chain={})",
            copy_idx + 1,
            total_copies,
            raster_lines.len(),
            chain_print
        );

        dev.print_raster(&raster_lines, chain_print, args)?;
    }

    let tape_mm = bitmap.width() as f64 / f64::from(dev.feed_dpi(args)) * 25.4;
    println!(
        "Printed {} cop{} ({:.1} mm of tape each)",
        total_copies,
        if total_copies == 1 { "y" } else { "ies" },
        tape_mm
    );

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn info_preserves_usb_fallback_unknown_media_and_model_specific_diagnostics() {
        let mut info = PrinterInfo {
            model_name: "PT-E550W",
            dpi: 180,
            raster_width_px: 128,
            flags: DeviceFlags::E550W_RASTER,
            supports_chain: true,
            supports_precut: true,
            status: None,
            tape_width_px: None,
            tape: None,
        };
        let render = |info: &PrinterInfo, debug| {
            let mut out = Vec::new();
            write_info(&mut out, info, false, debug).unwrap();
            String::from_utf8(out).unwrap()
        };
        assert_eq!(
            render(&info, false),
            "Model: PT-E550W (USB connected)\nTape status unavailable. Select the installed TZe width before printing.\n"
        );
        let mut bytes = [0; 32];
        bytes[4] = 0x76;
        bytes[9] = 0x20;
        bytes[10] = 19;
        bytes[15] = 0x40;
        info.model_name = "PT-P710BT";
        info.flags = device::find_device(device::BROTHER_VENDOR_ID, 0x20af)
            .unwrap()
            .flags;
        info.status = PrinterStatus::from_bytes(&bytes);
        let normal = render(&info, false);
        assert!(normal.contains("Tape width:     unknown"));
        assert!(normal.contains("Max printable:  128 px"));
        assert!(normal.contains("Overheating"));
        assert!(!normal.contains("Margin") && !normal.contains("Diagnostics"));
        let debug = render(&info, true);
        assert!(debug.contains("auto-cut bit true, mirror bit false"));
        assert!(debug.contains("0x00 0x20"));
    }

    #[test]
    fn manual_media_width_does_not_change_offline_pixel_width_options() {
        let Commands::Print(args) =
            Cli::try_parse_from(["ptouch", "print", "--media-width", "3.5", "test"])
                .unwrap()
                .command
        else {
            unreachable!()
        };
        assert_eq!(args.media_width, Some(4));
        assert!(args.tape_width.is_none());
        for flags in [
            vec!["--media-width", "12", "-o", "test.png"],
            vec!["--media-width", "12", "--bluetooth", "AA:BB:CC:DD:EE:FF"],
            vec!["--media-width", "0"],
            vec!["--media-width", "36"],
        ] {
            assert!(Cli::try_parse_from(["ptouch", "print"].into_iter().chain(flags)).is_err());
        }
        let Commands::Print(args) =
            Cli::try_parse_from(["ptouch", "print", "-w", "70", "-o", "test.png", "test"])
                .unwrap()
                .command
        else {
            unreachable!()
        };
        assert_eq!(args.tape_width, Some(70));
        assert!(args.media_width.is_none());
        let mut packet = [0; 32];
        packet[10] = 9;
        let status = PrinterStatus::from_bytes(&packet).unwrap();
        assert!(validate_selected_media(Some(12), Some(&status)).is_err());
        assert!(validate_selected_media(Some(9), Some(&status)).is_ok());
        assert!(validate_selected_media(None, Some(&status)).is_ok());
        assert!(validate_selected_media(Some(12), None).is_ok());
    }
    use document::{ContentBox, LabelElement, LabelObject, ObjectContent, PositionMode, TextBox};

    fn free_layout_fixture(dir: &Path, dpi: u16) -> LabelDocument {
        let image_path = dir.join("original.png");
        let mut image = LabelBitmap::new(16, 8);
        for y in 1..7 {
            for x in 1..4 {
                image.set_pixel(x, y, true);
            }
        }
        image.set_pixel(10, 2, true);
        image.save(&image_path).unwrap();
        let image_data = std::fs::read(&image_path).unwrap();
        std::fs::remove_file(&image_path).unwrap();

        let mut text = LabelObject::text(
            "{{port}}{{suffix}}",
            TextBox {
                x_mm: 2.0,
                y_mm: 0.5,
                width_mm: 8.0,
                height_mm: 4.0,
                ..TextBox::default()
            },
        );
        text.rotation = 90.0;
        text.flip_h = true;
        let mut image = LabelObject::image_from_bytes(
            Some(image_path),
            image_data,
            TextBox {
                position: PositionMode::Relative,
                gap_mm: 2.0,
                y_mm: 1.0,
                width_mm: 6.0,
                height_mm: 4.0,
                ..TextBox::default()
            },
        );
        image.rotation = 90.0;
        image.flip_v = true;

        LabelDocument {
            version: 3,
            tape_width_mm: 12,
            dpi,
            font_name: String::new(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![
                LabelElement::Object(text),
                LabelElement::Object(image),
                LabelElement::Object(LabelObject {
                    scene: None,
                    sequence: None,
                    border: None,
                    content_box: None,
                    layout: None,
                    frame: TextBox {
                        position: PositionMode::Relative,
                        gap_mm: 1.0,
                        width_mm: 3.0,
                        height_mm: 4.0,
                        ..TextBox::default()
                    },
                    rotation: 0.0,
                    flip_h: false,
                    flip_v: false,
                    content: ObjectContent::Padding,
                }),
                LabelElement::Object(LabelObject {
                    scene: None,
                    sequence: None,
                    border: None,
                    content_box: None,
                    layout: None,
                    frame: TextBox {
                        position: PositionMode::Relative,
                        gap_mm: 2.0,
                        y_mm: 1.0,
                        width_mm: 3.0,
                        height_mm: 4.0,
                        ..TextBox::default()
                    },
                    rotation: 90.0,
                    flip_h: false,
                    flip_v: false,
                    content: ObjectContent::CutMark,
                }),
            ],
        }
    }

    fn load_export(path: &Path) -> LabelBitmap {
        image_loader::load_image(
            path,
            &image_loader::ImageLoadOptions {
                auto_invert: false,
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn invalid_output_ranges_fail_before_profiles_files_or_devices_are_opened() {
        for values in [
            ["-1", "2"],
            ["2", "2"],
            ["3", "2"],
            ["NaN", "2"],
            ["0", "inf"],
        ] {
            let args = batch_args(&[
                "--range",
                values[0],
                values[1],
                "--calibration",
                "/path/that/must/not/be/read.toml",
            ]);
            let error = execute_print(&args, &[]).unwrap_err().to_string();
            assert!(error.contains("Range"), "{error}");
            assert!(!error.contains("No such file"), "{error}");
        }
        assert!(Cli::try_parse_from(["ptouch", "print", "--range", "0"]).is_err());
        assert!(Cli::try_parse_from(["ptouch", "print", "--range", "bad", "2"]).is_err());
    }

    #[test]
    fn project_export_selects_the_saved_label_or_a_one_based_number() {
        use ptouch_render::studio_project::{LoadedTrack, serialize_studio_project};
        let dir = std::env::temp_dir().join(format!("ptouch-project-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("pair.ptl");
        let output = dir.join("out.png");
        let doc = LabelDocument::from_toml_str(include_str!("../../../examples/patch-panel.ptl"))
            .unwrap();
        let mut first = LoadedTrack::from_document(&doc);
        first.manual_width_mm = Some(60.0);
        let mut second = first.clone();
        second.manual_width_mm = Some(80.0);
        std::fs::write(
            &path,
            serialize_studio_project(&doc, &[first, second], 1).unwrap(),
        )
        .unwrap();
        for (track, mm) in [
            (None, 80.0),
            (Some(1), 60.0),
            (Some(2), 80.0),
            (Some(0), 0.0),
            (Some(3), 0.0),
        ] {
            let mut args = batch_args(&[
                "--layout",
                path.to_str().unwrap(),
                "--allow-missing",
                "-o",
                output.to_str().unwrap(),
            ]);
            args.track = track;
            let result = execute_print(&args, &[]);
            if mm == 0.0 {
                assert!(result.is_err());
                continue;
            }
            result.unwrap();
            let bytes = std::fs::read(&output).unwrap();
            let width = u32::from_be_bytes(bytes[16..20].try_into().unwrap());
            assert_eq!(width, (mm * f64::from(doc.dpi) / 25.4).round() as u32);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn range_exports_and_csv_use_the_final_mirror_and_then_calibration() {
        let dir = std::env::temp_dir().join(format!("ptouch-range-exports-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for dpi in [180, 360] {
            for flip_h in [false, true] {
                for flip_v in [false, true] {
                    let mut object = LabelObject::text(
                        "{{name}}",
                        TextBox {
                            width_mm: 40.0,
                            height_mm: 9.0,
                            ..Default::default()
                        },
                    );
                    if let ObjectContent::Text { font_size, .. } = &mut object.content {
                        *font_size = Some(8.0);
                    }
                    let document = LabelDocument {
                        version: 3,
                        tape_width_mm: 12,
                        dpi,
                        font_name: "DejaVuSans".into(),
                        font_margin: 0,
                        flip_h,
                        flip_v,
                        elements: vec![LabelElement::Object(object)],
                    };
                    let layout = dir.join("range.ptl");
                    let csv = dir.join("range.csv");
                    let image = dir.join("single.png");
                    let pattern = dir.join("row-{n}.png");
                    let saved = document.to_toml_string().unwrap();
                    std::fs::write(&layout, &saved).unwrap();
                    std::fs::write(&csv, "name\nPORT 01\nPORT 02\n").unwrap();
                    let args = batch_args(&[
                        "--layout",
                        layout.to_str().unwrap(),
                        "--range",
                        "10",
                        "30",
                        "--offset-mm",
                        "1.5",
                        "--set",
                        "name=PORT 01",
                        "--output",
                        image.to_str().unwrap(),
                    ]);
                    execute_print(&args, &[]).unwrap();
                    let mut resolved = document.clone();
                    resolved.apply_values(&BTreeMap::from([("name".into(), "PORT 01".into())]));
                    let full = render_layout(
                        &resolved,
                        if dpi == 180 { 76 } else { 150 },
                        dpi,
                        dpi,
                        Page::default(),
                    )
                    .unwrap();
                    let bounds = OutputRange::new(10.0, 30.0)
                        .unwrap()
                        .pixel_bounds(dpi, full.width())
                        .unwrap();
                    let mut expected = LabelBitmap::new(bounds.end - bounds.start, full.height());
                    for x in 0..expected.width() {
                        for y in 0..expected.height() {
                            expected.set_pixel(x, y, full.get_pixel(x + bounds.start, y));
                        }
                    }
                    let expected =
                        ptouch_render::calibration::apply_calibration(&expected, dpi, Some(1.5))
                            .unwrap();
                    assert_eq!(load_export(&image), expected);
                    let mut csv_args = args.clone();
                    csv_args.set.clear();
                    csv_args.csv = Some(csv.to_string_lossy().into_owned());
                    csv_args.output = Some(pattern.to_string_lossy().into_owned());
                    execute_print(&csv_args, &[]).unwrap();
                    assert_eq!(
                        std::fs::read(dir.join("row-1.png")).unwrap(),
                        std::fs::read(&image).unwrap()
                    );
                    assert!(dir.join("row-2.png").exists());
                    assert_eq!(std::fs::read_to_string(&layout).unwrap(), saved);
                }
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn csv_range_error_names_the_short_row_and_keeps_prior_exports() {
        let dir =
            std::env::temp_dir().join(format!("ptouch-range-short-row-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let document = LabelDocument {
            version: 1,
            tape_width_mm: 12,
            dpi: 180,
            font_name: "DejaVuSans".into(),
            font_margin: 0,
            flip_h: false,
            flip_v: false,
            elements: vec![LabelElement::Text {
                content: "{{name}}".into(),
                font_size: Some(8.0),
                align: TextAlign::Left,
                rotation: 0.0,
                flip_h: false,
                flip_v: false,
                text_box: None,
            }],
        };
        let layout = dir.join("rows.ptl");
        let csv = dir.join("rows.csv");
        let pattern = dir.join("out-{n}.png");
        std::fs::write(&layout, document.to_toml_string().unwrap()).unwrap();
        std::fs::write(
            &csv,
            "name\nABCDEFGHIJKLMNOPQRSTUVWXYZABCDEFGHIJKLMNOPQRSTUVWXYZ\nI\n",
        )
        .unwrap();
        let args = batch_args(&[
            "--layout",
            layout.to_str().unwrap(),
            "--csv",
            csv.to_str().unwrap(),
            "--range",
            "0",
            "10",
            "--output",
            pattern.to_str().unwrap(),
        ]);
        let error = execute_print(&args, &[]).unwrap_err().to_string();
        assert!(error.contains("CSV row 2"), "{error}");
        assert!(error.contains("label end"), "{error}");
        assert!(dir.join("out-1.png").exists());
        assert!(!dir.join("out-2.png").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn cropped_usb_and_bluetooth_jobs_use_the_selected_raster_columns() {
        for model in [TestModel::Usb, TestModel::P300Bt, TestModel::P710Bt] {
            let args = batch_args(&["--range", "10", "20"]);
            let labels = [LabelBitmap::new(300, 76), LabelBitmap::new(20, 76)]
                .into_iter()
                .enumerate()
                .map(|(index, bitmap)| {
                    prepare_output(&bitmap, &args, 180)
                        .map_err(|error| format!("CSV row {}: {error}", index + 1).into())
                });
            let mut printer = RecordingPrinter {
                model,
                ..Default::default()
            };
            let error = emit_batch(labels, &args, 128, Some(&mut printer))
                .unwrap_err()
                .to_string();
            assert!(error.contains("CSV row 2"), "{error}");
            let expected = OutputRange::new(10.0, 20.0)
                .unwrap()
                .pixel_bounds(180, 300)
                .unwrap();
            assert_eq!(
                printer.raster_lengths,
                vec![(expected.end - expected.start) as usize]
            );
            assert_eq!(*printer.commands.borrow(), vec![0x1a]);
        }
    }

    #[test]
    fn rich_text_set_and_csv_exports_match_the_shared_renderer() {
        use ptouch_render::styled_text::{StyleSpan, TextStyle};
        let dir = std::env::temp_dir().join(format!("ptouch-rich-text-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for dpi in [180, 360] {
            let mut object = LabelObject::text(
                "{{port}}\nLAN",
                TextBox {
                    x_mm: 5.0,
                    width_mm: 25.0,
                    height_mm: 9.0,
                    ..Default::default()
                },
            );
            if let ObjectContent::Text {
                font_size, styles, ..
            } = &mut object.content
            {
                *font_size = Some(6.0);
                styles.push(StyleSpan {
                    start: 0,
                    end: 1,
                    style: TextStyle {
                        font_size: Some(12.0),
                        bold: true,
                        underline: true,
                        ..Default::default()
                    },
                });
            }
            let doc = LabelDocument {
                version: 4,
                tape_width_mm: 12,
                dpi,
                font_name: "DejaVu Sans".into(),
                font_margin: 0,
                flip_h: false,
                flip_v: false,
                elements: vec![LabelElement::Object(object)],
            };
            let layout = dir.join("rich.ptl");
            let output = dir.join("set.png");
            let csv = dir.join("rows.csv");
            std::fs::write(&layout, doc.to_toml_string().unwrap()).unwrap();
            std::fs::write(&csv, "port\nPORT 01\n网口02\n").unwrap();
            let args = batch_args(&[
                "--layout",
                layout.to_str().unwrap(),
                "--set",
                "port=PORT 01",
                "--output",
                output.to_str().unwrap(),
            ]);
            execute_print(&args, &[]).unwrap();
            let mut resolved =
                LabelDocument::from_toml_str(&doc.to_toml_string().unwrap()).unwrap();
            resolved.apply_values(&BTreeMap::from([("port".into(), "PORT 01".into())]));
            let expected = render_layout(
                &resolved,
                if dpi == 180 { 76 } else { 150 },
                dpi,
                dpi,
                Page::default(),
            )
            .unwrap();
            let actual = load_export(&output);
            assert_eq!(
                (actual.width(), actual.height(), actual.data()),
                (expected.width(), expected.height(), expected.data())
            );
            let batch = dir.join("row-{n}.png");
            let args = batch_args(&[
                "--layout",
                layout.to_str().unwrap(),
                "--csv",
                csv.to_str().unwrap(),
                "--output",
                batch.to_str().unwrap(),
            ]);
            execute_print(&args, &[]).unwrap();
            assert_eq!(
                std::fs::read(dir.join("row-1.png")).unwrap(),
                std::fs::read(output).unwrap()
            );
            assert!(dir.join("row-2.png").exists());
            assert!(
                std::fs::read_to_string(&layout)
                    .unwrap()
                    .contains("version = 6")
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn calibration_profiles_and_direct_offsets_export_the_same_at_each_dpi() {
        let dir = std::env::temp_dir().join(format!("ptouch-calibration-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for dpi in [180, 360] {
            let doc = free_layout_fixture(&dir, dpi);
            let layout = dir.join("source.ptl");
            let profile = dir.join("printer.toml");
            let first = dir.join("profile.png");
            let second = dir.join("offset.png");
            let encoded = doc.to_toml_string().unwrap();
            std::fs::write(&layout, &encoded).unwrap();
            std::fs::write(
                &profile,
                ptouch_render::calibration::PrintCalibration {
                    name: "Desk printer / auto cut".into(),
                    offset_mm: 1.5,
                }
                .to_toml()
                .unwrap(),
            )
            .unwrap();
            for (flag, value, output) in [
                ("--calibration", profile.to_str().unwrap(), &first),
                ("--offset-mm", "1.5", &second),
            ] {
                let args = batch_args(&[
                    "--layout",
                    layout.to_str().unwrap(),
                    "--set",
                    "port=LAN",
                    "--set",
                    "suffix=A",
                    "--output",
                    output.to_str().unwrap(),
                    flag,
                    value,
                ]);
                execute_print(&args, &[]).unwrap();
            }
            let first = load_export(&first);
            let second = load_export(&second);
            assert_eq!(
                (first.width(), first.height(), first.data()),
                (second.width(), second.height(), second.data())
            );
            assert_eq!(std::fs::read_to_string(&layout).unwrap(), encoded);
        }
        let invalid = batch_args(&["--offset-mm", "NaN", "PORT"]);
        assert!(resolve_calibration(&invalid).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v3_saved_layout_set_export_preserves_objects_and_design_dpi() {
        let dir = std::env::temp_dir().join(format!("ptouch-v3-set-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (dpi, height, length) in [(180, 76, 191), (360, 150, 383)] {
            let mut doc = free_layout_fixture(&dir, dpi);
            let layout = dir.join(format!("objects-{dpi}.ptl"));
            let output = dir.join(format!("objects-{dpi}.png"));
            std::fs::write(&layout, doc.to_toml_string().unwrap()).unwrap();
            let args = batch_args(&[
                "--layout",
                layout.to_str().unwrap(),
                "--set",
                "port=LAN1",
                "--set",
                "suffix=-A",
                "--output",
                output.to_str().unwrap(),
            ]);
            execute_print(&args, &[]).unwrap();

            let ObjectContent::Text { content, .. } =
                &mut doc.elements[0].as_object_mut().unwrap().content
            else {
                unreachable!();
            };
            *content = "LAN1-A".into();
            let expected = document::render_document(&doc, height, dpi, &mut TextRenderer::new())
                .unwrap()
                .bitmap
                .unwrap();
            let exported = load_export(&output);
            assert_eq!((exported.width(), exported.height()), (length, height));
            assert_eq!(exported.data(), expected.data());
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v3_csv_export_keeps_later_objects_fixed_when_text_is_empty() {
        let dir = std::env::temp_dir().join(format!("ptouch-v3-csv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut doc = free_layout_fixture(&dir, 360);
        let layout = dir.join("objects.ptl");
        let csv = dir.join("ports.csv");
        let output = dir.join("port-{n}.png");
        std::fs::write(&layout, doc.to_toml_string().unwrap()).unwrap();
        std::fs::write(&csv, "port\nLAN1\n\"\"\n").unwrap();
        let args = batch_args(&[
            "--layout",
            layout.to_str().unwrap(),
            "--csv",
            csv.to_str().unwrap(),
            "--set",
            "port=must-be-overridden",
            "--set",
            "suffix=",
            "--output",
            output.to_str().unwrap(),
        ]);
        execute_print(&args, &[]).unwrap();

        let mut exports = Vec::new();
        for (row, value) in [(1, "LAN1"), (2, "")] {
            let ObjectContent::Text { content, .. } =
                &mut doc.elements[0].as_object_mut().unwrap().content
            else {
                unreachable!();
            };
            *content = value.into();
            let expected =
                document::render_document(&doc, 150, 360, &mut TextRenderer::new()).unwrap();
            // Relative positions depend on each occupied frame, including the
            // blank text and padding, rather than the preceding object's ink.
            assert_eq!(
                expected.bounds.iter().map(|b| b.x).collect::<Vec<_>>(),
                [28, 170, 269, 340]
            );
            let exported = load_export(&dir.join(format!("port-{row}.png")));
            assert_eq!((exported.width(), exported.height()), (383, 150));
            assert_eq!(exported.data(), expected.bitmap.unwrap().data());
            exports.push(exported);
        }
        assert!(!dir.join("port-3.png").exists());
        for y in 0..150 {
            for x in 0..170 {
                assert!(!exports[1].get_pixel(x, y));
            }
            for x in 170..383 {
                assert_eq!(exports[0].get_pixel(x, y), exports[1].get_pixel(x, y));
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn independent_layout_fixture(dir: &Path, dpi: u16) -> LabelDocument {
        let mut doc = free_layout_fixture(dir, dpi);
        let text = doc.elements[0].as_object_mut().unwrap();
        text.rotation = 30.0;
        text.flip_h = false;
        text.content_box = Some(ContentBox {
            width_mm: 6.0,
            height_mm: 2.0,
            offset_x_mm: 2.0,
            offset_y_mm: 0.5,
        });
        let image = doc.elements[1].as_object_mut().unwrap();
        image.frame.y_mm = 3.5;
        image.content_box = Some(ContentBox {
            width_mm: 8.0,
            height_mm: 4.0,
            offset_x_mm: 1.25,
            offset_y_mm: -0.25,
        });
        // Leave the old version and the remaining auto-fit objects intact:
        // saving independent content must promote the document to v4.
        doc
    }

    #[test]
    fn v5_spacing_survives_set_and_csv_and_matches_shared_rendering() {
        let dir = std::env::temp_dir().join(format!("ptouch-v5-spacing-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (dpi, height) in [(180, 76), (360, 150)] {
            let mut object = LabelObject::text(
                "{{port}}\nLAN\nSWITCH",
                TextBox {
                    x_mm: 5.0,
                    width_mm: 20.0,
                    height_mm: 10.0,
                    ..Default::default()
                },
            );
            object.content_box = Some(ContentBox {
                width_mm: 20.0,
                height_mm: 10.0,
                offset_x_mm: 0.0,
                offset_y_mm: 0.0,
            });
            if let ObjectContent::Text {
                font_size,
                line_spacing,
                ..
            } = &mut object.content
            {
                *font_size = Some(6.0);
                *line_spacing = 0.9;
            }
            let doc = LabelDocument {
                version: 4,
                tape_width_mm: 12,
                dpi,
                font_name: "DejaVu Sans".into(),
                font_margin: 0,
                flip_h: false,
                flip_v: false,
                elements: vec![LabelElement::Object(object)],
            };
            let serialized = doc.to_toml_string().unwrap();
            let doc = LabelDocument::from_toml_str(&serialized).unwrap();
            assert_eq!(doc.version, 5);
            let layout = dir.join(format!("spacing-{dpi}.ptl"));
            let csv = dir.join("ports.csv");
            std::fs::write(&layout, &serialized).unwrap();
            std::fs::write(&csv, "port\nPORT1\n\"\"\n").unwrap();
            let batch_output = dir.join(format!("csv-{dpi}-{{n}}.png"));
            execute_print(
                &batch_args(&[
                    "--layout",
                    layout.to_str().unwrap(),
                    "--csv",
                    csv.to_str().unwrap(),
                    "--output",
                    batch_output.to_str().unwrap(),
                ]),
                &[],
            )
            .unwrap();
            for (row, value) in [(1, "PORT1"), (2, "")] {
                let single_output = dir.join(format!("set-{dpi}-{row}.png"));
                execute_print(
                    &batch_args(&[
                        "--layout",
                        layout.to_str().unwrap(),
                        "--set",
                        &format!("port={value}"),
                        "--output",
                        single_output.to_str().unwrap(),
                    ]),
                    &[],
                )
                .unwrap();
                let mut filled = doc.clone();
                filled.apply_values(&std::collections::BTreeMap::from([(
                    "port".into(),
                    value.into(),
                )]));
                let expected =
                    document::render_document(&filled, height, dpi, &mut TextRenderer::new())
                        .unwrap()
                        .bitmap
                        .unwrap();
                assert_eq!(load_export(&single_output).data(), expected.data());
                assert_eq!(
                    load_export(&dir.join(format!("csv-{dpi}-{row}.png"))).data(),
                    expected.data()
                );
            }
            assert_eq!(std::fs::read_to_string(layout).unwrap(), serialized);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v4_saved_layout_set_export_keeps_independent_geometry_at_design_dpi() {
        let dir = std::env::temp_dir().join(format!("ptouch-v4-set-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (dpi, height, length, slot_starts) in [
            (180, 76, 191, [14, 85, 135, 170]),
            (360, 150, 383, [28, 170, 269, 340]),
        ] {
            let original = independent_layout_fixture(&dir, dpi);
            let serialized = original.to_toml_string().unwrap();
            let reopened = LabelDocument::from_toml_str(&serialized).unwrap();
            assert_eq!(reopened.version, 4);
            assert_eq!(reopened.dpi, dpi);
            assert_eq!(reopened.to_toml_string().unwrap(), serialized);
            for (before, after) in original.elements.iter().zip(&reopened.elements) {
                let before = before.as_object().unwrap();
                let after = after.as_object().unwrap();
                assert_eq!(after.frame, before.frame);
                assert_eq!(after.content_box, before.content_box);
                assert_eq!(after.rotation, before.rotation);
                assert_eq!((after.flip_h, after.flip_v), (before.flip_h, before.flip_v));
            }
            let layout = dir.join(format!("independent-{dpi}.ptl"));
            std::fs::write(&layout, reopened.to_toml_string().unwrap()).unwrap();
            let mut previous_geometry = None;
            for (row, value) in ["LAN1", "UPLINK-CONTROL", ""].into_iter().enumerate() {
                let output = dir.join(format!("independent-{dpi}-{row}.png"));
                execute_print(
                    &batch_args(&[
                        "--layout",
                        layout.to_str().unwrap(),
                        "--set",
                        &format!("port={value}"),
                        "--set",
                        "suffix=",
                        "--output",
                        output.to_str().unwrap(),
                    ]),
                    &[],
                )
                .unwrap();

                let mut filled = reopened.clone();
                let ObjectContent::Text { content, .. } =
                    &mut filled.elements[0].as_object_mut().unwrap().content
                else {
                    unreachable!();
                };
                *content = value.into();
                let rendered =
                    document::render_document(&filled, height, dpi, &mut TextRenderer::new())
                        .unwrap();
                assert_eq!(
                    rendered.bounds.iter().map(|b| b.x).collect::<Vec<_>>(),
                    slot_starts
                );
                // A 90-degree independent image remains taller than its slot;
                // loading through the CLI must not revert to v3 containment.
                let image_corners = rendered.content_bounds[1].corners;
                assert!(
                    (image_corners[1][1] - image_corners[0][1]).abs()
                        > rendered.bounds[1].height as f32 * 1.9
                );
                let geometry = (rendered.bounds, rendered.content_bounds);
                if let Some(previous) = &previous_geometry {
                    assert_eq!(&geometry, previous);
                }
                previous_geometry = Some(geometry);
                let exported = load_export(&output);
                assert_eq!((exported.width(), exported.height()), (length, height));
                assert_eq!(exported.data(), rendered.bitmap.unwrap().data());
            }
            // CLI substitution is per output; the saved template stays reusable.
            assert_eq!(std::fs::read_to_string(layout).unwrap(), serialized);
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn v4_csv_empty_value_keeps_transformed_objects_and_saved_template() {
        let dir = std::env::temp_dir().join(format!("ptouch-v4-csv-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let serialized = independent_layout_fixture(&dir, 360)
            .to_toml_string()
            .unwrap();
        let mut doc = LabelDocument::from_toml_str(&serialized).unwrap();
        let layout = dir.join("independent.ptl");
        let csv = dir.join("ports.csv");
        let output = dir.join("port-{n}.png");
        std::fs::write(&layout, &serialized).unwrap();
        std::fs::write(&csv, "port\nLAN1\n\"\"\n").unwrap();
        execute_print(
            &batch_args(&[
                "--layout",
                layout.to_str().unwrap(),
                "--csv",
                csv.to_str().unwrap(),
                "--set",
                "port=must-be-overridden",
                "--set",
                "suffix=",
                "--output",
                output.to_str().unwrap(),
            ]),
            &[],
        )
        .unwrap();

        let mut exports = Vec::new();
        for (row, value) in [(1, "LAN1"), (2, "")] {
            let ObjectContent::Text { content, .. } =
                &mut doc.elements[0].as_object_mut().unwrap().content
            else {
                unreachable!();
            };
            *content = value.into();
            let expected =
                document::render_document(&doc, 150, 360, &mut TextRenderer::new()).unwrap();
            let exported = load_export(&dir.join(format!("port-{row}.png")));
            assert_eq!((exported.width(), exported.height()), (383, 150));
            assert_eq!(exported.data(), expected.bitmap.unwrap().data());
            exports.push(exported);
        }
        assert_ne!(exports[0].data(), exports[1].data());
        for y in 0..150 {
            for x in 0..170 {
                assert!(!exports[1].get_pixel(x, y));
            }
            for x in 170..383 {
                assert_eq!(exports[0].get_pixel(x, y), exports[1].get_pixel(x, y));
            }
        }
        assert!(!dir.join("port-3.png").exists());
        assert_eq!(std::fs::read_to_string(layout).unwrap(), serialized);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn positioned_layout_export_matches_shared_renderer_at_target_dpi() {
        let mut doc =
            LabelDocument::from_toml_str(include_str!("../../../examples/patch-panel.ptl"))
                .unwrap();
        doc.apply_values(&BTreeMap::from([
            ("port1".into(), "LAN1".into()),
            ("port2".into(), String::new()),
            ("port3".into(), "UPLINK".into()),
        ]));
        for dpi in [180, 360] {
            let height = u32::from(dpi) / 180 * 76;
            let cli = render_layout(&doc, height, dpi, dpi, Page::default()).unwrap();
            let shared =
                document::render_document(&doc, height, dpi, &mut TextRenderer::new()).unwrap();
            let expected = shared.bitmap.unwrap();
            assert_eq!(
                cli.width(),
                (41.0 * f64::from(dpi) / 25.4_f64).round() as u32
            );
            assert_eq!(cli.width(), expected.width());
            assert_eq!(cli.height(), expected.height());
            assert_eq!(cli.data(), expected.data());
        }
    }

    #[test]
    fn diagnostic_and_usb_selection_options_are_validated() {
        assert!(matches!(
            Cli::try_parse_from(["ptouch", "doctor", "--json", "--probe"])
                .unwrap()
                .command,
            Commands::Doctor {
                json: true,
                probe: true
            }
        ));
        assert!(Cli::try_parse_from(["ptouch", "info", "--usb", "1:5"]).is_ok());
        assert!(
            Cli::try_parse_from([
                "ptouch",
                "info",
                "--usb",
                "1:5",
                "--bluetooth",
                "AA:BB:CC:DD:EE:FF"
            ])
            .is_err()
        );
        assert!(Cli::try_parse_from(["ptouch", "print", "--job-timeout", "0", "label"]).is_err());
        assert!(
            Cli::try_parse_from([
                "ptouch",
                "print",
                "--job-timeout",
                "900",
                "--usb",
                "1:5",
                "label"
            ])
            .is_ok()
        );
    }

    fn print_matches(argv: &[&str]) -> ArgMatches {
        Cli::command().get_matches_from(argv)
    }

    #[test]
    fn calibration_strips_use_a_whole_uncorrected_label() {
        for strip in ["top", "bottom"] {
            let base = ["ptouch", "print", "--vernier", strip];
            assert!(Cli::try_parse_from(base).is_ok());
            for extra in [
                "text",
                "--offset-mm=1",
                "--chain",
                "--flip-h",
                "--layout=file.ptl",
                "--copies=2",
            ] {
                assert!(Cli::try_parse_from(base.into_iter().chain([extra])).is_err());
            }
        }
    }

    #[test]
    fn incompatible_cutter_requests_fail_before_opening_a_printer() {
        let special = ["ptouch", "print", "--special-tape", "Test"];
        assert!(Cli::try_parse_from(special).is_ok());
        for option in ["--network=192.0.2.10", "--precut", "--half-cut"] {
            assert!(Cli::try_parse_from(special.into_iter().chain([option])).is_err());
        }
        assert!(Cli::try_parse_from(["ptouch", "print", "--half-cut", "--precut", "Test"]).is_ok());
    }

    #[test]
    fn network_selection_is_explicit_and_exclusive() {
        for command in ["info", "print"] {
            let base = ["ptouch", command, "--network", "192.0.2.10"];
            assert!(Cli::try_parse_from(base).is_ok());
            for extra in [
                ["--usb", "1:2"],
                ["--usbprint", "id"],
                ["--bluetooth", "addr"],
            ] {
                assert!(Cli::try_parse_from(base.into_iter().chain(extra)).is_err());
            }
            assert!(Cli::try_parse_from(["ptouch", command, "--network", "bad"]).is_err());
        }
        // `--half-cut` is also supported on USB/Bluetooth TZe models (e.g. PT-E560BT).
        assert!(Cli::try_parse_from(["ptouch", "print", "--half-cut", "Test"]).is_ok());
        let args = batch_args(&[
            "--network",
            "192.0.2.10",
            "--half-cut",
            "--chain",
            "--copies=100",
            "Test",
        ]);
        assert_eq!(
            args.network_job(),
            NetworkJob {
                copies: 100,
                half_cut: true,
                chain: true
            }
        );
        for extra in [
            "--precut",
            "--list-vars",
            "--output=x",
            "--media-width=12",
            "--csv=x",
            "--tape-width=150",
        ] {
            assert!(
                Cli::try_parse_from(["ptouch", "print", "--network", "192.0.2.10", extra]).is_err()
            );
        }
    }

    #[test]
    fn unsupported_network_settings_fail_before_connecting() {
        for extra in [
            "--copies=0",
            "--copies=101",
            "--quality=high",
            "--quality=draft",
        ] {
            let args = batch_args(&["--network", "0.0.0.0", extra, "Test"]);
            let error = execute_print(&args, &[]).unwrap_err();
            assert!(error.to_string().contains("PT-P900W Wi-Fi"));
        }
    }

    #[test]
    fn bluetooth_target_is_accepted_by_info_and_print() {
        let info =
            Cli::try_parse_from(["ptouch", "info", "--bluetooth", "AA:BB:CC:DD:EE:FF"]).unwrap();
        let Commands::Info(info) = info.command else {
            panic!("expected info command");
        };
        assert_eq!(info.bluetooth.as_deref(), Some("AA:BB:CC:DD:EE:FF"));

        let print = Cli::try_parse_from([
            "ptouch",
            "print",
            "--bluetooth",
            "AA:BB:CC:DD:EE:FF",
            "Hello",
        ])
        .unwrap();
        let Commands::Print(print) = print.command else {
            panic!("expected print command");
        };
        assert_eq!(print.bluetooth.as_deref(), Some("AA:BB:CC:DD:EE:FF"));
        assert_eq!(print.text, ["Hello"]);
        assert!(validate_bluetooth_print_options(&print, false, false, false).is_ok());
    }

    #[test]
    fn bluetooth_list_command_is_accepted() {
        Cli::command().debug_assert();
        let cli = Cli::try_parse_from(["ptouch", "bluetooth-list"]).unwrap();
        assert!(matches!(cli.command, Commands::BluetoothList));
    }

    #[test]
    fn p710bt_accepts_finishing_options_and_bounds_jobs() {
        let args = batch_args(&[
            "--bluetooth",
            "AA:BB:CC:DD:EE:FF",
            "--chain",
            "--precut",
            "--job-timeout",
            "12",
        ]);
        assert_eq!(args.timeout, 12);
        assert!(validate_bluetooth_print_options(&args, true, true, false).is_ok());
        let draft = batch_args(&["--quality", "draft"]);
        assert!(validate_bluetooth_print_options(&draft, true, true, false).is_err());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn explicit_bluetooth_open_errors_reach_info_and_print() {
        let Commands::Info(info) = Cli::try_parse_from(["ptouch", "info", "--bluetooth", "bad"])
            .unwrap()
            .command
        else {
            unreachable!()
        };
        let print = batch_args(&["--bluetooth", "bad", "Label"]);
        for result in [execute_info(&info), execute_print(&print, &[])] {
            let error = result.unwrap_err();
            assert!(matches!(
                error.downcast_ref::<PtouchError>(),
                Some(PtouchError::Bluetooth(_))
            ));
        }
    }

    #[test]
    fn e560bt_high_resolution_uses_twice_the_feed_columns() {
        let args = batch_args(&["--quality", "high", "--pad", "9", "--size", "34", "Test"]);
        assert!(validate_bluetooth_print_options(&args, true, true, true).is_ok());
        assert!(validate_bluetooth_print_options(&args, true, true, false).is_err());
        let standard = build_label(&args, 76, false).unwrap();
        let fine = build_label(&args, 76, true).unwrap();
        assert_eq!(fine.height(), standard.height());
        assert!(fine.width().abs_diff(2 * standard.width()) <= 2);
    }

    #[test]
    fn manual_bluetooth_printers_reject_unsupported_options() {
        for option in ["--chain", "--precut", "--quality=high"] {
            let cli = Cli::try_parse_from([
                "ptouch",
                "print",
                "--bluetooth",
                "AA:BB:CC:DD:EE:FF",
                option,
                "Hello",
            ])
            .unwrap();
            let Commands::Print(print) = cli.command else {
                panic!("expected print command");
            };
            assert!(
                matches!(
                    validate_bluetooth_print_options(&print, false, false, false),
                    Err(PtouchError::UnsupportedOperation(_))
                ),
                "option was unexpectedly accepted: {option}"
            );
        }
    }

    #[test]
    fn test_content_flag_ids_resolve() {
        let cmd = Cli::command();
        let print = cmd.find_subcommand("print").expect("print subcommand");
        for id in CONTENT_FLAG_IDS {
            assert!(
                print.get_arguments().any(|a| a.get_id() == *id),
                "content flag id '{}' not found in print args",
                id
            );
        }
    }

    #[test]
    fn test_typed_content_flags_are_reported() {
        let matches = print_matches(&[
            "ptouch", "print", "Hello", "-s", "24", "--flip-h", "-l", "x.ptl",
        ]);
        let ignored = ignored_content_flags(&matches);
        assert!(ignored.contains(&"TEXT".to_string()));
        assert!(ignored.contains(&"--size".to_string()));
        // Underscore ids are shown with hyphens, matching the real flag name.
        assert!(ignored.contains(&"--flip-h".to_string()));
        assert!(!ignored.contains(&"--font".to_string()));
        assert!(!ignored.contains(&"--flip-v".to_string()));
    }

    #[test]
    fn test_defaulted_flags_are_not_reported() {
        // Only --layout is given; defaults (font, align, ...) must not warn.
        let matches = print_matches(&["ptouch", "print", "-l", "x.ptl"]);
        let ignored = ignored_content_flags(&matches);
        assert!(
            ignored.is_empty(),
            "unexpected ignored flags: {:?}",
            ignored
        );
    }

    #[test]
    fn test_parse_set_args_ok() {
        let set = vec!["name=Alice".to_string(), "id=A=1".to_string()];
        let values = parse_set_args(&set).unwrap();
        assert_eq!(values.get("name").map(String::as_str), Some("Alice"));
        // Only the first '=' splits, so values may contain '='.
        assert_eq!(values.get("id").map(String::as_str), Some("A=1"));
    }

    #[test]
    fn test_parse_set_args_rejects_missing_eq() {
        assert!(parse_set_args(&["bogus".to_string()]).is_err());
    }

    #[test]
    fn test_validate_vars_missing_errors() {
        let declared = vec!["name".to_string(), "id".to_string()];
        let provided: BTreeSet<String> = ["name".to_string()].into_iter().collect();
        assert!(validate_vars(&declared, &provided, false).is_err());
        // allow_missing turns the error off.
        assert!(validate_vars(&declared, &provided, true).is_ok());
    }

    #[test]
    fn test_validate_vars_unused_is_ok() {
        let declared = vec!["name".to_string()];
        let provided: BTreeSet<String> = ["name".to_string(), "extra".to_string()]
            .into_iter()
            .collect();
        // "extra" is unused (warns) but not an error.
        assert!(validate_vars(&declared, &provided, false).is_ok());
    }

    #[test]
    fn test_build_row_values_row_overrides_base() {
        let mut base = BTreeMap::new();
        base.insert("name".to_string(), "Default".to_string());
        base.insert("dept".to_string(), "Eng".to_string());
        let headers = vec!["name".to_string(), "id".to_string()];
        let record = vec!["Alice".to_string(), "A001".to_string()];
        let values = build_row_values(&base, &headers, &record);
        assert_eq!(values.get("name").map(String::as_str), Some("Alice")); // row wins
        assert_eq!(values.get("id").map(String::as_str), Some("A001")); // from row
        assert_eq!(values.get("dept").map(String::as_str), Some("Eng")); // base kept
    }

    #[test]
    fn test_output_n_token_replacement() {
        assert_eq!("label-{n}.png".replace("{n}", "3"), "label-3.png");
    }
    #[derive(Clone, Copy, Default)]
    enum TestModel {
        #[default]
        Usb,
        P300Bt,
        P710Bt,
    }

    #[derive(Default)]
    struct RecordingPrinter {
        commands: std::rc::Rc<std::cell::RefCell<Vec<u8>>>,
        precuts: Vec<bool>,
        model: TestModel,
        print_calls: usize,
        fail_print_at: Option<usize>,
        raster_lengths: Vec<usize>,
    }

    impl PrintDevice for RecordingPrinter {
        fn feed_dpi(&self, _args: &PrintArgs) -> u16 {
            180
        }

        fn supports_chain(&self) -> bool {
            !matches!(self.model, TestModel::P300Bt)
        }

        fn print_raster(
            &mut self,
            lines: &[Vec<u8>],
            chain_print: bool,
            args: &PrintArgs,
        ) -> Result<(), PtouchError> {
            let precut = args.precut;
            let half_cut = args.half_cut;
            let special_tape = args.special_tape;
            let quality = args.quality.to_print_quality();
            self.print_calls += 1;
            self.precuts.push(precut);
            self.raster_lengths.push(lines.len());
            if self.fail_print_at == Some(self.print_calls) {
                return Err(PtouchError::Timeout);
            }
            let opts = ptouch_core::protocol::JobOptions {
                media_width: 12,
                chain_print,
                precut,
                half_cut,
                special_tape,
                quality,
                ..Default::default()
            };
            let flags = match self.model {
                TestModel::P710Bt => {
                    device::find_device(device::BROTHER_VENDOR_ID, 0x20af)
                        .unwrap()
                        .flags
                }
                _ => DeviceFlags::NONE,
            };
            let job = ptouch_core::protocol::build_print_job(lines, flags, &opts);
            self.commands.borrow_mut().push(job.last().unwrap()[0]);
            Ok(())
        }
    }

    fn batch_args(flags: &[&str]) -> PrintArgs {
        let mut argv = vec!["ptouch", "print"];
        argv.extend_from_slice(flags);
        let Commands::Print(args) = Cli::try_parse_from(argv).unwrap().command else {
            unreachable!();
        };
        args
    }

    fn blank_labels(
        count: usize,
    ) -> impl Iterator<Item = Result<LabelBitmap, Box<dyn std::error::Error>>> {
        (0..count).map(|_| Ok(LabelBitmap::new(2, 76)))
    }

    fn csv_labels(
        text: &str,
    ) -> impl Iterator<Item = Result<LabelBitmap, Box<dyn std::error::Error>>> + '_ {
        csv::Reader::from_reader(text.as_bytes())
            .into_records()
            .map(|record| {
                let record = record?;
                let mut doc = LabelDocument::from_toml_str(
                    r#"version = 1
                        tape_width_mm = 12
                        font_name = "DejaVu Sans"
                        font_margin = 0
                        [[elements]]
                        type = "text"
                        content = "{{name}}"
                        align = "left"
                        rotation = 0.0"#,
                )?;
                doc.apply_values(&BTreeMap::from([("name".into(), record[0].into())]));
                render_layout(&doc, 76, 180, 180, Page::default())
            })
    }

    #[test]
    fn csv_batch_finalizes_only_the_last_copy_of_the_last_row() {
        for (rows, copies, chain, model, expected) in [
            (0, "1", false, TestModel::Usb, vec![]),
            (1, "1", false, TestModel::Usb, vec![0x1a]),
            (2, "1", false, TestModel::Usb, vec![0x0c, 0x1a]),
            (2, "2", false, TestModel::Usb, vec![0x0c, 0x0c, 0x0c, 0x1a]),
            (2, "2", true, TestModel::Usb, vec![0x0c; 4]),
            (2, "2", false, TestModel::P300Bt, vec![0x1a; 4]),
            (
                2,
                "2",
                false,
                TestModel::P710Bt,
                vec![0x0c, 0x0c, 0x0c, 0x1a],
            ),
            (2, "2", true, TestModel::P710Bt, vec![0x0c; 4]),
        ] {
            let mut args = batch_args(&["--copies", copies]);
            args.chain = chain;
            let mut printer = RecordingPrinter {
                model,
                ..Default::default()
            };
            assert_eq!(
                emit_batch(blank_labels(rows), &args, 128, Some(&mut printer)).unwrap(),
                rows
            );
            assert_eq!(*printer.commands.borrow(), expected);
        }
    }

    #[test]
    fn usb_precut_warnings_distinguish_manual_and_unverified_models() {
        let warning = |pid, args: &[&str]| {
            let device = device::find_device(device::BROTHER_VENDOR_ID, pid).unwrap();
            usb_precut_warning(&batch_args(args), device)
        };
        assert!(warning(0x2074, &["--precut"]).is_none());
        assert!(warning(0x205f, &[]).is_none());
        assert!(warning(0x205f, &["--precut", "-o", "label.png"]).is_none());
        assert!(
            warning(0x205f, &["--precut"])
                .unwrap()
                .contains("unverified")
        );
        for batch in ["--copies=2", "--csv=labels.csv"] {
            let prompt = warning(0x2201, &["--precut", batch]).unwrap();
            assert!(prompt.contains("at each prompt"));
            assert!(
                !warning(0x2201, &["--precut", batch, "--chain"])
                    .unwrap()
                    .contains("at each prompt")
            );
        }
        for pid in [0x202c, 0x20df, 0x2073, 0x20e0, 0x2201] {
            assert!(
                warning(pid, &["--precut"])
                    .unwrap()
                    .contains("manual cutter")
            );
        }
    }

    #[test]
    fn precut_applies_to_each_copy_and_csv_row() {
        for (precut, chain) in [(false, false), (true, false), (true, true)] {
            let mut flags = vec!["--copies", "2"];
            if precut {
                flags.push("--precut");
            }
            if chain {
                flags.push("--chain");
            }
            let args = batch_args(&flags);
            let mut printer = RecordingPrinter::default();
            let rows = csv_labels("name\nAdapters\nCables\n");
            assert_eq!(emit_batch(rows, &args, 128, Some(&mut printer)).unwrap(), 2);
            assert_eq!(printer.precuts, [precut; 4]);
            let last = if chain { 0x0c } else { 0x1a };
            assert_eq!(*printer.commands.borrow(), [0x0c, 0x0c, 0x0c, last]);
        }
    }

    #[test]
    fn csv_and_render_errors_finalize_the_last_valid_usb_row() {
        for input in [
            "name,extra\nAlice,x\n,x\n",
            "name,extra\nAlice,x\nBob,x\n,x\n",
            "name,extra\nAlice,x\nBob\n",
        ] {
            let args = batch_args(&["--copies", "2"]);
            let mut printer = RecordingPrinter::default();
            let error = emit_batch(csv_labels(input), &args, 128, Some(&mut printer)).unwrap_err();
            if input.ends_with("Bob\n") {
                assert!(error.to_string().contains("CSV error"));
            } else {
                assert!(error.to_string().contains("layout produced no output"));
            }
            let commands = printer.commands.borrow();
            assert_eq!(commands.last(), Some(&0x1a));
            assert!(commands[..commands.len() - 1].iter().all(|&c| c == 0x0c));
        }
    }

    #[test]
    fn batch_errors_respect_explicit_chain_and_bluetooth() {
        for (chain, model, expected) in [
            (true, TestModel::Usb, vec![0x0c]),
            (false, TestModel::P300Bt, vec![0x1a]),
            (false, TestModel::P710Bt, vec![0x1a]),
        ] {
            let mut args = batch_args(&[]);
            args.chain = chain;
            let mut printer = RecordingPrinter {
                model,
                ..Default::default()
            };
            assert!(
                emit_batch(
                    csv_labels("name,extra\nAlice,x\n,x\n"),
                    &args,
                    128,
                    Some(&mut printer),
                )
                .is_err()
            );
            assert_eq!(*printer.commands.borrow(), expected);
        }
    }

    #[test]
    fn first_row_error_does_not_feed() {
        let mut printer = RecordingPrinter::default();
        assert!(
            emit_batch(
                csv_labels("name,extra\n,x\n"),
                &batch_args(&[]),
                128,
                Some(&mut printer),
            )
            .is_err()
        );
        assert_eq!(printer.print_calls, 0);
    }

    #[test]
    fn print_failure_takes_precedence_over_the_next_rows_input_error() {
        let mut printer = RecordingPrinter {
            fail_print_at: Some(1),
            ..Default::default()
        };
        let error = emit_batch(
            csv_labels("name,extra\nAlice,x\n,x\n"),
            &batch_args(&[]),
            128,
            Some(&mut printer),
        )
        .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<PtouchError>(),
            Some(PtouchError::Timeout)
        ));
        assert_eq!(printer.print_calls, 1);
    }

    #[test]
    fn printer_failure_does_not_retry_or_send_cleanup() {
        let mut printer = RecordingPrinter {
            fail_print_at: Some(2),
            ..Default::default()
        };
        let error = emit_batch(
            blank_labels(2),
            &batch_args(&["--copies", "2"]),
            128,
            Some(&mut printer),
        )
        .unwrap_err();
        assert!(matches!(
            error.downcast_ref::<PtouchError>(),
            Some(PtouchError::Timeout)
        ));
        assert_eq!(printer.print_calls, 2);
        assert_eq!(*printer.commands.borrow(), vec![0x0c]);
    }

    #[test]
    fn usb_batch_only_looks_one_row_ahead() {
        let mut printer = RecordingPrinter::default();
        let commands = printer.commands.clone();
        let labels = (0usize..4).map(|index| {
            assert_eq!(commands.borrow().len(), index.saturating_sub(1));
            Ok(LabelBitmap::new(2, 76))
        });
        assert_eq!(
            emit_batch(labels, &batch_args(&[]), 128, Some(&mut printer)).unwrap(),
            4
        );
    }

    #[test]
    fn exports_write_each_row_before_reading_the_next() {
        let path =
            std::env::temp_dir().join(format!("ptouch-csv-export-{}.png", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut args = batch_args(&[]);
        args.output = Some(path.to_str().unwrap().to_owned());
        let labels = (0..2).map(|index| {
            if index == 1 {
                assert!(path.exists(), "export waited for another input row");
            }
            Ok(LabelBitmap::new(2, 76))
        });
        assert_eq!(
            emit_batch(labels, &args, 128, None::<&mut RecordingPrinter>).unwrap(),
            2
        );
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn import_command_parses_input_output_and_sheet() {
        let cli = Cli::try_parse_from([
            "ptouch",
            "import",
            "sample.lbx",
            "-o",
            "out.ptl",
            "--sheet",
            "Sheet 2",
        ])
        .unwrap();
        let Commands::Import(args) = cli.command else {
            panic!("expected import command");
        };
        assert_eq!(args.input, "sample.lbx");
        assert_eq!(args.output.as_deref(), Some("out.ptl"));
        assert_eq!(args.sheet.as_deref(), Some("Sheet 2"));
    }
}
