//! Source image of the app icon and high-quality downscaling.
//!
//! Included at runtime by `icon.rs` (window, taskbar, tray) AND at build time by
//! `build.rs` (multi-size .ico for the .exe icon in Explorer), so both produce
//! exactly the same pixels.
//!
//! Filter: Lanczos-3, stretched by the downscaling factor. Sharper than plain
//! area averaging; the slight overshoot at hard edges is clamped. Computed with
//! premultiplied alpha so transparent edges do not get dark fringes.

use std::f64::consts::PI;
use std::io::Cursor;

/// The YouTube Music logo (512×512 RGBA, from the web app manifest of music.youtube.com).
pub const PNG: &[u8] = include_bytes!("../assets/icon/ytmusic-512.png");

pub struct Image {
    pub size: u32,
    pub rgba: Vec<u8>,
}

/// Decodes a square PNG to 8-bit RGBA.
pub fn decode(bytes: &[u8]) -> Option<Image> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    buf.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba || info.width != info.height {
        return None;
    }
    Some(Image {
        size: info.width,
        rgba: buf,
    })
}

const LOBES: f64 = 3.0;

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-9 {
        1.0
    } else {
        (PI * x).sin() / (PI * x)
    }
}

fn lanczos(x: f64) -> f64 {
    if x.abs() < LOBES {
        sinc(x) * sinc(x / LOBES)
    } else {
        0.0
    }
}

/// For every target column/row: (source index, weight) pairs, weights normalized to 1.
fn weights(n: usize, m: usize) -> Vec<Vec<(usize, f64)>> {
    let ratio = n as f64 / m as f64;
    let scale = ratio.max(1.0); // stretch the kernel when downscaling (low-pass)
    let support = LOBES * scale;
    (0..m)
        .map(|i| {
            let center = (i as f64 + 0.5) * ratio;
            let lo = (center - support).floor().max(0.0) as usize;
            let hi = ((center + support).ceil() as usize).min(n);
            let mut w: Vec<(usize, f64)> = (lo..hi)
                .map(|j| (j, lanczos((j as f64 + 0.5 - center) / scale)))
                .filter(|&(_, k)| k != 0.0)
                .collect();
            let sum: f64 = w.iter().map(|&(_, k)| k).sum();
            w.iter_mut().for_each(|(_, k)| *k /= sum);
            w
        })
        .collect()
}

/// Scales a square RGBA image with edge length `from` to `to`.
pub fn resample(src: &[u8], from: u32, to: u32) -> Vec<u8> {
    let (n, m) = (from as usize, to as usize);
    if n == m {
        return src.to_vec();
    }
    let w = weights(n, m);

    // Premultiply (values 0..1)
    let pre: Vec<[f64; 4]> = src
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            let a = p[3] as f64 / 255.0;
            [
                p[0] as f64 / 255.0 * a,
                p[1] as f64 / 255.0 * a,
                p[2] as f64 / 255.0 * a,
                a,
            ]
        })
        .collect();

    // Horizontal: n×n -> m×n
    let mut tmp = vec![[0.0f64; 4]; m * n];
    for y in 0..n {
        for (x, wx) in w.iter().enumerate() {
            let mut acc = [0.0; 4];
            for &(sx, k) in wx {
                let p = pre[y * n + sx];
                (0..4).for_each(|c| acc[c] += p[c] * k);
            }
            tmp[y * m + x] = acc;
        }
    }

    // Vertical: m×n -> m×m, then clamp the overshoot and un-premultiply
    let mut out = Vec::with_capacity(m * m * 4);
    for wy in &w {
        for x in 0..m {
            let mut acc = [0.0; 4];
            for &(sy, k) in wy {
                let p = tmp[sy * m + x];
                (0..4).for_each(|c| acc[c] += p[c] * k);
            }
            let a = acc[3].clamp(0.0, 1.0);
            let un = |v: f64| {
                if a > 0.0 {
                    ((v.clamp(0.0, a) / a) * 255.0).round() as u8
                } else {
                    0
                }
            };
            out.extend_from_slice(&[un(acc[0]), un(acc[1]), un(acc[2]), (a * 255.0).round() as u8]);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_flat_color() {
        // A flat opaque color stays exact, even with an odd factor.
        let src: Vec<u8> = (0..9 * 9).flat_map(|_| [200, 10, 50, 255]).collect();
        let out = resample(&src, 9, 4);
        assert_eq!(out.len(), 4 * 4 * 4);
        assert!(out.chunks(4).all(|p| p == [200, 10, 50, 255]));
    }

    #[test]
    fn no_dark_fringe() {
        // Red next to transparent: the color stays red, only alpha falls off.
        let src: Vec<u8> = (0..8 * 8)
            .flat_map(|i| if i % 8 < 4 { [255, 0, 0, 255] } else { [0, 0, 0, 0] })
            .collect();
        let out = resample(&src, 8, 4);
        for p in out.chunks(4).filter(|p| p[3] > 0) {
            assert_eq!(&p[..3], &[255, 0, 0]);
        }
    }
}
