//! QR detection with the Vision framework.

use objc2::AllocAnyThread;
use objc2::rc::{Retained, autoreleasepool};
use objc2_core_video::CVPixelBuffer;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use objc2_vision::{
    VNBarcodeSymbologyQR, VNDetectBarcodesRequest, VNImageRequestHandler, VNRequest,
};

fn run(handler: &VNImageRequestHandler) -> Vec<String> {
    let request = unsafe { VNDetectBarcodesRequest::new() };
    if let Some(qr) = unsafe { VNBarcodeSymbologyQR } {
        unsafe { request.setSymbologies(&NSArray::from_slice(&[qr])) };
    }
    let as_req: &VNRequest = &request;
    if handler
        .performRequests_error(&NSArray::from_slice(&[as_req]))
        .is_err()
    {
        return Vec::new();
    }
    let Some(results) = (unsafe { request.results() }) else {
        return Vec::new();
    };
    results
        .iter()
        .filter_map(|obs| unsafe { obs.payloadStringValue() })
        .map(|s| s.to_string())
        .collect()
}

fn empty_options() -> Retained<NSDictionary<NSString, objc2::runtime::AnyObject>> {
    NSDictionary::new()
}

/// Decode all QR payloads in a camera frame.
pub fn from_pixel_buffer(pb: &CVPixelBuffer) -> Vec<String> {
    autoreleasepool(|_| {
        let handler = unsafe {
            VNImageRequestHandler::initWithCVPixelBuffer_options(
                VNImageRequestHandler::alloc(),
                pb,
                &empty_options(),
            )
        };
        run(&handler)
    })
}

/// Decode all QR payloads in encoded image data (PNG, JPEG, TIFF, HEIC, ...).
pub fn from_image_data(data: &NSData) -> Vec<String> {
    autoreleasepool(|_| {
        let handler = VNImageRequestHandler::initWithData_options(
            VNImageRequestHandler::alloc(),
            data,
            &empty_options(),
        );
        run(&handler)
    })
}

pub fn from_file(path: &str) -> Result<Vec<String>, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {path}: {e}"))?;
    Ok(from_image_data(&NSData::with_bytes(&bytes)))
}
