pub fn decode_luma(width: u32, height: u32, luma: &[u8]) -> Option<String> {
    if width == 0 || height == 0 || luma.len() < (width as usize).saturating_mul(height as usize) {
        return None;
    }
    let w = width as usize;
    let mut image =
        rqrr::PreparedImage::prepare_from_greyscale(w, height as usize, |x, y| luma[y * w + x]);
    for grid in image.detect_grids() {
        if let Ok((_, content)) = grid.decode() {
            if !content.trim().is_empty() {
                return Some(content);
            }
        }
    }
    None
}

pub fn decode_any_screen() -> Result<Option<String>, String> {
    let monitors =
        xcap::Monitor::all().map_err(|err| format!("Couldn't capture the screen: {err}"))?;
    if monitors.is_empty() {
        return Err("No display was available to scan.".to_string());
    }
    let mut last_error = None;
    let mut captured_any = false;
    for monitor in &monitors {
        let shot = match monitor.capture_image() {
            Ok(image) => image,
            Err(err) => {
                last_error = Some(err.to_string());
                continue;
            }
        };
        captured_any = true;
        let (width, height) = (shot.width(), shot.height());
        if width == 0 || height == 0 {
            continue;
        }
        let mut luma = Vec::with_capacity((width as usize).saturating_mul(height as usize));
        for pixel in shot.pixels() {
            let [r, g, b, _] = pixel.0;
            luma.push(
                (0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)).round() as u8,
            );
        }
        if let Some(text) = decode_luma(width, height, &luma) {
            return Ok(Some(text));
        }
    }
    if captured_any {
        Ok(None)
    } else {
        Err(format!(
            "Couldn't capture the screen: {}",
            last_error.unwrap_or_else(|| "permission denied".to_string())
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use qrcode::QrCode;

    fn render_qr_luma(text: &str, scale: usize, quiet: usize) -> (u32, u32, Vec<u8>) {
        let code = QrCode::new(text.as_bytes()).unwrap();
        let width = code.width();
        let dim = width + quiet * 2;
        let pixels = dim * scale;
        let mut luma = vec![255u8; pixels * pixels];
        for y in 0..width {
            for x in 0..width {
                if code[(x, y)] == qrcode::Color::Dark {
                    for dy in 0..scale {
                        for dx in 0..scale {
                            let gx = (x + quiet) * scale + dx;
                            let gy = (y + quiet) * scale + dy;
                            luma[gy * pixels + gx] = 0;
                        }
                    }
                }
            }
        }
        (pixels as u32, pixels as u32, luma)
    }

    #[test]
    fn decodes_a_rendered_riot_qr_string() {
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
