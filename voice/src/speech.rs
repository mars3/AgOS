//! Что можно решить о звуке и тексте без модели.

use crate::RATE;

/// Whisper обрабатывает 50 кадров на секунду, а полное окно — 1500 кадров.
const FRAMES_PER_SECOND: usize = 50;
const FULL_WINDOW: usize = 1500;
/// Меньше не проверяли: замер в ADR 0014 сделан на 512.
const SMALL_WINDOW: usize = 512;

/// Окно под длину фразы. Полное окно для коротких команд втрое медленнее.
pub fn window(samples: usize) -> usize {
    let needed = (samples * FRAMES_PER_SECOND).div_ceil(RATE) + FRAMES_PER_SECOND;
    needed.next_multiple_of(64).clamp(SMALL_WINDOW, FULL_WINDOW)
}

/// 20 миллисекунд звука.
const FRAME: usize = RATE / 50;
/// Примерно −50 дБ от полной шкалы.
const QUIET: f64 = 100.0;

fn volume(frame: &[i16]) -> f64 {
    let power: f64 = frame.iter().map(|&s| f64::from(s).powi(2)).sum();
    (power / frame.len().max(1) as f64).sqrt()
}

/// Сам замечает конец фразы, чтобы не нажимать клавишу второй раз.
#[derive(Default)]
pub struct Ear {
    /// Громкость кадров. Из самых тихих виден шум комнаты.
    frames: Vec<f64>,
    loud: usize,
    silent: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    /// Человек ещё говорит или ещё не начал.
    More,
    /// Фраза кончилась.
    Phrase,
    /// Так и не заговорил.
    Nobody,
}

impl Ear {
    /// 0,2 секунды голоса: стук короче.
    const VOICE: usize = 10;
    /// Пауза после фразы. Между словами она короче.
    const PAUSE: usize = 65;
    const PATIENCE: usize = 8 * 50;

    /// Сколько отсчётов уже учтено. Дальше нужны следующие.
    pub fn taken(&self) -> usize {
        self.frames.len() * FRAME
    }

    pub fn listen(&mut self, pcm: &[i16]) -> Heard {
        for frame in pcm.chunks_exact(FRAME) {
            self.frames.push(volume(frame));
            let recent = &self.frames[self.frames.len().saturating_sub(250)..];
            // Среднее по пяти кадрам: один случайно тихий кадр ещё не тишина комнаты.
            let floor = recent.windows(5).map(|w| w.iter().sum::<f64>() / 5.0).fold(f64::INFINITY, f64::min);
            let edge = if floor.is_finite() { (floor * 3.0).max(QUIET) } else { QUIET };
            if self.frames[self.frames.len() - 1] > edge {
                self.loud += 1;
                self.silent = 0;
            } else {
                self.silent += 1;
                // Стук и щелчок голосом не считаются.
                if self.loud < Self::VOICE && self.silent > 25 {
                    self.loud = 0;
                }
            }
            if self.loud >= Self::VOICE && self.silent >= Self::PAUSE {
                return Heard::Phrase;
            }
        }
        if self.loud < Self::VOICE && self.frames.len() >= Self::PATIENCE { Heard::Nobody } else { Heard::More }
    }
}

/// Есть ли в записи что-то громче тишины. На тишине Whisper выдумывает текст,
/// поэтому такую запись модели не отдаём.
pub fn has_sound(pcm: &[i16]) -> bool {
    /// 0,1 секунды: щелчок клавиши короче.
    const ENOUGH: usize = 5;
    pcm.chunks_exact(FRAME).filter(|frame| volume(frame) > QUIET).count() >= ENOUGH
}

/// Приводит ответ модели к строке для ввода. `None` — человек ничего не сказал.
pub fn clean(raw: &str, no_speech: f32) -> Option<String> {
    let text = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = text.trim_end_matches('…');
    let text = if trimmed.ends_with("..") { trimmed.trim_end_matches('.') } else { trimmed }.trim();
    if !text.chars().any(char::is_alphanumeric) || no_speech > 0.8 || invented(text) {
        return None;
    }
    Some(text.to_string())
}

