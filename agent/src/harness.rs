//! Как работает локальная модель, сверх того, что зашито в AgOS (ADR 0065): указания, свои навыки,
//! температура и длина ответа. Меняет человек в окне «Обучение» и подключённые ИИ, без вопроса.
//! Прав это не даёт и не отнимает: действия по-прежнему проходят службу прав.
//! Файл общий с экраном, поэтому зависит только от serde.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

pub const HARNESS: &str = "/var/agos/ai/learn/harness.json";

/// Всё это читается моделью перед ответом: длиннее не влезает в окно 2B вместе с разговором.
pub const MAX_INSTRUCTIONS: usize = 2000;
pub const MAX_SKILL: usize = 1000;
pub const MAX_SKILLS: usize = 20;

/// Навык: текст, который модель получает, когда в просьбе есть одно из слов.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Skill {
    pub name: String,
    pub words: Vec<String>,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Harness {
    /// Что модель читает перед каждым ответом.
    pub instructions: String,
    pub skills: Vec<Skill>,
    /// Пусто: как задано в AgOS.
    pub temperature: Option<f64>,
    /// Самый длинный ответ в токенах. Пусто: как задано в AgOS.
    pub max_tokens: Option<u32>,
}

/// Изменения по частям: что не названо, остаётся. Навык с пустым текстом убирается.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Change {
    pub instructions: Option<String>,
    pub skills: Vec<Skill>,
    /// Ноль и меньше: вернуть обычную.
    pub temperature: Option<f64>,
    pub max_tokens: Option<u32>,
}

impl Harness {
    pub fn changed(&self, c: Change) -> Result<Harness, String> {
        let mut new = self.clone();
        if let Some(text) = c.instructions {
            new.instructions = text.trim().into();
        }
        for mut s in c.skills {
            (s.name, s.text) = (s.name.trim().into(), s.text.trim().into());
            s.words = s.words.iter().map(|w| w.trim().to_lowercase()).filter(|w| !w.is_empty()).collect();
            if s.name.is_empty() || s.name.chars().count() > 60 {
                return Err("У навыка должно быть имя не длиннее 60 знаков".into());
            }
            if !s.text.is_empty() && (s.words.is_empty() || s.words.len() > 20 || s.words.iter().any(|w| w.chars().count() < 3)) {
                return Err("Навыку нужны слова, по которым он включается: от одного до двадцати, не короче трёх букв".into());
            }
            new.skills.retain(|old| old.name != s.name);
            if !s.text.is_empty() {
                new.skills.push(s);
            }
        }
        if let Some(t) = c.temperature {
            new.temperature = (t > 0.0).then_some(t);
        }
        if let Some(n) = c.max_tokens {
            new.max_tokens = (n > 0).then_some(n);
        }
        new.check()?;
        Ok(new)
    }

    pub fn check(&self) -> Result<(), String> {
        if self.instructions.chars().count() > MAX_INSTRUCTIONS {
            return Err(format!("Указания длиннее {MAX_INSTRUCTIONS} знаков"));
        }
        if self.skills.len() > MAX_SKILLS || self.skills.iter().any(|s| s.text.chars().count() > MAX_SKILL) {
            return Err(format!("Навыков не больше {MAX_SKILLS}, каждый не длиннее {MAX_SKILL} знаков"));
        }
        if self.temperature.is_some_and(|t| !(t > 0.0 && t <= 1.5)) {
            return Err("Температура от 0 до 1.5".into());
        }
        if self.max_tokens.is_some_and(|n| !(32..=2048).contains(&n)) {
            return Err("Длина ответа от 32 до 2048 токенов".into());
        }
        Ok(())
    }

    /// Тексты навыков, чьи слова есть в просьбе.
    pub fn matched(&self, question: &str) -> String {
        let q = question.to_lowercase();
        let fits = self.skills.iter().filter(|s| s.words.iter().any(|w| q.contains(w)));
        fits.map(|s| s.text.as_str()).collect::<Vec<_>>().join("\n")
    }
}

/// Нет файла или он испорчен: модель работает как из коробки.
pub fn read(path: &Path) -> Harness {
    let h: Harness = fs::read(path).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
    if h.check().is_ok() { h } else { Harness::default() }
}

fn save(path: &Path, h: &Harness) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut f = fs::File::create(&new)?;
    f.write_all(&serde_json::to_vec_pretty(h)?)?;
    f.sync_all()?;
    fs::rename(new, path)
}

/// Прежний вариант остаётся рядом, чтобы к нему можно было вернуться.
fn before(path: &Path) -> std::path::PathBuf {
    path.with_extension("prev")
}

pub fn write(path: &Path, change: Change) -> Result<Harness, String> {
    let old = read(path);
    let new = old.changed(change)?;
    if new != old {
        save(&before(path), &old).and_then(|()| save(path, &new)).map_err(|e| format!("Не записалось: {e}"))?;
    }
    Ok(new)
}

/// Меняет местами нынешний и прежний вариант.
pub fn back(path: &Path) -> Result<Harness, String> {
    let prev = before(path);
    if !prev.is_file() {
        return Err("Прежнего варианта нет".into());
    }
    let (was, now) = (read(&prev), read(path));
    save(&prev, &now).and_then(|()| save(path, &was)).map_err(|e| format!("Не записалось: {e}"))?;
    Ok(was)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn skill(name: &str, word: &str, text: &str) -> Skill {
        Skill { name: name.into(), words: vec![word.into()], text: text.into() }
    }

    #[test]
    fn changes_and_returns() {
        let path = std::env::temp_dir().join(format!("agos-harness-{}.json", std::process::id()));
        let _ = (fs::remove_file(&path), fs::remove_file(before(&path)));
        assert_eq!(read(&path), Harness::default());
        assert!(back(&path).is_err());
        let one = write(&path, Change { instructions: Some(" Обращайся на ты ".into()), skills: vec![skill("отчёт", "Отчёт", "Пиши тремя строками")], ..Change::default() }).unwrap();
        assert_eq!((one.instructions.as_str(), one.matched("Мой ОТЧЁТ за день").as_str(), one.matched("привет").as_str()), ("Обращайся на ты", "Пиши тремя строками", ""));
        let two = write(&path, Change { skills: vec![skill("отчёт", "отчёт", "")], temperature: Some(0.7), ..Change::default() }).unwrap();
        assert_eq!((two.skills.len(), two.temperature, two.instructions.as_str()), (0, Some(0.7), "Обращайся на ты"));
        assert_eq!(back(&path).unwrap(), one);
        assert_eq!(back(&path).unwrap(), two);
        for bad in [
            Change { temperature: Some(9.0), ..Change::default() },
            Change { max_tokens: Some(5), ..Change::default() },
            Change { instructions: Some("я".repeat(MAX_INSTRUCTIONS + 1)), ..Change::default() },
            Change { skills: vec![skill("x", "а", "б")], ..Change::default() },
        ] {
            assert!(write(&path, bad).is_err());
        }
        assert_eq!(read(&path), two);
        fs::write(&path, "{не json").unwrap();
        assert_eq!(read(&path), Harness::default());
    }
}
