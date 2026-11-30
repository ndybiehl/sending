//! A tiny RGBA PNG writer, so screenshot mode needs no extra crate.
//! Images are stored uncompressed inside a zlib wrapper. Fine for a handful
//! of window captures, not for a general image library.

use egui::ColorImage;
use std::io::Write;
use std::path::Path;

pub fn write(path: &Path, image: &ColorImage) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let w = image.size[0] as u32;
    let h = image.size[1] as u32;
    let mut raw = Vec::with_capacity((image.size[0] * 4 + 1) * image.size[1]);
    for y in 0..image.size[1] {
        raw.push(0);
        for x in 0..image.size[0] {
            let px = image.pixels[y * image.size[0] + x];
            let [r, g, b, a] = px.to_srgba_unmultiplied();
            raw.extend_from_slice(&[r, g, b, a]);
        }
    }
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&w.to_be_bytes());
    ihdr.extend_from_slice(&h.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut file = Vec::new();
    file.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    file.extend(chunk(b"IHDR", &ihdr));
    file.extend(chunk(b"IDAT", &zlib_store(&raw)));
    file.extend(chunk(b"IEND", &[]));
    std::fs::File::create(path)?.write_all(&file)
}

pub fn mean_luma(image: &ColorImage) -> f32 {
    if image.pixels.is_empty() {
        return 0.0;
    }
    let step = (image.pixels.len() / 4000).max(1);
    let mut sum = 0u64;
    let mut n = 0u64;
    for px in image.pixels.iter().step_by(step) {
        let [r, g, b, _] = px.to_srgba_unmultiplied();
        sum += r as u64 + g as u64 + b as u64;
        n += 1;
    }
    sum as f32 / (n as f32 * 3.0)
}

fn chunk(kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(12 + data.len());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_src = kind.to_vec();
    crc_src.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_src).to_be_bytes());
    out
}

fn zlib_store(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len() + 64);
    // CMF/FLG. 0x7801 is a valid 32 KiB deflate header (divisible by 31).
    out.extend_from_slice(&[0x78, 0x01]);
    let mut i = 0;
    while i < data.len() || data.is_empty() {
        let n = (data.len() - i).min(65535);
        let last = i + n >= data.len();
        out.push(if last { 1 } else { 0 });
        out.extend_from_slice(&(n as u16).to_le_bytes());
        out.extend_from_slice(&(!(n as u16)).to_le_bytes());
        out.extend_from_slice(&data[i..i + n]);
        i += n;
        if last {
            break;
        }
    }
    out.extend_from_slice(&adler32(data).to_be_bytes());
    out
}

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            let mask = if c & 1 == 1 { 0xEDB8_8320 } else { 0 };
            c = (c >> 1) ^ mask;
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let mut a = 1u32;
    let mut b = 0u32;
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    #[test]
    fn a_png_starts_with_the_signature_and_names_its_size() {
        let image = ColorImage::new([2, 1], vec![Color32::from_rgb(10, 20, 30); 2]);
        let dir = std::env::temp_dir().join(format!("sending-png-{}", std::process::id()));
        let path = dir.join("one.png");
        write(&path, &image).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(&bytes[..8], &[137, 80, 78, 71, 13, 10, 26, 10]);
        assert_eq!(&bytes[12..16], b"IHDR");
        assert_eq!(&bytes[16..20], &2u32.to_be_bytes());
        assert_eq!(&bytes[20..24], &1u32.to_be_bytes());
        assert!(mean_luma(&image) > 15.0);
        let _ = std::fs::remove_dir_all(dir);
    }
}
