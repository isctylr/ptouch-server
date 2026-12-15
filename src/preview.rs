use anyhow::{Context, Result};
use image::{DynamicImage, ImageBuffer, ImageFormat, Rgba, RgbaImage};
use qrcode::{EcLevel, QrCode};
use std::io::Cursor;
use std::path::Path;

pub fn parse_hex_rgb(hex_str: &str, fallback: [u8; 3]) -> [u8; 3] {
    let s = hex_str.trim().trim_start_matches('#');
    if s.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&s[0..2], 16),
            u8::from_str_radix(&s[2..4], 16),
            u8::from_str_radix(&s[4..6], 16),
        ) {
            return [r, g, b];
        }
    }
    fallback
}

pub fn is_transparent_bg(bg_color: &str, bg_name: &str) -> bool {
    bg_color.eq_ignore_ascii_case("transparent")
        || bg_name.to_ascii_lowercase().contains("clear")
}

/// Composites a 1-bit/monochrome print PNG onto a realistic colored tape preview PNG.
pub fn compose_tape_preview(
    print_png_path: &Path,
    preview_png_path: &Path,
    width_mm: f32,
    bg_color: &str,
    bg_name: &str,
    fg_color: &str,
) -> Result<(u32, u32)> {
    let src = image::open(print_png_path)
        .with_context(|| format!("failed to open rendered PNG {}", print_png_path.display()))?
        .to_rgba8();

    let (w, h) = src.dimensions();
    let full_tape_h = ((width_mm / 25.4) * 180.0).round().max(h as f32) as u32;
    let y_offset = (full_tape_h.saturating_sub(h)) / 2;

    let transparent = is_transparent_bg(bg_color, bg_name);
    let bg_rgb = parse_hex_rgb(bg_color, [250, 250, 247]);
    let fg_rgb = parse_hex_rgb(fg_color, [17, 17, 17]);

    let pad = 10u32;
    let out_w = w.max(1) + pad * 2;
    let out_h = full_tape_h.max(1) + pad * 2;

    // Neutral canvas background behind the tape strip
    let mut canvas: RgbaImage = ImageBuffer::from_pixel(out_w, out_h, Rgba([232, 236, 242, 255]));

    // Draw tape strip background (solid or subtle clear-tape checkerboard)
    for ty in 0..full_tape_h {
        for tx in 0..w.max(1) {
            let px_rgb = if transparent {
                let checker = ((tx / 6) + (ty / 6)) % 2 == 0;
                if checker {
                    [236, 242, 247]
                } else {
                    [218, 227, 236]
                }
            } else {
                bg_rgb
            };
            canvas.put_pixel(
                pad + tx,
                pad + ty,
                Rgba([px_rgb[0], px_rgb[1], px_rgb[2], 255]),
            );
        }
    }

    // Draw printed ink pixels inside the printable band
    for y in 0..h {
        for x in 0..w {
            let p = src.get_pixel(x, y);
            let lum = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            if p[3] > 127 && lum < 128 {
                canvas.put_pixel(
                    pad + x,
                    pad + y_offset + y,
                    Rgba([fg_rgb[0], fg_rgb[1], fg_rgb[2], 255]),
                );
            }
        }
    }

    // Subtle 1px border around the tape strip
    let border = Rgba([130, 138, 148, 255]);
    for tx in 0..w.max(1) {
        canvas.put_pixel(pad + tx, pad, border);
        canvas.put_pixel(pad + tx, pad + full_tape_h - 1, border);
    }
    for ty in 0..full_tape_h {
        canvas.put_pixel(pad, pad + ty, border);
        canvas.put_pixel(pad + w.max(1) - 1, pad + ty, border);
    }

    // Upscale 2x nearest-neighbor for crisp readability on narrow tapes (<= 18mm)
    let final_img = if full_tape_h <= 120 {
        DynamicImage::ImageRgba8(canvas).resize_exact(
            out_w * 2,
            out_h * 2,
            image::imageops::FilterType::Nearest,
        )
    } else {
        DynamicImage::ImageRgba8(canvas)
    };

    final_img
        .save_with_format(preview_png_path, ImageFormat::Png)
        .with_context(|| format!("failed to save preview PNG {}", preview_png_path.display()))?;

    Ok((w, h))
}

