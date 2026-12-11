//! Windows: embeds the YouTube Music logo as an icon resource in the .exe
//! (icon in Explorer, on the desktop, in shortcuts and pinned apps) and sets
//! the version info ("YouTube Music" in Task Manager).
//!
//! The .ico file is generated at build time from `assets/icon/ytmusic-512.png`
//! with the same code (`src/icon_image.rs`) the app uses at runtime for the
//! window and tray. It contains all common sizes from 100 % to 300 % scaling,
//! so Windows finds an exact image for every view and never has to rescale.

#[allow(dead_code)]
#[path = "src/icon_image.rs"]
mod icon_image;

use std::{env, fs, path::PathBuf};

/// 16/24/32/48 pt at 100–300 % plus the Explorer views (64–256).
const ICO_SIZES: &[u32] = &[
    16, 20, 24, 28, 32, 36, 40, 48, 56, 60, 64, 72, 80, 96, 128, 144, 192, 256,
];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon_image.rs");
    println!("cargo:rerun-if-changed=assets/icon/ytmusic-512.png");

    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }

    let src = icon_image::decode(icon_image::PNG).expect("assets/icon/ytmusic-512.png is not a valid RGBA PNG");
    let ico_path = PathBuf::from(env::var("OUT_DIR").unwrap()).join("ytmusic.ico");
    fs::write(&ico_path, build_ico(&src)).expect("could not write ytmusic.ico");

    let mut res = winresource::WindowsResource::new();
    res.set_icon(ico_path.to_str().expect("OUT_DIR is not valid UTF-8"))
        .set("FileDescription", "YouTube Music")
        .set("ProductName", "YouTube Music")
        .set("InternalName", "ytmusic-windows")
        .set("OriginalFilename", "ytmusic-windows.exe")
        .set(
            "LegalCopyright",
            "Copyright (c) 2026 ytmusic-windows contributors, MIT License",
        );
    if let Err(e) = res.compile() {
        panic!("could not compile the Windows resources (is rc.exe/windres installed?): {e}");
    }
}

/// From this edge length on, images in the .ico are stored as PNG (supported since
/// Windows Vista, much smaller). Below it, classic bitmaps.
const PNG_FROM: u32 = 64;

/// ICO file: large sizes as PNG, small ones as 32-bit BGRA bitmaps with an
/// alpha channel (classic format, readable by every tool).
fn build_ico(src: &icon_image::Image) -> Vec<u8> {
    let images: Vec<(u32, Vec<u8>)> = ICO_SIZES
        .iter()
        .map(|&s| {
            let rgba = icon_image::resample(&src.rgba, src.size, s);
            (
                s,
                if s >= PNG_FROM {
                    encode_png(s, &rgba)
                } else {
                    encode_dib(s, &rgba)
                },
            )
        })
        .collect();

    let mut ico = Vec::new();
    // ICONDIR
    ico.extend_from_slice(&0u16.to_le_bytes()); // reserved
    ico.extend_from_slice(&1u16.to_le_bytes()); // type: icon
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    // one ICONDIRENTRY per image
    let mut offset = 6 + 16 * images.len() as u32;
    for (size, data) in &images {
        let dim = if *size >= 256 { 0 } else { *size as u8 }; // 0 means 256
        ico.extend_from_slice(&[dim, dim, 0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes()); // planes
        ico.extend_from_slice(&32u16.to_le_bytes()); // bits per pixel
        ico.extend_from_slice(&(data.len() as u32).to_le_bytes());
        ico.extend_from_slice(&offset.to_le_bytes());
        offset += data.len() as u32;
    }
    for (_, data) in &images {
        ico.extend_from_slice(data);
    }
    ico
}

fn encode_png(size: u32, rgba: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, size, size);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::High);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
    out
}

/// BITMAPINFOHEADER + BGRA pixels (bottom-up) + empty AND mask.
fn encode_dib(size: u32, rgba: &[u8]) -> Vec<u8> {
    let s = size as usize;
    let mask_row = s.div_ceil(32) * 4;
    let mut out = Vec::with_capacity(40 + s * s * 4 + mask_row * s);
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&(2 * size as i32).to_le_bytes()); // biHeight: color + mask
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&[0; 24]); // compression, size, resolution, colors: all 0
    for y in (0..s).rev() {
        for p in rgba[y * s * 4..(y + 1) * s * 4].as_chunks::<4>().0 {
            out.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
    }
    out.resize(out.len() + mask_row * s, 0); // transparency comes from the alpha channel
    out
}
