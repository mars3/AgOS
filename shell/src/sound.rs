//! Звонок будильника: два мягких тона, играет `aplay`.

use std::io::Write;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RATE: u32 = 22_050;
/// Дома никого нет: дальше только надпись на экране.
const LIMIT: Duration = Duration::from_secs(300);

/// Звучит, пока существует.
pub struct Bell(Arc<Mutex<Option<Child>>>);

impl Bell {
    /// `card`: номер карты с регулятором громкости. Первой картой часто бывает HDMI без динамиков.
    pub fn start(card: &str) -> Bell {
        let device = if card.is_empty() { "default".to_string() } else { format!("default:{card}") };
        let player = Command::new("aplay").args(["-D", &device, "-q", "-t", "raw", "-f", "S16_LE", "-c", "1", "-r", &RATE.to_string()]).stdin(Stdio::piped()).stderr(Stdio::null()).spawn();
        let mut child = player.ok();
        let pipe = child.as_mut().and_then(|c| c.stdin.take());
        let bell = Bell(Arc::new(Mutex::new(child)));
        if let Some(mut pipe) = pipe {
            std::thread::spawn(move || {
                let (melody, until) = (melody(), Instant::now() + LIMIT);
                // Проигрыватель закрыт: запись не проходит, поток кончается.
                while Instant::now() < until && pipe.write_all(&melody).is_ok() {}
            });
        }
        bell
    }
}

impl Drop for Bell {
    fn drop(&mut self) {
        if let Some(mut c) = self.0.lock().ok().and_then(|mut c| c.take()) {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Две секунды: два тона с затуханием и тишина.
fn melody() -> Vec<u8> {
    let tone = |t: f32, from: f32, hz: f32| {
        let t = t - from;
        if t < 0.0 { 0.0 } else { (t * hz * std::f32::consts::TAU).sin() * (t * 60.0).min(1.0) * (-t * 5.0).exp() }
    };
    (0..RATE * 2)
        .map(|i| i as f32 / RATE as f32)
        .flat_map(|t| (((tone(t, 0.0, 660.0) + tone(t, 0.35, 880.0)) * 0.4 * f32::from(i16::MAX)) as i16).to_le_bytes())
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn melody_is_loud_enough_and_starts_quietly() {
        let all: Vec<i16> = super::melody().chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
        assert_eq!(all[0], 0);
        assert!(all.iter().any(|s| *s > 8_000) && all.iter().all(|s| s.abs() < 30_000));
        assert!(all[all.len() - 100..].iter().all(|s| s.abs() < 200), "повтор щёлкает");
    }
}