/// Renders a crisp QR code PNG of height `tape_px` and optionally places a rendered text PNG beside it.
pub fn compose_qr_label_png(
    qr_data: &str,
    text_png_path: Option<&Path>,
    tape_px: u32,
    mirror: bool,
    out_path: &Path,
) -> Result<(u32, u32)> {
    let code = QrCode::with_error_correction_level(qr_data.as_bytes(), EcLevel::M)
        .context("QR code content too large or invalid")?;
    let modules = code.width() as u32;
    let quiet = 1u32;
    let total_modules = modules + quiet * 2;
    let module_px = (tape_px / total_modules).max(1);
    let qr_side = total_modules * module_px;
    let qr_y = (tape_px.saturating_sub(qr_side)) / 2;

    let text_img = if let Some(path) = text_png_path {
        Some(image::open(path)?.to_rgba8())
    } else {
        None
    };

    let gap_px = if text_img.is_some() { 14 } else { 0 };
    let text_w = text_img.as_ref().map(|i| i.width()).unwrap_or(0);
    let total_w = qr_side + gap_px + text_w;
    let total_h = tape_px.max(qr_side);

    let mut out: RgbaImage = ImageBuffer::from_pixel(total_w, total_h, Rgba([255, 255, 255, 255]));

    for r in 0..modules {
        for c in 0..modules {
            if code[(c as usize, r as usize)] == qrcode::Color::Dark {
                let x0 = (c + quiet) * module_px;
                let y0 = qr_y + (r + quiet) * module_px;
                for dy in 0..module_px {
                    for dx in 0..module_px {
                        if x0 + dx < total_w && y0 + dy < total_h {
                            out.put_pixel(x0 + dx, y0 + dy, Rgba([0, 0, 0, 255]));
                        }
                    }
                }
            }
        }
    }

    if let Some(timg) = text_img {
        let ty_off = (total_h.saturating_sub(timg.height())) / 2;
        for y in 0..timg.height() {
            for x in 0..timg.width() {
                let p = timg.get_pixel(x, y);
                if p[3] > 127 {
                    let lum = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
                    if lum < 128 {
                        out.put_pixel(qr_side + gap_px + x, ty_off + y, Rgba([0, 0, 0, 255]));
                    }
                }
            }
        }
    }

    let final_img = if mirror {
        DynamicImage::ImageRgba8(out).fliph()
    } else {
        DynamicImage::ImageRgba8(out)
    };
    let (fw, fh) = (final_img.width(), final_img.height());
    final_img.save_with_format(out_path, ImageFormat::Png)?;
    Ok((fw, fh))
}

/// Validates and normalizes an incoming PNG byte buffer (from Labeler or MCP) to fit `max_height_px`.
pub fn normalize_png_for_print(png_bytes: &[u8], max_height_px: u32, out_path: &Path) -> Result<(u32, u32)> {
    let img = image::load(Cursor::new(png_bytes), ImageFormat::Png)
        .context("invalid PNG image")?
        .to_rgba8();
    let (w, h) = img.dimensions();
    if w == 0 || h == 0 {
        anyhow::bail!("PNG image is empty");
    }
    if h > max_height_px {
        anyhow::bail!(
            "label image is {} px tall, which exceeds the current tape's {} px printable height",
            h,
            max_height_px
        );
    }

    // Ensure clean opaque black-on-white PNG so ptouch CLI binarizes deterministically
    let mut clean: RgbaImage = ImageBuffer::from_pixel(w, h, Rgba([255, 255, 255, 255]));
    for y in 0..h {
        for x in 0..w {
            let p = img.get_pixel(x, y);
            let lum = (0.299 * p[0] as f32 + 0.587 * p[1] as f32 + 0.114 * p[2] as f32) as u8;
            if p[3] > 127 && lum < 128 {
                clean.put_pixel(x, y, Rgba([0, 0, 0, 255]));
            }
        }
    }
    clean.save_with_format(out_path, ImageFormat::Png)?;
    Ok((w, h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn composes_colored_and_transparent_previews() {
        let dir = tempdir().unwrap();
        let src = dir.path().join("print.png");
        let dst_color = dir.path().join("preview_color.png");
        let dst_clear = dir.path().join("preview_clear.png");

        let mut img = RgbaImage::from_pixel(100, 76, Rgba([255, 255, 255, 255]));
        for x in 10..90 {
            img.put_pixel(x, 38, Rgba([0, 0, 0, 255]));
        }
        img.save_with_format(&src, ImageFormat::Png).unwrap();

        let (w, h) = compose_tape_preview(&src, &dst_color, 12.0, "#f5d327", "Yellow", "#111111").unwrap();
        assert_eq!((w, h), (100, 76));
        assert!(dst_color.exists());

        compose_tape_preview(&src, &dst_clear, 12.0, "transparent", "Clear", "#111111").unwrap();
        assert!(dst_clear.exists());
    }

    #[test]
    fn renders_qr_png() {
        let dir = tempdir().unwrap();
        let out = dir.path().join("qr.png");
        let (w, h) = compose_qr_label_png("https://example.com", None, 76, false, &out).unwrap();
        assert!(w >= 50 && h == 76);
        assert!(out.exists());
    }
}
