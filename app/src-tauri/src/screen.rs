// A screenshot of the display the agent's window is on, shrunk and sent as JPEG: enough for the AI
// to see the layout, a fraction of the cost of a full-size picture. Taken when you finish talking,
// or when an agent asks to look.
use base64::Engine;

/// Widest the picture is sent. Wider means small buttons stay readable, so the AI points more
/// accurately; narrower means a quicker upload.
pub const MAX_W: u32 = 1200;

/// The picture for planning: the display the mouse is on.
pub fn capture_jpeg_b64() -> Result<String, String> {
    capture_at(crate::input::cursor_pos()).map(|(b64, _, _)| b64)
}

/// The picture is also boiled down to a coarse grid of brightness values (GRID_W x GRID_H), so two
/// screenshots can be compared cheaply: how many parts of the screen look different?
pub const GRID_W: u32 = 32;
pub const GRID_H: u32 = 18;

/// How many cells of the grid differ clearly between two screenshots. A mouse pointer or a small
/// label moving changes one or two; a menu opening, a page loading or a drawing appearing changes
/// many more.
#[allow(dead_code)] // used by the agent loop on Windows
pub fn cells_changed(a: &[u8], b: &[u8]) -> usize {
    if a.len() != b.len() {
        return (GRID_W * GRID_H) as usize;
    }
    a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 8).count()
}

/// A screenshot of the display that holds `point` (the main display when there is no point), plus
/// how much it was shrunk and where that display's top left corner is on the whole desktop. A point
/// (x, y) in the picture is the real screen point (origin.0 + x * scale, origin.1 + y * scale), so
/// a click lands where the AI pointed, on any display.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub fn capture_at(point: Option<(i32, i32)>) -> Result<(String, f64, (i32, i32)), String> {
    capture_grid(point).map(|(b64, scale, origin, _)| (b64, scale, origin))
}

/// The one set of numbers the AI works in: pixels of the shrunk picture of the display that holds
/// `point`, with 0,0 at that display's top left. Returns (scale, origin x, origin y): a picture point
/// (x, y) is the real screen point (ox + x * scale, oy + y * scale). The controls list, the history of
/// clicks and the screenshot all use it, so a number read from one fits the others. (Mixing real
/// screen pixels in the list with shrunk picture pixels sent clicks 1.6 times too far right and down.)
#[cfg(windows)]
pub fn view_at(point: (i32, i32)) -> (f64, i32, i32) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromPoint, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    unsafe {
        let mon = MonitorFromPoint(POINT { x: point.0, y: point.1 }, MONITOR_DEFAULTTONEAREST);
        let mut info = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if mon.is_invalid() || !GetMonitorInfoW(mon, &mut info).as_bool() {
            return (1.0, 0, 0);
        }
        let r = info.rcMonitor;
        let w = (r.right - r.left).max(1) as u32;
        let scale = if w > MAX_W { f64::from(w) / f64::from(MAX_W) } else { 1.0 };
        (scale, r.left, r.top)
    }
}

#[cfg(not(windows))]
pub fn view_at(point: (i32, i32)) -> (f64, i32, i32) {
    let Ok(m) = xcap::Monitor::from_point(point.0, point.1) else { return (1.0, 0, 0) };
    let (ox, oy) = (m.x().unwrap_or(0), m.y().unwrap_or(0));
    let w = m.width().unwrap_or(1).max(1);
    // The picture's width in pixels: on a Mac, points times the display's scale.
    let px = if cfg!(target_os = "macos") { (f64::from(w) * f64::from(m.scale_factor().unwrap_or(1.0))).round() as u32 } else { w };
    (f64::from(w) / f64::from(px.min(MAX_W).max(1)), ox, oy)
}

/// The same, plus the coarse brightness grid used to tell whether the screen changed.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub fn capture_grid(point: Option<(i32, i32)>) -> Result<(String, f64, (i32, i32), Vec<u8>), String> {
    use image::{imageops::FilterType, DynamicImage};
    // Incognito shield: no picture while a private window or a password manager is in front.
    if crate::privacy::private_window(crate::input::foreground()) {
        return Err(crate::privacy::SKIPPED.into());
    }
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
    // A Mac picture has the display's real pixels (twice the points on a Retina screen) while the
    // mouse uses points, so the scale goes from picture pixels to points.
    #[cfg(target_os = "macos")]
    let scale = f64::from(m.width().unwrap_or(w)) / f64::from(w.min(MAX_W).max(1));
    let img = if w > MAX_W {
        let nh = (u64::from(h) * u64::from(MAX_W) / u64::from(w.max(1))) as u32;
        image::imageops::resize(&img, MAX_W, nh.max(1), FilterType::Triangle)
    } else {
        img
    };
    let grid: Vec<u8> = image::imageops::resize(&img, GRID_W, GRID_H, FilterType::Triangle)
        .pixels()
        .map(|p| ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8)
        .collect();
    let rgb = DynamicImage::ImageRgba8(img).to_rgb8();
    let mut out = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 55)
        .encode_image(&rgb)
        .map_err(|e| e.to_string())?;
    Ok((base64::engine::general_purpose::STANDARD.encode(out), scale, origin, grid))
}

