//! A small RGB PNG writer for screenshot mode: Paeth-filtered rows,
//! deflated. Not a general image library.

use egui::ColorImage;
use std::io::Write;
use std::path::Path;

pub fn write(path: &Path, image: &ColorImage) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let [w, h] = image.size;
    let rgb: Vec<u8> = image
        .pixels
        .iter()
        .flat_map(|px| {
            let [r, g, b, _] = px.to_srgba_unmultiplied();
            [r, g, b]
        })
        .collect();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let filtered = paeth_rows(&rgb, w * 3, 3);
    let mut file = Vec::new();
    file.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
    file.extend(chunk(b"IHDR", &ihdr));
    file.extend(chunk(
        b"IDAT",
        &miniz_oxide::deflate::compress_to_vec_zlib(&filtered, 8),
    ));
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

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let p = a as i16 + b as i16 - c as i16;
    let (pa, pb, pc) = (
        (p - a as i16).abs(),
        (p - b as i16).abs(),
        (p - c as i16).abs(),
    );
    if pa <= pb && pa <= pc {
        a
    } else if pb <= pc {
        b
    } else {
        c
    }
}

/// Every row prefixed with filter type 4 (Paeth), as PNG stores it.
fn paeth_rows(data: &[u8], stride: usize, bpp: usize) -> Vec<u8> {
    let rows = data.len().checked_div(stride).unwrap_or(0);
    let mut out = Vec::with_capacity(data.len() + rows);
    for y in 0..rows {
        out.push(4);
        let row = &data[y * stride..(y + 1) * stride];
        for x in 0..stride {
            let a = if x >= bpp { row[x - bpp] } else { 0 };
            let (b, c) = if y > 0 {
                let up = &data[(y - 1) * stride..y * stride];
                (up[x], if x >= bpp { up[x - bpp] } else { 0 })
            } else {
                (0, 0)
            };
            out.push(row[x].wrapping_sub(paeth(a, b, c)));
        }
    }
    out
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

#[cfg(test)]
mod tests {
    use super::*;
    use egui::Color32;

    fn unpaeth(filtered: &[u8], stride: usize, bpp: usize) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        for (y, row) in filtered.chunks(stride + 1).enumerate() {
            assert_eq!(row[0], 4);
            for x in 0..stride {
                let a = if x >= bpp {
                    out[y * stride + x - bpp]
                } else {
                    0
                };
                let (b, c) = if y > 0 {
                    let up = (y - 1) * stride;
                    (out[up + x], if x >= bpp { out[up + x - bpp] } else { 0 })
                } else {
                    (0, 0)
                };
                out.push(row[1 + x].wrapping_add(paeth(a, b, c)));
            }
        }
        out
    }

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

    #[test]
    fn the_pixels_come_back_out_of_the_image_data() {
        let (w, h) = (5usize, 4usize);
        let pixels: Vec<Color32> = (0..w * h)
            .map(|i| Color32::from_rgb((i * 37) as u8, (i * 11 + 3) as u8, (255 - i * 5) as u8))
            .collect();
        let image = ColorImage::new([w, h], pixels.clone());
        let dir = std::env::temp_dir().join(format!("sending-png-rt-{}", std::process::id()));
        let path = dir.join("rt.png");
        write(&path, &image).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(bytes[25], 2, "colour type is RGB");
        let idat = bytes.windows(4).position(|win| win == b"IDAT").unwrap();
        let len = u32::from_be_bytes(bytes[idat - 4..idat].try_into().unwrap()) as usize;
        let zdata = &bytes[idat + 4..idat + 4 + len];
        let filtered = miniz_oxide::inflate::decompress_to_vec_zlib(zdata).unwrap();
        let rgb = unpaeth(&filtered, w * 3, 3);
        let want: Vec<u8> = pixels.iter().flat_map(|p| [p.r(), p.g(), p.b()]).collect();
        assert_eq!(rgb, want);
        let _ = std::fs::remove_dir_all(dir);
    }
}
