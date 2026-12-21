# Rust API and printer protocol

[Project home](../README.md) · [All guides](../README.md#guides)

## Library documentation

Run these commands from the repository root to build the API reference.

```sh
cargo doc -p ptouch-core --features bluetooth --no-deps --open
cargo doc -p ptouch-render --no-deps --open
```

`ptouch_core::PtouchDevice` provides USB access. The CLI and editor enable
the optional `bluetooth` feature on Linux and macOS.
Use `query_info()` on an idle printer to get a `PrinterInfo` snapshot.
It contains the model capabilities, raw status and available tape dimensions.
A USB PT-E550W that does not answer can return a snapshot without status.

## PT-P900W network printing

`ptouch_core::network::NetworkPrinter::probe` reads a status snapshot over SNMP.
Call `check_ready()` before rendering a single label at 360 dpi. Use
`info().tape_width_px` for the printable height and `info().raster_width_px`
for the centered raster lines. `send_label` applies the print head offset and
submits the job over TCP. A successful write cannot confirm physical printing.
Use `send_job` with `ptouch_core::network::NetworkJob` to set `copies` (1 to 100),
`half_cut` and `chain`. The default matches `send_label`. A batch reuses one
compressed raster and one TCP connection under a single transfer deadline.
Probe again for each job. See [Wi-Fi setup and limits](cli.md#pt-p900w-over-wi-fi).

## Bluetooth

After [pairing](bluetooth.md), use an address from `BluetoothDevice::paired_devices()`.

```rust
use ptouch_core::{BluetoothDevice, Result};

fn main() -> Result<()> {
    let mut printer = BluetoothDevice::open("AA:BB:CC:DD:EE:FF")?;
    let info = printer.query_info()?;
    println!("{}: {:?} printable dots", info.model_name, info.tape_width_px);
    printer.close()
}
```

Before printing, call `init()` and render for the installed tape. Use
`raster_width_px()` for the transfer width and `tape_width_px()` for the
printable area. Supply one full-width raster line per column in bottom-to-top dot order.

Call `print_raster` for standard finishing. If `supports_chain()` returns true,
use `print_raster_with_options` for copies in a chain.
Use `print_raster_for_tape` with the status saved during preview
to check that the cassette still matches. After a tape change, initialize again
and render for the new tape. Inspect any unconfirmed output before resubmitting.

The Linux backend uses BlueZ. The PT-P710BT uses RFCOMM channel 1 and waits
for receive readiness. The PT-D610BT uses the Serial Port Profile and waits
for a completion notification.

## macOS Bluetooth

The PT-P300BT uses 16-byte raster lines with 64 printable dots in the center.
Keep the native objects on the main thread. Call `close()` when finished.
Closing assumes exclusive ownership and disconnects the printer's baseband connection.
Apple's baseband close is synchronous. If an asynchronous write never completes,
the failed connection retains one transfer buffer to protect memory still in use.
The connection then closes.

## Project Structure

```
crates/
  ptouch-core/    -- USB, network and Bluetooth transports, protocol, device/tape tables
  ptouch-render/  -- Bitmap, text rendering, image loading, raster
  ptouch-cli/     -- CLI binary
  ptouch-gui/     -- GUI binary (egui)
```

## Protocol references

See the [license and credits](../README.md#license) for the derivation from ptouch-print.
The protocol implementation also uses Brother's command references and the
device behavior documented in these projects.

- [Brother PT-E310BT/PT-E560BT Raster Command Reference](https://download.brother.com/welcome/docp100901/cv_pte3e5_eng_raster_100.pdf)
- [Brother PT-E550W/PT-P750W/PT-P710BT Raster Command Reference](https://download.brother.com/welcome/docp100064/cv_pte550wp750wp710bt_eng_raster_102.pdf)
- [Brother PT-H500/PT-P700/PT-E500 Raster Command Reference](https://download.brother.com/welcome/docp000771/cv_pth500p700e500_eng_raster_111.pdf)
- [Brother PT-P900/P900W/P950NW Raster Command Reference](https://download.brother.com/welcome/docp100407/cv_ptp900_eng_raster_102.pdf)
- [Brother PT-9700PC/PT-9800PCN ESC/P Command Reference](https://download.brother.com/welcome/docp000584/cv_pt9700_eng_escp_103.pdf)
- [printer-driver-ptouch](https://github.com/philpem/printer-driver-ptouch)
- [rasterprynt](https://github.com/boxine/rasterprynt)
- [pyPTouch](https://github.com/amathieson/pyPTouch)
