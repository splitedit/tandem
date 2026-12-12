// A screenshot of the main screen, shrunk to laptop size and sent as JPEG: enough for the AI to
// see the layout, a fraction of the cost of a full-size picture. Taken only when you finish
// talking, or when an agent asks to look.
use base64::Engine;

pub const MAX_W: u32 = 1280;

#[cfg(windows)]
pub fn capture_jpeg_b64() -> Result<String, String> {
    use image::{imageops::FilterType, DynamicImage};
    let monitors = xcap::Monitor::all().map_err(|e| e.to_string())?;
    let m = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())
        .ok_or("no screen found")?;
    let img = m.capture_image().map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    let img = if w > MAX_W {
        let nh = (u64::from(h) * u64::from(MAX_W) / u64::from(w.max(1))) as u32;
        image::imageops::resize(&img, MAX_W, nh.max(1), FilterType::Triangle)
    } else {
        img
    };
    let rgb = DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 70)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok(base64::engine::general_purpose::STANDARD.encode(out))
}

#[cfg(not(windows))]
pub fn capture_jpeg_b64() -> Result<String, String> {
    let _ = base64::engine::general_purpose::STANDARD.encode([]);
    Err("Screen capture is Windows only for now".into())
}
