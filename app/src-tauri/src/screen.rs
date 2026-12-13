// A screenshot of the display the agent's window is on, shrunk and sent as JPEG: enough for the AI
// to see the layout, a fraction of the cost of a full-size picture. Taken when you finish talking,
// or when an agent asks to look.
use base64::Engine;

/// Widest the picture is sent. Wider means small buttons stay readable, so the AI points more
/// accurately; narrower means a quicker upload.
pub const MAX_W: u32 = 1400;

/// The picture for planning: the display the mouse is on.
pub fn capture_jpeg_b64() -> Result<String, String> {
    capture_at(crate::input::cursor_pos()).map(|(b64, _, _)| b64)
}

/// A screenshot of the display that holds `point` (the main display when there is no point), plus
/// how much it was shrunk and where that display's top left corner is on the whole desktop. A point
/// (x, y) in the picture is the real screen point (origin.0 + x * scale, origin.1 + y * scale), so
/// a click lands where the AI pointed, on any display.
#[cfg(windows)]
pub fn capture_at(point: Option<(i32, i32)>) -> Result<(String, f64, (i32, i32)), String> {
    use image::{imageops::FilterType, DynamicImage};
    let m = match point.and_then(|(x, y)| xcap::Monitor::from_point(x, y).ok()) {
        Some(m) => m,
        None => {
            let monitors = xcap::Monitor::all().map_err(|e| e.to_string())?;
            monitors
                .iter()
                .find(|m| m.is_primary().unwrap_or(false))
                .or_else(|| monitors.first())
                .cloned()
                .ok_or("no screen found")?
        }
    };
    let origin = (m.x().unwrap_or(0), m.y().unwrap_or(0));
    let img = m.capture_image().map_err(|e| e.to_string())?;
    let (w, h) = img.dimensions();
    note_once(&format!(
        "screen: display {w}x{h} at {},{} (system scale {:.0}%), pictures are shrunk to {MAX_W} wide",
        origin.0,
        origin.1,
        m.scale_factor().unwrap_or(1.0) * 100.0
    ));
    let scale = if w > MAX_W { f64::from(w) / f64::from(MAX_W) } else { 1.0 };
    let img = if w > MAX_W {
        let nh = (u64::from(h) * u64::from(MAX_W) / u64::from(w.max(1))) as u32;
        image::imageops::resize(&img, MAX_W, nh.max(1), FilterType::Triangle)
    } else {
        img
    };
    let rgb = DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 60)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok((base64::engine::general_purpose::STANDARD.encode(out), scale, origin))
}

/// Writes a line to the log the first time only, so the log says what the screen looks like
/// without repeating it every step.
#[cfg(windows)]
fn note_once(line: &str) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    if !DONE.swap(true, Ordering::Relaxed) {
        crate::live::note(line);
    }
}

/// The main display's size and scale as the screenshot tool sees it, for the mouse self-test.
#[cfg(windows)]
pub fn main_display() -> Option<(u32, u32, f32)> {
    let monitors = xcap::Monitor::all().ok()?;
    let m = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())?;
    Some((m.width().ok()?, m.height().ok()?, m.scale_factor().unwrap_or(1.0)))
}

#[cfg(not(windows))]
pub fn capture_at(_point: Option<(i32, i32)>) -> Result<(String, f64, (i32, i32)), String> {
    let _ = base64::engine::general_purpose::STANDARD.encode([]);
    Err("Screen capture is Windows only for now".into())
}
