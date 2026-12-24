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

/// Есть ли в записи что-то громче тишины. На тишине Whisper выдумывает текст,
/// поэтому такую запись модели не отдаём.
pub fn has_sound(pcm: &[i16]) -> bool {
    const FRAME: usize = RATE / 50;
    /// Примерно −50 дБ от полной шкалы.
    const QUIET: f64 = 100.0;
    /// 0,1 секунды: щелчок клавиши короче.
    const ENOUGH: usize = 5;
    let loud = pcm.chunks_exact(FRAME).filter(|frame| {
        let power: f64 = frame.iter().map(|&s| f64::from(s).powi(2)).sum();
        (power / FRAME as f64).sqrt() > QUIET
    });
    loud.count() >= ENOUGH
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
