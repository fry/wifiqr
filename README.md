# WifiQR

Scan a Wi-Fi QR code with the Mac camera (or from the clipboard / a file) and
join the network. If the network is already saved with an old password,
WifiQR can replace the saved entry.

## Build and install

```sh
scripts/bundle.sh             # builds build/WifiQR.app (ad-hoc signed)
scripts/bundle.sh --install   # also copies to ~/Applications and ~/.local/bin/wifiqr
```

With ad-hoc signing, macOS can ask for the camera permission again after each
rebuild. To prevent this, sign with a stable identity:
`SIGN_IDENTITY="My Cert" scripts/bundle.sh`.

## Use

```sh
wifiqr                    # camera window (⌘V or the button pastes from the clipboard)
wifiqr --clipboard        # QR image, copied image file, or WIFI: text on the clipboard
wifiqr --file code.png
wifiqr --payload 'WIFI:T:WPA;S:Net;P:secret;;'
  -n, --dry-run   show the network, do not join (also in the window)
      --replace   always remove the saved network first (admin prompt)
      --stay      camera window: keep scanning after a successful join
```

There are no dialogs. When the camera finds a Wi-Fi code, the camera turns
off, a sound plays, and a large panel shows "Wi-Fi QR code detected —
Joining …" with a spinner. Then the panel shows "Connected" (green) or
"Could not join" (red). After a successful join the window closes after 2 s.
After a failure the camera turns on again after 4 s, and the same code is
tried again after 10 s (60 s if you cancelled the admin prompt). ⌘V retries at
once. The only prompt is the macOS admin password dialog, when a saved network
must be replaced.

Test images are in `testdata/`. Make more with `swift scripts/qrgen.swift`.

## How it works

| Step          | API                                                       | Permission     |
|---------------|-----------------------------------------------------------|----------------|
| Camera        | AVFoundation (`AVCaptureVideoDataOutput`)                 | Camera         |
| QR decode     | Vision (`VNDetectBarcodesRequest`)                        | none           |
| Saved list    | `networksetup -listpreferredwirelessnetworks`             | none           |
| Join          | `networksetup -setairportnetwork <dev> <ssid> <pw>`       | none           |
| Replace saved | `networksetup -removepreferredwirelessnetwork` + delete the `AirPort network password` item in the System keychain | admin (one prompt) |

Join flow:

1. Join with the password from the QR code.
2. If the join fails and the network is saved, remove the saved network and
   its keychain password (admin prompt), and join again.
3. `--replace` does step 2 first.

WifiQR does not use CoreWLAN. A CoreWLAN scan needs Location Services
permission on macOS 14+, and `networksetup` does not. Because of this, WifiQR
cannot read the current SSID (macOS shows `<redacted>`). Success is the
`networksetup` result plus an IPv4 address.

Log (no passwords): `~/Library/Logs/WifiQR.log`.

## Open points to verify (Phase 0)

1. Does `networksetup -setairportnetwork` with a new password replace the
   password that macOS saved before? Test: change the router password, scan the
   new QR code, reboot or toggle Wi-Fi, and check that macOS joins again by itself.
2. Which `networksetup` message does a wrong password give? See the log.
3. Hidden networks (`H:true`).
