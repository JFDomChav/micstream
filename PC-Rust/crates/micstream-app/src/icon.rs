//! Icono de micrófono generado por código (sin archivos externos).

pub fn mic_rgba(size: u32) -> Vec<u8> {
    let size = size.max(16) as i32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let color = (0x0E, 0x7C, 0x66);
    let mut put = |x: i32, y: i32, a: u8| {
        if x < 0 || y < 0 || x >= size || y >= size {
            return;
        }
        let idx = ((y * size + x) * 4) as usize;
        rgba[idx] = color.0;
        rgba[idx + 1] = color.1;
        rgba[idx + 2] = color.2;
        rgba[idx + 3] = a;
    };

    // Cuerpo del micrófono: rectángulo redondeado.
    let bx0 = s * 0.32;
    let bx1 = s * 0.68;
    let by0 = s * 0.10;
    let by1 = s * 0.56;
    let br = s * 0.08;
    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let inside_body = fx >= bx0 && fx <= bx1 && fy >= by0 && fy <= by1 && {
                let cx = fx.clamp(bx0 + br, bx1 - br);
                let cy = fy.clamp(by0 + br, by1 - br);
                (fx - cx).powi(2) + (fy - cy).powi(2) <= br * br
            };
            let stem = fx >= s * 0.44 && fx <= s * 0.56 && fy >= s * 0.54 && fy <= s * 0.78;
            let dx = fx - s * 0.5;
            let dy = fy - s * 0.46;
            let dist = (dx * dx + dy * dy).sqrt();
            let arc = dy > 0.0 && (dist - s * 0.30).abs() <= s * 0.045 && dist <= s * 0.35;
            if inside_body || stem || arc {
                put(x, y, 255);
            }
        }
    }
    rgba
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_has_size_and_pixels() {
        let data = mic_rgba(64);
        assert_eq!(data.len(), 64 * 64 * 4);
        assert!(data.chunks(4).any(|p| p[3] > 0));
        assert!(data.chunks(4).any(|p| p[3] == 0));
    }
}
