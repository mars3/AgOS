//! Сколько потратил каждый агент. Число токенов сервис сам называет в конце ответа.
//! Хранятся только числа по дням, ни вопросов, ни ответов здесь нет.

use crate::wire::Spent;
use agos_control::clock;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

/// Сегодня и шесть дней до него.
const DAYS: u64 = 7;
/// Счёт приходит последним куском, раньше помнить нечего.
const TAIL: usize = 8 * 1024;

type Days = BTreeMap<u64, BTreeMap<String, u64>>;

pub struct Ledger {
    path: PathBuf,
    days: Mutex<Days>,
}

fn today() -> u64 {
    clock::now() / 86400
}

impl Ledger {
    /// Испорченный файл не мешает работать: счёт начнётся заново.
    pub fn open(dir: &Path) -> Ledger {
        let path = dir.join("spent.json");
        let days = fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Ledger { path, days: Mutex::new(days) }
    }

    fn days(&self) -> MutexGuard<'_, Days> {
        self.days.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn add(&self, day: u64, model: &str, tokens: u64) {
        let mut days = self.days();
        *days.entry(day).or_default().entry(model.into()).or_default() += tokens;
        days.retain(|d, _| d + DAYS > day);
        let text = serde_json::to_string(&*days).expect("числа всегда JSON");
        let new = self.path.with_extension("new");
        if let Err(e) = fs::write(&new, text).and_then(|()| fs::rename(&new, &self.path)) {
            eprintln!("agos-cloud: расход не записан: {e}");
        }
    }

    pub fn sum(&self, models: impl Iterator<Item = String>) -> Vec<Spent> {
        self.sum_on(today(), models)
    }

    fn sum_on(&self, day: u64, models: impl Iterator<Item = String>) -> Vec<Spent> {
        let days = self.days();
        models
            .map(|model| {
                let of = |d: &BTreeMap<String, u64>| d.get(&model).copied().unwrap_or(0);
                let today = days.get(&day).map_or(0, of);
                let week = days.range((day + 1).saturating_sub(DAYS)..=day).map(|(_, d)| of(d)).sum();
                Spent { today, week, model }
            })
            .collect()
    }

    pub fn meter(&self, model: String) -> Meter<'_> {
        Meter { ledger: self, model, tail: vec![] }
    }
}

/// Слушает ответ и в конце записывает расход.
pub struct Meter<'a> {
    ledger: &'a Ledger,
    model: String,
    tail: Vec<u8>,
}

impl Meter<'_> {
    pub fn hear(&mut self, bytes: &[u8]) {
        self.tail.extend_from_slice(bytes);
        let extra = self.tail.len().saturating_sub(TAIL);
        self.tail.drain(..extra);
    }
}

impl Drop for Meter<'_> {
    fn drop(&mut self) {
        let tokens = count(&String::from_utf8_lossy(&self.tail));
        if tokens > 0 {
            self.ledger.add(today(), &self.model, tokens);
        }
    }
}

/// Последний счёт в ответе. Внутри слов агента кавычки экранированы, поэтому подделать его текстом нельзя.
fn count(tail: &str) -> u64 {
    let Some((_, usage)) = tail.rsplit_once("\"usage\":") else { return 0 };
    let number = |name: &str| -> u64 {
        let Some((_, rest)) = usage.split_once(&format!("\"{name}\":")) else { return 0 };
        rest.trim_start().chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap_or(0)
    };
    number("prompt_tokens").saturating_add(number("completion_tokens"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bill_is_read_from_the_end() {
        assert_eq!(count(r#"data: {"choices":[],"usage":{"prompt_tokens": 120,"completion_tokens":30,"total_tokens":150}}"#), 150);
        assert_eq!(count(r#"data: {"choices":[{"delta":{"content":"\"usage\":{\"prompt_tokens\":9}"}}]}"#), 0);
        assert_eq!(count(r#"{"usage":null}"#), 0);
    }

    #[test]
    fn a_week_and_not_more() {
        let dir = std::env::temp_dir().join(format!("agos-spent-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let l = Ledger::open(&dir);
        for (day, tokens) in [(100, 1000), (103, 10), (107, 2), (109, 3), (109, 4)] {
            l.add(day, "a/x", tokens);
        }
        l.add(109, "b/y", 50);
        let two = || ["a/x", "c/z"].map(String::from).into_iter();
        let want = [Spent { model: "a/x".into(), today: 7, week: 19 }, Spent { model: "c/z".into(), today: 0, week: 0 }];
        assert_eq!(l.sum_on(109, two()), want);
        assert_eq!(Ledger::open(&dir).sum_on(109, two()), want, "после перезапуска то же");
        assert_eq!(l.sum_on(110, two())[0].week, 9);
        fs::write(dir.join("spent.json"), "мусор").unwrap();
        assert_eq!(Ledger::open(&dir).sum_on(109, two())[0].week, 0);
        fs::remove_dir_all(&dir).unwrap();
    }
}