/// A tiny brightness picture (8x8) of the 24x24 pixels around a point: enough to tell later whether the
/// same button is still drawn there, too small to show anything private. Used by learn mode (teach.rs).
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub fn patch_at(x: i32, y: i32) -> Option<Vec<u8>> {
    use image::imageops::FilterType;
    let m = xcap::Monitor::from_point(x, y).ok()?;
    let (ox, oy) = (m.x().unwrap_or(0), m.y().unwrap_or(0));
    let img = m.capture_image().ok()?;
    let (w, h) = img.dimensions();
    let (cx, cy) = (x - ox, y - oy);
    // A Mac picture has real pixels; the point is in points.
    #[cfg(target_os = "macos")]
    let (cx, cy) = {
        let sf = f64::from(w) / f64::from(m.width().unwrap_or(w).max(1));
        ((f64::from(cx) * sf) as i32, (f64::from(cy) * sf) as i32)
    };
    if cx < 12 || cy < 12 || cx + 12 > w as i32 || cy + 12 > h as i32 {
        return None;
    }
    let crop = image::imageops::crop_imm(&img, (cx - 12) as u32, (cy - 12) as u32, 24, 24).to_image();
    let small = image::imageops::resize(&crop, 8, 8, FilterType::Triangle);
    Some(small.pixels().map(|p| ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8).collect())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub fn patch_at(_x: i32, _y: i32) -> Option<Vec<u8>> {
    None
}

/// Only the coarse brightness grid of the display that holds `point`: no picture is encoded, so it
/// is cheap enough to take every 100 ms while waiting for the screen to react to a click.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
pub fn grid_at(point: (i32, i32)) -> Option<Vec<u8>> {
    use image::imageops::FilterType;
    let m = xcap::Monitor::from_point(point.0, point.1).ok()?;
    let img = m.capture_image().ok()?;
    let small = image::imageops::resize(&img, GRID_W * 4, GRID_H * 4, FilterType::Nearest);
    let grid = image::imageops::resize(&small, GRID_W, GRID_H, FilterType::Triangle);
    Some(grid.pixels().map(|p| ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8).collect())
}

/// Waits until the screen under the mouse has reacted to a click or key: it is checked every 100 ms,
/// and the wait ends once it changed and then held still for 0.2 s, or after 0.7 s with no change at
/// all (it changed before the first look, or nothing needed redrawing), or after `max_ms`. Returns how
/// long it waited and whether anything changed.
pub fn wait_change(max_ms: u64, cancelled: &dyn Fn() -> bool) -> (u64, bool) {
    let started = std::time::Instant::now();
    let point = crate::input::cursor_pos().unwrap_or((0, 0));
    let Some(first) = grid_at(point) else {
        // No way to look: a short fixed wait.
        let mut left = max_ms.min(800);
        while left > 0 && !cancelled() {
            let d = left.min(100);
            std::thread::sleep(std::time::Duration::from_millis(d));
            left -= d;
        }
        return (started.elapsed().as_millis() as u64, false);
    };
    let mut prev = first.clone();
    let mut changed = false;
    let mut still = 0;
    while (started.elapsed().as_millis() as u64) < max_ms && !cancelled() {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let Some(now) = grid_at(point) else { break };
        if cells_changed(&first, &now) >= 3 {
            changed = true;
        }
        still = if cells_changed(&prev, &now) < 2 { still + 1 } else { 0 };
        if changed && still >= 2 {
            break;
        }
        if !changed && started.elapsed().as_millis() >= 700 {
            break;
        }
        prev = now;
    }
    (started.elapsed().as_millis() as u64, changed)
}

/// Writes a line to the log the first time only, so the log says what the screen looks like
/// without repeating it every step.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
fn note_once(line: &str) {
    use std::sync::atomic::{AtomicBool, Ordering};
    static DONE: AtomicBool = AtomicBool::new(false);
    if !DONE.swap(true, Ordering::Relaxed) {
        crate::live::note(line);
    }
}

/// The main display's size and scale as the screenshot tool sees it, for the mouse self-test.
#[cfg(any(windows, target_os = "macos", target_os = "linux"))]
#[allow(dead_code)]
pub fn main_display() -> Option<(u32, u32, f32)> {
    let monitors = xcap::Monitor::all().ok()?;
    let m = monitors
        .iter()
        .find(|m| m.is_primary().unwrap_or(false))
        .or_else(|| monitors.first())?;
    Some((m.width().ok()?, m.height().ok()?, m.scale_factor().unwrap_or(1.0)))
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub fn grid_at(_point: (i32, i32)) -> Option<Vec<u8>> {
    None
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
pub fn capture_at(_point: Option<(i32, i32)>) -> Result<(String, f64, (i32, i32)), String> {
    let _ = base64::engine::general_purpose::STANDARD.encode([]);
    Err("Screen capture is Windows only for now".into())
}

#[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
#[allow(dead_code)]
pub fn capture_grid(_point: Option<(i32, i32)>) -> Result<(String, f64, (i32, i32), Vec<u8>), String> {
    Err("Screen capture is Windows only for now".into())
}
