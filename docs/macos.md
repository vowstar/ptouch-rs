# macOS setup

[Project home](../README.md) · [All guides](../README.md#guides)

## Install the editor

[Download the Apple silicon app](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-gui-macos-arm64.app.zip).
The editor uses OpenGL 2.0 or later.

Extract `ptouch-gui-macos-arm64.app.zip`, move `ptouch-gui.app` to Applications,
and open it.

The app is not notarized. If macOS blocks it, follow
[Apple's instructions for opening an app from an unidentified developer](https://support.apple.com/en-us/102445).
The Open Anyway option is in System Settings, Privacy & Security, when available.
For a managed Mac, contact your administrator if this option is unavailable.

If macOS reports that the app is damaged, download it again and compare it with
the release's `SHA256SUMS`. A matching checksum confirms the downloaded bytes,
but does not grant permission to run the app. Include the exact message when
reporting an installation problem.

## USB

The prebuilt app includes libusb. Connect a supported printer by USB, open the
label editor and click Refresh. The app selects the model's USB settings
automatically. No Brother driver, Homebrew package or system print queue is
required for this connection.

If claiming the device fails with a busy or access error, make sure the
printer is not added as a print queue in System Settings.

PT-E720BT USB printing with 24 mm laminated tape and automatic cutting was
[confirmed on Apple silicon](https://github.com/vowstar/ptouch-rs/issues/49#issuecomment-6564949140)
with v0.15.0.

## Bluetooth

For the PT-P300BT, follow the [pairing and tape instructions](bluetooth.md#macos).

## Command line

Download [ptouch for Apple silicon](https://github.com/vowstar/ptouch-rs/releases/latest/download/ptouch-macos-arm64).
In the download directory, make the file executable and check its version.

```sh
chmod +x ./ptouch-macos-arm64
./ptouch-macos-arm64 --version
```

Use `./ptouch-macos-arm64` in place of `ptouch` in the [CLI guide](cli.md).
