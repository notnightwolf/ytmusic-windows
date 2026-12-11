//! App icon at runtime: the embedded YouTube Music logo (see `icon_image.rs`),
//! decoded once on first use and scaled for every use (title bar, taskbar,
//! tray) to exactly the pixel size Windows draws it at. That way Windows does
//! not have to rescale it itself (blurry).

use crate::icon_image::{self, Image};
use std::sync::OnceLock;

fn source() -> &'static Image {
    static SRC: OnceLock<Image> = OnceLock::new();
    SRC.get_or_init(|| icon_image::decode(icon_image::PNG).expect("embedded icon is a valid, square RGBA PNG"))
}

/// RGBA pixels of the icon with edge length `size`.
pub fn rgba(size: u32) -> Vec<u8> {
    let src = source();
    icon_image::resample(&src.rgba, src.size, size)
}

/// Icon edge length in pixels for a logical size in pt (16, 24, 32 …)
/// at the given DPI scale factor.
pub fn px(logical: u32, scale: f64) -> u32 {
    ((logical as f64 * scale).round() as u32).clamp(16, 256)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_png_decodes() {
        let s = source();
        assert_eq!(s.size, 512);
        assert_eq!(s.rgba.len(), 512 * 512 * 4);
    }

    #[test]
    fn sizes() {
        for size in [16, 24, 36, 48, 64, 256] {
            assert_eq!(rgba(size).len(), (size * size * 4) as usize);
        }
        assert_eq!(px(16, 1.0), 16);
        assert_eq!(px(24, 1.5), 36);
        assert_eq!(px(32, 2.0), 64);
    }
}