/// Фразы из титров, которые Whisper пишет вместо шума. Сравнение только целиком:
/// такие слова внутри настоящей фразы остаются.
fn invented(text: &str) -> bool {
    let t = text.to_lowercase();
    let t = t.trim_matches(|c: char| !c.is_alphanumeric());
    t.starts_with("субтитры сделал ")
        || t.starts_with("субтитры создавал ")
        || t.starts_with("редактор субтитров ")
        || matches!(t, "продолжение следует" | "спасибо за просмотр" | "thank you" | "thanks for watching" | "you")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_follows_length() {
        assert_eq!(window(0), 512);
        assert_eq!(window(RATE * 9), 512);
        assert!(window(RATE * 12) >= 12 * 50);
        assert_eq!(window(RATE * 30), 1500);
        for s in 0..30 {
            assert!(window(RATE * s) >= s * 50, "{s} с не помещается");
        }
    }

    #[test]
    fn silence_and_click_are_not_speech() {
        assert!(!has_sound(&[]));
        assert!(!has_sound(&vec![0; RATE]));
        assert!(!has_sound(&vec![40; RATE]));
        let mut click = vec![0; RATE];
        click[..800].fill(20_000);
        assert!(!has_sound(&click));
        assert!(has_sound(&vec![2_000; RATE / 2]));
    }

    /// Комната с шумом `noise`, в ней отрезки «секунды, громкость».
    fn ear(noise: i16, parts: &[(f32, i16)]) -> (Heard, f32) {
        let mut ear = Ear::default();
        for (seconds, level) in parts {
            for _ in 0..(seconds * 50.0) as usize {
                let level = (*level).max(noise);
                let frame: Vec<i16> = (0..FRAME).map(|i| if i % 2 == 0 { level } else { -level }).collect();
                let heard = ear.listen(&frame);
                if heard != Heard::More {
                    return (heard, ear.taken() as f32 / RATE as f32);
                }
            }
        }
        (Heard::More, ear.taken() as f32 / RATE as f32)
    }

    #[test]
    fn phrase_ends_by_itself() {
        let talk = [(1.0, 0), (0.6, 3000), (0.5, 0), (0.8, 2000), (5.0, 0)];
        for noise in [0, 60, 400] {
            let (heard, at) = ear(noise, &talk);
            assert_eq!(heard, Heard::Phrase, "{noise}");
            // Пауза внутри фразы её не обрывает.
            assert!((4.0..4.5).contains(&at), "{noise}: {at}");
        }
        // Заговорил сразу, без тишины в начале.
        assert_eq!(ear(200, &[(0.4, 3000), (0.2, 0), (0.4, 3000), (3.0, 0)]).0, Heard::Phrase);
    }

    #[test]
    fn noise_and_knocks_are_not_a_phrase() {
        assert_eq!(ear(500, &[(9.0, 0)]).0, Heard::Nobody);
        assert_eq!(ear(0, &[(1.0, 0), (0.06, 20_000), (2.0, 0), (0.06, 20_000), (2.0, 0), (0.06, 20_000), (2.0, 0), (0.06, 20_000), (2.0, 0)]).0, Heard::Nobody);
        assert_eq!(ear(0, &[(3.0, 3000)]).0, Heard::More);
    }

    #[test]
    fn text_is_cleaned() {
        assert_eq!(clean(" Сделай звук\n тише.", 0.0).as_deref(), Some("Сделай звук тише."));
        assert_eq!(clean("Напомни завтра...", 0.0).as_deref(), Some("Напомни завтра"));
        assert_eq!(clean("Напомни завтра…", 0.0).as_deref(), Some("Напомни завтра"));
    }

    #[test]
    fn inventions_are_dropped() {
        for t in ["", " . ", "♪", "Продолжение следует...", "Субтитры сделал DimaTorzok", "Thank you."] {
            assert_eq!(clean(t, 0.0), None, "{t}");
        }
        assert_eq!(clean("Привет", 0.95), None);
        assert!(clean("Напиши: продолжение следует", 0.0).is_some());
        assert!(clean("Спасибо", 0.0).is_some());
    }
}
