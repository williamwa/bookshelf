//! Generated covers: soft colour block derived from a hash + title/author text.
use ab_glyph::{point, Font as _, FontVec, PxScale, ScaleFont};
use anyhow::Result;
use image::{codecs::jpeg::JpegEncoder, Rgb, RgbImage};
use std::path::Path;

pub type Font = FontVec;

const CANDIDATES: &[&str] = &[
    "/Library/Fonts/Arial Unicode.ttf",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "/System/Library/Fonts/Hiragino Sans GB.ttc",
    "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "C:\\Windows\\Fonts\\msyh.ttc",
    "C:\\Windows\\Fonts\\arial.ttf",
];

pub fn load_font(explicit: Option<&Path>) -> Option<Font> {
    let paths: Vec<&Path> = match explicit {
        Some(p) => vec![p],
        None => CANDIDATES.iter().map(Path::new).collect(),
    };
    for p in paths {
        if let Ok(bytes) = std::fs::read(p) {
            if let Ok(f) = FontVec::try_from_vec_and_index(bytes, 0) {
                return Some(f);
            }
        }
    }
    None
}

fn splitmix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9E3779B97F4A7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D049BB133111EB);
    x ^ (x >> 31)
}

fn hsl(h: f32, s: f32, l: f32) -> [u8; 3] {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let hp = h / 60.0;
    let x = c * (1.0 - (hp % 2.0 - 1.0).abs());
    let (r, g, b) = match hp as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c / 2.0;
    [((r + m) * 255.0) as u8, ((g + m) * 255.0) as u8, ((b + m) * 255.0) as u8]
}

pub fn render(seed: u64, title: &str, author: &str, font: Option<&Font>) -> Result<Vec<u8>> {
    let h = splitmix(seed);
    let w = 400 + (h % 5) as u32 * 80; // 400..720 px
    let aspect = 1.35 + ((h >> 8) % 30) as f32 / 100.0; // 1.35..1.64
    let ht = (w as f32 * aspect) as u32;
    let hue = ((h >> 16) % 360) as f32;
    let top = hsl(hue, 0.45, 0.42);
    let bottom = hsl((hue + 25.0) % 360.0, 0.5, 0.25);
    let mut img = RgbImage::new(w, ht);
    for y in 0..ht {
        let t = y as f32 / ht as f32;
        let px = Rgb([
            (top[0] as f32 * (1.0 - t) + bottom[0] as f32 * t) as u8,
            (top[1] as f32 * (1.0 - t) + bottom[1] as f32 * t) as u8,
            (top[2] as f32 * (1.0 - t) + bottom[2] as f32 * t) as u8,
        ]);
        for x in 0..w {
            img.put_pixel(x, y, px);
        }
    }
    // decorative band
    let band_y = (ht as f32 * 0.62) as u32;
    for y in band_y..band_y + ht / 60 {
        for x in w / 10..w - w / 10 {
            img.put_pixel(x, y, Rgb([235, 225, 200]));
        }
    }
    if let Some(f) = font {
        let title_px = w as f32 / 11.0;
        draw_wrapped(&mut img, f, title, title_px, w / 10, ht / 8, w - w / 5, 4, Rgb([250, 246, 235]));
        draw_wrapped(&mut img, f, author, title_px * 0.55, w / 10, band_y + ht / 25, w - w / 5, 2, Rgb([235, 225, 200]));
    }
    let mut out = Vec::with_capacity(48 * 1024);
    JpegEncoder::new_with_quality(&mut out, 82).encode_image(&img)?;
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn draw_wrapped(img: &mut RgbImage, font: &Font, text: &str, px: f32, x0: u32, y0: u32, max_w: u32, max_lines: usize, color: Rgb<u8>) {
    let scale = PxScale::from(px);
    let sf = font.as_scaled(scale);
    let mut lines: Vec<String> = vec![String::new()];
    let mut line_w = 0.0f32;
    for ch in text.chars() {
        let adv = sf.h_advance(font.glyph_id(ch));
        if line_w + adv > max_w as f32 && !lines.last().unwrap().is_empty() {
            if lines.len() == max_lines {
                lines.last_mut().unwrap().push('…');
                break;
            }
            lines.push(String::new());
            line_w = 0.0;
        }
        lines.last_mut().unwrap().push(ch);
        line_w += adv;
    }
    let line_h = sf.height() * 1.15;
    for (li, line) in lines.iter().enumerate() {
        let mut caret = point(x0 as f32, y0 as f32 + sf.ascent() + li as f32 * line_h);
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            let g = gid.with_scale_and_position(scale, caret);
            caret.x += sf.h_advance(gid);
            if let Some(o) = font.outline_glyph(g) {
                let bb = o.px_bounds();
                o.draw(|gx, gy, cov| {
                    let x = bb.min.x as i32 + gx as i32;
                    let y = bb.min.y as i32 + gy as i32;
                    if x >= 0 && y >= 0 && (x as u32) < img.width() && (y as u32) < img.height() {
                        let p = img.get_pixel_mut(x as u32, y as u32);
                        for c in 0..3 {
                            p.0[c] = (p.0[c] as f32 * (1.0 - cov) + color.0[c] as f32 * cov) as u8;
                        }
                    }
                });
            }
        }
    }
}
