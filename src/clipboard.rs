//! Read a Wi-Fi QR code from the clipboard: payload text, an image, or a
//! copied image file (Finder).

use objc2_app_kit::{
    NSPasteboard, NSPasteboardTypeFileURL, NSPasteboardTypePNG, NSPasteboardTypeString,
    NSPasteboardTypeTIFF,
};
use objc2_foundation::NSURL;

use crate::{decode, qr};

/// Returns the first Wi-Fi payload found on the clipboard.
pub fn read_wifi_payload() -> Result<String, String> {
    let pb = NSPasteboard::generalPasteboard();

    // 1. A file copied in Finder.
    if let Some(url) = pb.stringForType(unsafe { NSPasteboardTypeFileURL })
        && let Some(url) = NSURL::URLWithString(&url)
        && let Some(path) = url.path()
    {
        let found = decode::from_file(&path.to_string())?;
        return first_wifi(found).ok_or_else(|| "copied file has no Wi-Fi QR code".into());
    }

    // 2. Image data (screenshot to clipboard, copied image).
    for ty in [unsafe { NSPasteboardTypePNG }, unsafe {
        NSPasteboardTypeTIFF
    }] {
        if let Some(data) = pb.dataForType(ty) {
            if let Some(p) = first_wifi(decode::from_image_data(&data)) {
                return Ok(p);
            }
            return Err("clipboard image has no Wi-Fi QR code".into());
        }
    }

    // 3. The raw payload as text.
    if let Some(s) = pb.stringForType(unsafe { NSPasteboardTypeString }) {
        let s = s.to_string();
        if qr::is_wifi_payload(&s) {
            return Ok(s.trim().to_string());
        }
    }

    Err("clipboard has no Wi-Fi QR code (no image, file or WIFI: text)".into())
}

pub fn first_wifi(payloads: Vec<String>) -> Option<String> {
    payloads.into_iter().find(|p| qr::is_wifi_payload(p))
}
