//! Pure-Rust uncompressed PNG encoder for visual regression tests and icon/UI snapshot inspection.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::rc::Rc;

pub struct HeadlessPlatform {
    pub window: Rc<slint::platform::software_renderer::MinimalSoftwareWindow>,
}

impl Default for HeadlessPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl HeadlessPlatform {
    pub fn new() -> Self {
        let window = slint::platform::software_renderer::MinimalSoftwareWindow::new(
            slint::platform::software_renderer::RepaintBufferType::NewBuffer,
        );
        Self { window }
    }

    /// Applies the active snapshot scale factor and lays out the window at `width × height`
    /// logical pixels before querying preferred sizes or dispatching logical pointer events.
    pub fn prepare_layout(&self, width: u32, height: u32) {
        let scale = SNAPSHOT_SCALE.with(std::cell::Cell::get).clamp(1, 4);
        self.window
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale as f32,
            });
        self.window
            .set_size(slint::PhysicalSize::new(width * scale, height * scale));
        self.window.draw_if_needed(|_| {});
    }

    pub fn render_to_png(&self, path: &Path, width: u32, height: u32) -> std::io::Result<()> {
        if !snapshot_matches_filter(path) {
            return Ok(());
        }
        let scale = SNAPSHOT_SCALE.with(std::cell::Cell::get);
        self.render_to_png_scaled(path, width, height, scale)?;
        record_snapshot_rendered();
        Ok(())
    }

    pub fn render_to_png_scaled(
        &self,
        path: &Path,
        width: u32,
        height: u32,
        scale: u32,
    ) -> std::io::Result<()> {
        let scale = scale.clamp(1, 4);
        let phys_w = width * scale;
        let phys_h = height * scale;
        self.window
            .dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged {
                scale_factor: scale as f32,
            });
        self.window
            .set_size(slint::PhysicalSize::new(phys_w, phys_h));
        self.window.request_redraw();
        slint::platform::update_timers_and_animations();
        let mut pixels = vec![
            slint::platform::software_renderer::PremultipliedRgbaColor::default();
            (phys_w * phys_h) as usize
        ];
        self.window.draw_if_needed(|renderer| {
            renderer.render(&mut pixels, phys_w as usize);
        });
        let mut rgba = Vec::with_capacity((phys_w * phys_h * 4) as usize);
        for px in pixels {
            if px.alpha == 255 {
                rgba.push(px.red);
                rgba.push(px.green);
                rgba.push(px.blue);
                rgba.push(255);
            } else if px.alpha == 0 {
                rgba.push(0);
                rgba.push(0);
                rgba.push(0);
                rgba.push(0);
            } else {
                let a = px.alpha as u16;
                let r = ((px.red as u16 * 255 + a / 2) / a).min(255) as u8;
                let g = ((px.green as u16 * 255 + a / 2) / a).min(255) as u8;
                let b = ((px.blue as u16 * 255 + a / 2) / a).min(255) as u8;
                rgba.push(r);
                rgba.push(g);
                rgba.push(b);
                rgba.push(px.alpha);
            }
        }
        write_rgba_png(path, phys_w, phys_h, &rgba)
    }
}

thread_local! {
    static SNAPSHOT_SCALE: std::cell::Cell<u32> = const { std::cell::Cell::new(1) };
    static SNAPSHOT_FILTER: std::cell::RefCell<Option<String>> =
        const { std::cell::RefCell::new(None) };
    static SNAPSHOT_RENDERED_COUNT: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static START: std::time::Instant = std::time::Instant::now();
    /// Test clock: while set, Slint's time (animations, timers, `animation-tick()`) moves
    /// only when a test advances it, so motion tests do not depend on machine speed.
    static TEST_TIME: std::cell::Cell<Option<std::time::Duration>> =
        const { std::cell::Cell::new(None) };
}

/// Sets the pixel scale multiplier (`1..=4`) used by [`HeadlessPlatform::render_to_png`].
pub fn set_snapshot_scale(scale: u32) {
    SNAPSHOT_SCALE.with(|cell| cell.set(scale.clamp(1, 4)));
}

/// Sets an optional case-insensitive filename substring filter for headless snapshot renders
/// and resets the rendered snapshot counter.
pub fn set_snapshot_filter(filter: Option<&str>) {
    let normalized = filter
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_ascii_lowercase);
    SNAPSHOT_FILTER.with(|cell| *cell.borrow_mut() = normalized);
    SNAPSHOT_RENDERED_COUNT.with(|cell| cell.set(0));
}

/// Increments the count of PNGs rendered during the active snapshot run.
pub fn record_snapshot_rendered() {
    SNAPSHOT_RENDERED_COUNT.with(|cell| cell.set(cell.get() + 1));
}

/// Returns how many PNGs were rendered since the last [`set_snapshot_filter`] call.
pub fn snapshot_rendered_count() -> usize {
    SNAPSHOT_RENDERED_COUNT.with(std::cell::Cell::get)
}

