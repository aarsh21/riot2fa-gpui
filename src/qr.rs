//! On-screen QR reading for QR sign-in.
//!
//! The original uses a draggable translucent overlay whose viewport pixels are
//! grabbed and decoded with OpenCV. Here the overlay is a GPUI window; this
//! module grabs the screen region under it and decodes it with `rqrr`.

/// Decode the first QR code found in a greyscale buffer (`width*height` bytes).
pub fn decode_luma(width: u32, height: u32, luma: &[u8]) -> Option<String> {
    if width == 0 || height == 0 || luma.len() < (width * height) as usize {
        return None;
    }
    let w = width as usize;
    let mut img = rqrr::PreparedImage::prepare_from_greyscale(w, height as usize, |x, y| {
        luma[y * w + x]
    });
    for grid in img.detect_grids() {
        if let Ok((_, content)) = grid.decode() {
            if !content.is_empty() {
                return Some(content);
            }
        }
    }
    None
}

/// Scan every monitor for a QR code and return the first one decoded.
/// Replaces the original's draggable region reader with a whole-screen scan.
pub fn decode_any_screen() -> Option<String> {
    let monitors = xcap::Monitor::all().ok()?;
    for mon in &monitors {
        let shot = match mon.capture_image() {
            Ok(s) => s,
            Err(_) => continue,
        };
        let (sw, sh) = (shot.width(), shot.height());
        let mut luma = Vec::with_capacity((sw * sh) as usize);
        for p in shot.pixels() {
            let [r, g, b, _] = p.0;
            luma.push((0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) as u8);
        }
        if let Some(text) = decode_luma(sw, sh, &luma) {
            return Some(text);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrcode::QrCode;

    fn render_qr_luma(text: &str, scale: usize, quiet: usize) -> (u32, u32, Vec<u8>) {
        let code = QrCode::new(text.as_bytes()).unwrap();
        let w = code.width();
        let dim = w + quiet * 2;
        let px = dim * scale;
        let mut luma = vec![255u8; px * px];
        for y in 0..w {
            for x in 0..w {
                if code[(x, y)] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let gx = (x + quiet) * scale + dx;
                            let gy = (y + quiet) * scale + dy;
                            luma[gy * px + gx] = 0;
                        }
                    }
                }
            }
        }
        (px as u32, px as u32, luma)
    }

    #[test]
    fn decodes_a_rendered_riot_qr_string() {
        // The kind of payload Riot's QR carries (suuid:cluster).
        let payload = "A1B2C3D4-5E6F:useast";
        let (w, h, luma) = render_qr_luma(payload, 6, 4);
        assert_eq!(decode_luma(w, h, &luma).as_deref(), Some(payload));
    }

    #[test]
    fn decodes_a_url_style_qr() {
        let payload = "https://auth.riotgames.com/qr?suuid=XYZ&cluster=euw1";
        let (w, h, luma) = render_qr_luma(payload, 5, 4);
        assert_eq!(decode_luma(w, h, &luma).as_deref(), Some(payload));
    }

    #[test]
    fn empty_or_blank_image_decodes_to_none() {
        assert_eq!(decode_luma(0, 0, &[]), None);
        let blank = vec![255u8; 64 * 64];
        assert_eq!(decode_luma(64, 64, &blank), None);
    }
}
