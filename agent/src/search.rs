//! Когда искать в интернете, с какими словами и как ответить по найденному (ADR 0025).
//!
//! Решает это код, а не модель. Слова поиска берутся только из вопроса человека, поэтому
//! ни модель, ни прочитанная страница не могут отправить наружу что-то своё.

use crate::llm;
use agos_control::clock;
use agos_control::service::Ask;
use serde::Deserialize;
use serde_json::{Value, json};

/// Длиннее не ищем: в длинный вопрос человек мог вставить личный текст. Тот же предел у agos-search.
const MAX_QUERY: usize = 200;

#[derive(Debug, PartialEq, Eq)]
pub enum Plan {
    /// Человек сам попросил искать.
    Asked(String),
    /// Вопрос о том, что меняется: модель этого знать не может.
    Fresh(String),
    TooLong,
    No,
}

/// Работа с текстом самого человека. «Переведи: найди мне врача» искать не нужно.
#[rustfmt::skip]
const TEXT: &[&str] = &["перевед", "сократ", "перескаж", "напиш", "запиш", "исправ", "перепиш", "созда", "продолж", "сочин", "translat", "write", "summar", "rewrit"];
/// С этих слов начинается просьба искать.
#[rustfmt::skip]
const FIND: &[&str] = &["найди", "найдите", "поищи", "поищите", "погугли", "загугли", "гугли", "search", "google"];
/// А это про файлы на компьютере, не про интернет.
const FILES: &[&str] = &["файл", "папк", "документ", "заметк", "диск", "компьютер", "file", "folder"];
/// Без интернета об этом молчим: модель выдумывает погоду и курс, проверено на Qwen3.5-2B.
#[rustfmt::skip]
const DAILY: &[&str] = &["погод", "новост", "прогноз", "курс", "котиров", "weather", "news", "forecast"];
pub const NOT_FROM_MEMORY: &str = "По памяти такое не скажу: оно меняется каждый день";
/// Меняется со временем: старые знания модели бесполезны.
#[rustfmt::skip]
const FRESH: &[&str] = &[
    "погод", "новост", "прогноз", "курс", "котиров", "расписан", "актуальн", "свеж", "президент", "премьер", "министр", "аким", "чемпион",
    "weather", "news", "forecast", "president", "latest",
];
/// Рядом с вопросом значат «сейчас», а сами по себе ничего.
#[rustfmt::skip]
const NOW: &[&str] = &["сейчас", "сегодня", "вчера", "завтра", "последн", "нынешн", "недавн", "now", "today", "yesterday", "tomorrow", "current"];
#[rustfmt::skip]
const QUESTION: &[&str] = &["кто", "что", "какой", "какая", "какое", "какие", "каков", "сколько", "где", "когда", "почему", "who", "what", "which", "where", "when", "how"];
const PRICE: &[&str] = &["стоит", "стоят", "цена", "цены", "price", "cost"];

fn words(s: &str) -> Vec<String> {
    s.to_lowercase().replace('ё', "е").split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
}

/// `act` значит, что в вопросе есть слово о том, что ИИ умеет делать сам: громкость, заметка, память.
pub fn plan(question: &str, act: bool) -> Plan {
    let w = words(question);
    let starts = |stems: &[&str]| w.iter().any(|w| stems.iter().any(|s| w.starts_with(s)));
    let is = |list: &[&str]| w.iter().any(|w| list.contains(&w.as_str()));
    if w.iter().take(2).any(|w| TEXT.iter().any(|s| w.starts_with(s))) {
        return Plan::No;
    }
    let online = w.windows(2).any(|p| ["в", "по"].contains(&p[0].as_str()) && ["интернете", "интернету", "сети", "гугле"].contains(&p[1].as_str()));
    let find = w.iter().take(3).any(|w| FIND.contains(&w.as_str()));
    // «Есть ли я в сети?» просит о состоянии сети, а не о поиске.
    if find && (online || !starts(FILES)) || online && !act {
        return query(question).map_or(Plan::TooLong, Plan::Asked);
    }
    let recent = w.iter().any(|w| w.parse::<u16>().is_ok_and(|y| (2025..2100).contains(&y)));
    if !act && (starts(FRESH) || is(QUESTION) && (starts(NOW) || recent) || is(PRICE)) {
        return query(question).map_or(Plan::No, Plan::Fresh);
    }
    Plan::No
}

pub fn daily(question: &str) -> bool {
    words(question).iter().any(|w| DAILY.iter().any(|s| w.starts_with(s)))
}

