//! A single local segmentation per image. Only a user action starts this work.
use anyhow::{Result, ensure};
use zigzag::trace::Image;

pub(super) fn native() -> bool {
    #[cfg(target_os = "macos")]
    return objc2::runtime::AnyClass::get(c"VNGenerateForegroundInstanceMaskRequest").is_some();
    #[cfg(not(target_os = "macos"))]
    false
}

/// How much of each pixel is the subject's; `None` when there's no subject
/// to tell from its background (a flat logo that fills the picture, say).
pub(super) fn mask(image: &Image) -> Result<Option<Vec<u8>>> {
    let found = |mask: Vec<u8>| mask.iter().any(|&v| v >= 128).then_some(mask);
    #[cfg(target_os = "macos")]
    if native() {
        return Ok(vision(image)?.and_then(found));
    }
    Ok(found(rembg(image)?))
}

// A fixed local model, with stdin and stdout so the image never needs a file.
// rembg fetches the weights on its first use.
fn rembg(image: &Image) -> Result<Vec<u8>> {
    use anyhow::Context;
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let mut cmd = Command::new(crate::teach::rehearse::program("rembg"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd
        .args(["i", "-m", "u2netp", "-om"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        // (On a Mac, Vision finds the subject from macOS 14; rembg is
        // only there for someone who set it up before then.)
        .context(if cfg!(target_os = "macos") {
            "Finding a picture's subject needs macOS 14 or later"
        } else {
            "Install rembg with CPU and CLI support and add it to PATH"
        })?;
    let written = child.stdin.take().unwrap().write_all(&image.png());
    let output = child.wait_with_output()?;
    ensure!(
        output.status.success(),
        "rembg failed. Check the local u2netp model."
    );
    written?;
    let out = Image::decode(&output.stdout)?;
    ensure!(out.size() == image.size(), "Unexpected mask size");
    Ok(out.rgba().chunks_exact(4).map(|p| p[0]).collect())
}

#[cfg(target_os = "macos")]
#[link(name = "Vision", kind = "framework")]
unsafe extern "C" {}

#[cfg(target_os = "macos")]
fn vision(image: &Image) -> Result<Option<Vec<u8>>> {
    use anyhow::Context;
    use objc2::{
        class, msg_send,
        rc::{Allocated, Retained, autoreleasepool},
        runtime::{AnyClass, AnyObject},
    };
    use objc2_core_foundation::CFRetained;
    use objc2_core_video::*;
    use objc2_foundation::{NSArray, NSData, NSError};
    use std::ptr::NonNull;

    let png = image.png();
    let (w, h) = image.size();
    let (w, h) = (w as usize, h as usize);
    // SAFETY: selectors and ownership follow VNRequestHandler.h and
    // VNObservation.h. The request, handler and result array stay alive
    // until the retained CVPixelBuffer has been produced.
    autoreleasepool(|_| unsafe {
        let class = AnyClass::get(c"VNGenerateForegroundInstanceMaskRequest")
            .context("Requires macOS 14")?;
        let request: Retained<AnyObject> = msg_send![class, new];
        let data = NSData::with_bytes(&png);
        let options: Retained<AnyObject> = msg_send![class!(NSDictionary), new];
        let alloc: Allocated<AnyObject> = msg_send![class!(VNImageRequestHandler), alloc];
        let handler: Retained<AnyObject> =
            msg_send![alloc, initWithData: &*data, options: &*options];
        let requests = NSArray::from_slice(&[&*request]);
        let mut error: *mut NSError = std::ptr::null_mut();
        let ok: bool = msg_send![&*handler, performRequests: &*requests, error: &mut error];
        ensure!(ok, "Vision could not process the image");
        let results: Option<Retained<NSArray<AnyObject>>> = msg_send![&*request, results];
        let Some(obs) = results.and_then(|a| a.firstObject()) else {
            return Ok(None);
        };
        let instances: Retained<AnyObject> = msg_send![&*obs, allInstances];
        let count: usize = msg_send![&*instances, count];
        if count == 0 {
            return Ok(None);
        }
        let raw: *mut CVPixelBuffer = msg_send![&*obs, generateScaledMaskForImageForInstances: &*instances,
            fromRequestHandler: &*handler, error: &mut error];
        let buf =
            CFRetained::from_raw(NonNull::new(raw).context("Vision could not generate a mask")?);
        ensure!(
            CVPixelBufferGetWidth(&buf) == w
                && CVPixelBufferGetHeight(&buf) == h
                && CVPixelBufferGetPixelFormatType(&buf) == kCVPixelFormatType_OneComponent32Float,
            "Unexpected Vision mask format"
        );
        let mut mask = Vec::with_capacity(w * h);
        let flags = CVPixelBufferLockFlags::ReadOnly;
        ensure!(
            CVPixelBufferLockBaseAddress(&buf, flags) == 0,
            "Could not read the Vision mask"
        );
        let base = CVPixelBufferGetBaseAddress(&buf).cast::<u8>();
        let stride = CVPixelBufferGetBytesPerRow(&buf);
        if !base.is_null() && stride >= w * 4 {
            for y in 0..h {
                let row = std::slice::from_raw_parts(base.add(y * stride).cast::<f32>(), w);
                mask.extend(row.iter().map(|v| (v * 255.).round() as u8));
            }
        }
        CVPixelBufferUnlockBaseAddress(&buf, flags);
        ensure!(mask.len() == w * h, "Could not read the Vision mask");
        Ok(Some(mask))
    })
}

#[cfg(all(test, target_os = "macos"))]
#[test]
#[ignore = "requires the system Vision model on macOS 14+"]
fn system_mask() {
    let png = vectorcraft_trace::Raster::from_fn(512, 512, |x, y| {
        if (x as i32 - 256).pow(2) + (y as i32 - 256).pow(2) < 150 * 150 {
            [210, 20, 30, 255]
        } else {
            [255; 4]
        }
    })
    .encode_png();
    let mask = vision(&Image::decode(&png).unwrap()).unwrap().unwrap();
    assert_eq!(mask.len(), 512 * 512);
    assert!(mask[256 * 512 + 256] > 127 && mask[0] < 128);
}

#[cfg(test)]
#[test]
#[ignore = "requires rembg with the u2netp model"]
fn local_rembg_mask() {
    let mask =
        rembg(&Image::decode(include_bytes!("../../../packaging/macos/AppIcon-dark.png")).unwrap())
            .unwrap();
    assert!(mask.iter().any(|&v| v > 127) && mask.iter().any(|&v| v < 128));
}