/// Returns true when `path` should be rendered under the active snapshot filter.
pub fn snapshot_matches_filter(path: &Path) -> bool {
    SNAPSHOT_FILTER.with(|cell| {
        let borrowed = cell.borrow();
        let Some(filter) = borrowed.as_deref() else {
            return true;
        };
        path.file_name()
            .and_then(|name| name.to_str())
            .map(|name| name.to_ascii_lowercase().contains(filter))
            .unwrap_or(false)
    })
}

/// Stops Slint's clock on this thread at its current time; see [`advance_test_time`].
pub fn use_test_time() {
    let now = START.with(|start| start.elapsed());
    TEST_TIME.with(|time| time.set(Some(now)));
}

/// Moves the stopped test clock forward. Panics if `use_test_time` was not called on this
/// thread: without it no time would pass and a motion test would compare one moment twice.
pub fn advance_test_time(by: std::time::Duration) {
    TEST_TIME.with(|time| {
        let now = time
            .get()
            .expect("call use_test_time before advancing the test clock");
        time.set(Some(now + by));
    });
}

impl slint::platform::Platform for HeadlessPlatform {
    fn create_window_adapter(
        &self,
    ) -> Result<Rc<dyn slint::platform::WindowAdapter>, slint::PlatformError> {
        Ok(self.window.clone())
    }

    fn duration_since_start(&self) -> std::time::Duration {
        TEST_TIME
            .with(|time| time.get())
            .unwrap_or_else(|| START.with(|start| start.elapsed()))
    }
}

pub fn write_rgba_png(path: &Path, width: u32, height: u32, rgba: &[u8]) -> std::io::Result<()> {
    assert_eq!(rgba.len(), (width as usize) * (height as usize) * 4);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }

    let mut raw_scanlines = Vec::with_capacity((width as usize * 4 + 1) * height as usize);
    for y in 0..height as usize {
        raw_scanlines.push(0u8); // Filter type 0 (None)
        let row_start = y * (width as usize) * 4;
        raw_scanlines.extend_from_slice(&rgba[row_start..row_start + (width as usize) * 4]);
    }

    // Wrap raw_scanlines in valid zlib stream using uncompressed DEFLATE blocks (BTYPE=00)
    let mut zlib = Vec::with_capacity(raw_scanlines.len() + 64);
    zlib.push(0x78); // CMF (Deflate, 32K window)
    zlib.push(0x01); // FLG (No dict, check bits)

    let chunks: Vec<&[u8]> = raw_scanlines.chunks(65535).collect();
    for (i, chunk) in chunks.iter().enumerate() {
        let is_last = i + 1 == chunks.len();
        zlib.push(if is_last { 0x01 } else { 0x00 });
        let len = chunk.len() as u16;
        let nlen = !len;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&nlen.to_le_bytes());
        zlib.extend_from_slice(chunk);
    }
    let adler = adler32(&raw_scanlines);
    zlib.extend_from_slice(&adler.to_be_bytes());

    let mut out = Vec::with_capacity(zlib.len() + 128);
    // PNG Signature
    out.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    // IHDR
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.push(8); // bit depth
    ihdr.push(6); // color type 6 = RGBA
    ihdr.push(0); // compression
    ihdr.push(0); // filter
    ihdr.push(0); // interlace
    write_png_chunk(&mut out, b"IHDR", &ihdr);

    // IDAT
    write_png_chunk(&mut out, b"IDAT", &zlib);

    // IEND
    write_png_chunk(&mut out, b"IEND", &[]);

    let mut file = fs::File::create(path)?;
    file.write_all(&out)?;
    Ok(())
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let mut crc_input = Vec::with_capacity(4 + data.len());
    crc_input.extend_from_slice(chunk_type);
    crc_input.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_input).to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + byte as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    !crc
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FilterResetGuard;

    impl Drop for FilterResetGuard {
        fn drop(&mut self) {
            set_snapshot_filter(None);
        }
    }

    #[test]
    fn snapshot_filter_matches_case_insensitive_filename_substring() {
        let _guard = FilterResetGuard;
        set_snapshot_filter(None);
        assert_eq!(snapshot_rendered_count(), 0);
        assert!(snapshot_matches_filter(Path::new(
            "target/snapshots/calendar-dark.png"
        )));

        set_snapshot_filter(Some("Winter"));
        assert!(snapshot_matches_filter(Path::new(
            "target/snapshots/calendar-winter-dark.png"
        )));
        assert!(!snapshot_matches_filter(Path::new(
            "target/snapshots/settings-app-light.png"
        )));
        record_snapshot_rendered();
        assert_eq!(snapshot_rendered_count(), 1);

        // Blank filter clears filtering and resets the rendered counter.
        set_snapshot_filter(Some("   "));
        assert_eq!(snapshot_rendered_count(), 0);
        assert!(snapshot_matches_filter(Path::new(
            "target/snapshots/settings-app-light.png"
        )));
    }
}