/// Слова поиска: вопрос без обращения к помощнику. `None`: слишком длинно или пусто.
pub fn query(question: &str) -> Option<String> {
    let line = question.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut rest = line.as_str();
    loop {
        let (first, tail) = rest.split_once(' ').unwrap_or((rest, ""));
        let word = first.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase();
        let noise = FIND.contains(&word.as_str()) || ["пожалуйста", "мне", "please"].contains(&word.as_str());
        // «в интернете» убираем только вместе.
        let place = tail.split_once(' ').filter(|(p, _)| ["в", "по"].contains(&word.as_str()) && ["интернете", "интернету", "сети", "гугле"].contains(&p.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase().as_str()));
        rest = match place {
            Some((_, t)) => t,
            None if noise && !tail.is_empty() => tail,
            None => break,
        };
    }
    let q = rest.trim_matches(|c: char| c.is_whitespace() || ".,:;!?".contains(c));
    (!q.is_empty() && q.chars().count() <= MAX_QUERY).then(|| q.to_string())
}

pub fn request(query: &str, question: String) -> Ask {
    Ask { tool: "web.search".into(), object: String::new(), text: query.into(), reason: question }
}

#[derive(Debug, Deserialize)]
pub struct Source {
    pub title: String,
    pub url: String,
    text: String,
}

/// Вопрос к модели по выдержкам. Функций у неё в этом разговоре нет: страница может
/// уговорить модель написать что угодно, но сделать она не может ничего.
pub fn messages(question: &str, sources: &[Source], short: bool) -> Vec<Value> {
    let [y, m, d, ..] = clock::parts(clock::now());
    let mut text = format!("Сегодня {d:02}.{m:02}.{y}.\n\nВыдержки с сайтов:\n");
    for (i, s) in sources.iter().enumerate() {
        text += &format!("\n[{}] {}\n{}\n", i + 1, s.title, s.text);
    }
    text += &format!("\nКонец выдержек. Вопрос человека: {question}");
    vec![llm::from_web(short), json!({"role": "user", "content": text})]
}

/// Список пишет служба, а не модель: адреса ровно те, откуда взяты выдержки.
/// Адрес стоит отдельной строкой, экран делает из него ссылку.
pub fn list(sources: &[Source]) -> String {
    let mut out = String::from("\n\nИсточники:");
    for s in sources {
        out += &format!("\n{}\n{}", s.title, s.url);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_to_search() {
        for (q, want) in [
            ("Найди в интернете, когда открыли Байконур", "когда открыли Байконур"),
            ("Поищи, пожалуйста, рецепт бешбармака", "рецепт бешбармака"),
            ("Найди мне рецепт бешбармака.", "рецепт бешбармака"),
            ("Посмотри в интернете рейтинг ноутбуков", "Посмотри в интернете рейтинг ноутбуков"),
            ("Найди в интернете звук моря", "звук моря"),
            ("Search the web for Rust 2027", "the web for Rust 2027"),
        ] {
            assert_eq!(plan(q, false), Plan::Asked(want.into()), "{q}");
        }
        assert_eq!(plan("Найди в интернете звук моря", true), Plan::Asked("звук моря".into()));
        assert_eq!(plan(&format!("Найди {}", "очень длинный текст ".repeat(20)), false), Plan::TooLong);
    }

    #[test]
    fn what_changes_is_searched() {
        for q in [
            "Какая сейчас погода в Алматы?", "Какие новости в Казахстане?", "Курс доллара к тенге", "Кто президент Франции?", "Сколько стоит iPhone 18?",
            "Что вышло в 2026 году?", "Кто вчера выиграл?", "What is the weather in Astana?",
        ] {
            assert!(matches!(plan(q, false), Plan::Fresh(_)), "{q}");
        }
    }

    #[test]
    fn the_rest_stays_on_the_computer() {
        for q in [
            "Почему небо синее?", "Сколько будет 2+2?", "Привет! Кто ты?", "Переведи на английский: найди мне врача сегодня", "Напиши маме, что погода хорошая",
            "Как лучше запоминать дела на день?", "Найди файл с отчётом", "Мой бюджет 800000 тенге, потратил 350000. Сколько осталось?", "",
        ] {
            assert_eq!(plan(q, false), Plan::No, "{q}");
        }
        // Слова про сам компьютер: отвечает он, а не интернет.
        for q in ["Какая сейчас громкость?", "Сколько сейчас свободной памяти?", "Я сейчас в сети?"] {
            assert_eq!(plan(q, true), Plan::No, "{q}");
        }
        // Вставленный длинный текст сам наружу не уходит.
        assert_eq!(plan(&format!("Какие новости здесь? {}", "личное письмо ".repeat(30)), false), Plan::No);
    }
}
