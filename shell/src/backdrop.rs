//! Фон экрана. Рисуется один раз при запуске, дальше Quickshell показывает готовую картинку.

use std::io::{Result, Write};
use std::path::Path;

const SIZE: (u32, u32) = (1280, 800);

/// PPM читает сам Qt, упаковывать картинку ради памяти сеанса незачем.
pub fn write(to: &Path) -> Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(to)?);
    write!(file, "P6 {} {} 255\n", SIZE.0, SIZE.1)?;
    file.write_all(&paint(SIZE.0, SIZE.1))?;
    file.flush()
}

/// Фон: тёплое и холодное пятна света на тёмном. Шум убирает полосы.
fn paint(w: u32, h: u32) -> Vec<u8> {
    let spots = [
        (0.10, 0.30, 0.55, [154.0, 132.0, 80.0], 0.42),
        (0.95, 0.42, 0.62, [46.0, 104.0, 168.0], 0.52),
        (0.05, 0.95, 0.42, [154.0, 132.0, 80.0], 0.18),
        (0.85, 1.00, 0.45, [46.0, 104.0, 168.0], 0.26),
    ];
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    let mut seed = 0x9E37_79B9u32;
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = [7.0, 8.0, 13.0];
            for (sx, sy, r, color, power) in spots {
                let d = ((u - sx).powi(2) + ((v - sy) * 0.7).powi(2)).sqrt() / r;
                let t = (1.0 - d).max(0.0);
                let a = t * t * (3.0 - 2.0 * t) * power;
                for i in 0..3 {
                    c[i] += (color[i] - c[i]) * a;
                }
            }
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed & 0xFF) as f32 / 255.0;
            px.extend(c.map(|v: f32| (v + noise) as u8));
        }
    }
    px
}
