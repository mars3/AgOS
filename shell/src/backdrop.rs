//! Фон экрана. Рисуется при запуске и когда меняется вид, Quickshell показывает готовую картинку.

use agos_shell::look;
use serde_json::Value;
use std::hash::{Hash, Hasher};
use std::io::{Result, Write};
use std::path::Path;

const SIZE: (u32, u32) = (1280, 800);

/// Из чего сделан фон.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Paint {
    /// Цвет сверху и снизу. Одинаковые: ровный фон.
    base: [[u8; 3]; 2],
    /// Тёплое и холодное пятна. Нет: фон без света.
    spots: Option<[[u8; 3]; 2]>,
}

impl Paint {
    pub fn of(look: &Value) -> Paint {
        let rgb = |c: &str| look::rgb(c).unwrap_or([7, 8, 13]);
        let under = rgb(&look["colors"]["background"].as_str().map_or_else(|| "#07080d".to_string(), String::from));
        let w = &look["wallpaper"];
        match w["kind"].as_str() {
            Some("solid") => {
                let c = w["color"].as_str().map_or(under, rgb);
                Paint { base: [c, c], spots: None }
            }
            Some("gradient") => Paint { base: ["from", "to"].map(|n| w[n].as_str().map_or(under, rgb)), spots: None },
            _ => Paint { base: [under, under], spots: Some(look::glow(look).map(|c| rgb(&c))) },
        }
    }

    pub fn key(&self) -> u32 {
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.hash(&mut hash);
        hash.finish() as u32
    }
}

/// PPM читает сам Qt, упаковывать картинку ради памяти сеанса незачем.
pub fn write(to: &Path, paint: &Paint) -> Result<()> {
    let mut file = std::io::BufWriter::new(std::fs::File::create(to)?);
    write!(file, "P6 {} {} 255\n", SIZE.0, SIZE.1)?;
    file.write_all(&pixels(SIZE.0, SIZE.1, paint))?;
    file.flush()
}

/// Два пятна света на тёмном (или на том, что выбрал человек). Шум убирает полосы.
fn pixels(w: u32, h: u32, paint: &Paint) -> Vec<u8> {
    let spots = paint.spots.map(|[warm, cool]| {
        [(0.10, 0.30, 0.55, warm, 0.42), (0.95, 0.42, 0.62, cool, 0.52), (0.05, 0.95, 0.42, warm, 0.18), (0.85, 1.00, 0.45, cool, 0.26)]
    });
    let [top, bottom] = paint.base.map(|c| c.map(f32::from));
    let mut px = Vec::with_capacity((w * h * 3) as usize);
    let mut seed = 0x9E37_79B9u32;
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = [0, 1, 2].map(|i| top[i] + (bottom[i] - top[i]) * v);
            for (sx, sy, r, color, power) in spots.iter().flatten() {
                let d = ((u - sx).powi(2) + ((v - sy) * 0.7).powi(2)).sqrt() / r;
                let t = (1.0 - d).max(0.0);
                let a = t * t * (3.0 - 2.0 * t) * power;
                for i in 0..3 {
                    c[i] += (f32::from(color[i]) - c[i]) * a;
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
