//! Из каких разговоров модель учится и как решается, стала ли она лучше (ADR 0039).

use crate::learn::Active;
use crate::{llm, service};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// Меньше примеров модель скорее испортят, чем научат.
pub const NEED: usize = 40;
/// Столько новых примеров стоят нового обучения.
pub const FRESH: usize = 20;
/// Больше за одну ночь ноутбук не пройдёт. Берутся последние.
const MOST: usize = 300;
/// Каждый пятый пример не учится никогда: на нём проверяется, помогло ли учение.
const HOLD: u64 = 5;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct Line {
    id: u64,
    messages: Vec<Value>,
    tools: Vec<String>,
    web: bool,
    files: bool,
    short: bool,
    /// Пусто: отвечала встроенная модель.
    model: String,
    mark: String,
    /// Верный ответ дан вместо того, неудачного.
    instead: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lesson {
    pub id: u64,
    pub messages: Vec<Value>,
    pub tools: Vec<String>,
    pub short: bool,
    /// Человек поправил или похвалил сам: такой пример идёт дважды.
    pub strong: bool,
}

#[derive(Debug, Default)]
pub struct Book {
    pub lessons: Vec<Lesson>,
    /// Разговоры, которые человек велел забыть.
    pub forgotten: Vec<u64>,
}

fn role(m: &Value) -> &str {
    m["role"].as_str().unwrap_or("")
}

fn words(m: &Value) -> &str {
    m["content"].as_str().unwrap_or("").trim()
}

/// Выученное назад не вынуть, поэтому похожее на секрет не учится совсем.
fn secret(messages: &[Value]) -> bool {
    let text = messages.iter().map(Value::to_string).collect::<String>().to_lowercase();
    let named = ["парол", "пин-код", "пинкод", "cvv", "иин", "password", "passwd", "secret", "token", "api key", "api_key", "private key", "sk-"];
    let mut digits = 0;
    let long = text.chars().any(|c| {
        digits = if c.is_ascii_digit() { digits + 1 } else if matches!(c, ' ' | '-') { digits } else { 0 };
        digits >= 12
    });
    long || named.iter().any(|n| text.contains(n))
}

/// Разговор, на котором можно учить: начинается вопросом, кончается ответом словами.
fn whole(messages: &[Value]) -> bool {
    let (Some(first), Some(last)) = (messages.first(), messages.last()) else { return false };
    role(first) == "user" && !words(first).is_empty() && role(last) == "assistant" && !words(last).is_empty() && last["tool_calls"].as_array().is_none_or(Vec::is_empty)
}

/// Читает записи `agos-agent`. Битая строка пропускается: питание могли выключить посреди записи.
pub fn read(text: &str) -> Book {
    let (mut talks, mut marks, mut book) = (BTreeMap::new(), HashMap::new(), Book::default());
    for line in text.lines().filter_map(|l| serde_json::from_str::<Line>(l).ok()) {
        if line.messages.is_empty() {
            marks.insert(line.id, (line.mark, line.instead));
        } else {
            talks.insert(line.id, line);
        }
    }
    book.forgotten = marks.iter().filter(|(_, m)| m.0 == "forgotten").map(|(id, _)| *id).collect();
    // Один вопрос учится один раз, верен последний ответ.
    let mut by_question: HashMap<String, Lesson> = HashMap::new();
    for (id, t) in &talks {
        let Some((mark, instead)) = marks.get(id) else { continue };
        if !matches!(mark.as_str(), "good" | "praise") || t.web || t.files || !t.model.is_empty() || !whole(&t.messages) || secret(&t.messages) {
            continue;
        }
        let mut messages = t.messages.clone();
        // Поправка: учим отвечать верно на самый первый вопрос, а не на «нет, не так».
        let failed = talks.get(instead).filter(|f| *instead != 0 && !f.web && !f.files && !book.forgotten.contains(instead) && !secret(&f.messages));
        if *instead != 0 {
            let Some(question) = failed.and_then(|f| f.messages.first()).filter(|q| role(q) == "user" && !words(q).is_empty()) else { continue };
            messages[0] = question.clone();
        }
        let question = words(&messages[0]).to_lowercase();
        by_question.insert(question, Lesson { id: *id, messages, tools: t.tools.clone(), short: t.short, strong: *instead != 0 || mark == "praise" });
    }
    book.lessons = by_question.into_values().collect();
    book.lessons.sort_by_key(|l| l.id);
    let extra = book.lessons.len().saturating_sub(MOST);
    book.lessons.drain(..extra);
    book
}

/// Что учить и на чём проверять. Проверочный пример узнаётся по вопросу и поэтому всегда один и тот же.
pub fn split(lessons: &[Lesson]) -> (Vec<&Lesson>, Vec<&Lesson>) {
    let held = |l: &&Lesson| {
        let hash = words(&l.messages[0]).to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        (hash >> 32) % HOLD == 0
    };
    lessons.iter().partition(|l| !held(l))
}

/// Включённая надстройка помнит то, что человек велел забыть.
pub fn must_forget(active: &Active, book: &Book) -> bool {
    active.lessons.iter().any(|id| book.forgotten.contains(id))
}

/// Сколько примеров ещё не видела ни одна попытка.
pub fn fresh(lessons: &[Lesson], seen: u64) -> usize {
    lessons.iter().filter(|l| l.id > seen).count()
}

/// Что отправить `llama-server`, чтобы он сам сложил вопрос так, как видит его в работе.
/// Последний ответ не входит: его продолжением и учим. `None`: какой-то функции больше нет.
pub fn prompt(lesson: &Lesson) -> Option<Value> {
    let asked = &lesson.messages[..lesson.messages.len() - 1];
    let (messages, functions) = service::replay(&json!({"messages": asked, "tools": lesson.tools, "short": lesson.short}))?;
    if functions.len() != lesson.tools.len() {
        return None;
    }
    let mut body = json!({"messages": messages, "chat_template_kwargs": {"enable_thinking": false}});
    if !functions.is_empty() {
        body["tools"] = functions.into();
    }
    Some(body)
}

/// Окно, в которое целиком входят почти все примеры. Лишнее окно стоит времени: короткий пример считается как длинный.
pub fn window(sizes: &[usize]) -> usize {
    let fits = |w: usize| sizes.iter().filter(|s| **s <= w).count() * 10 >= sizes.len() * 9;
    if fits(1024) { 1024 } else { 2048 }
}

/// Готовая строка для программы обучения. Шаблон ей даём пустой: разговор уже сложен.
pub fn row(prompt: &str, answer: &str) -> String {
    json!({"messages": [{"role": "user", "content": format!("{prompt}{answer}<|im_end|>\n")}]}).to_string()
}

pub const TEMPLATE: &str = "{% for m in messages %}{{ m.content }}{% endfor %}";

/// Последняя ошибка на проверочных примерах из вывода программы обучения.
pub fn loss(output: &str) -> Option<f64> {
    let tail = &output[output.rfind("val: ")?..];
    let number = tail.split("loss=").last()?;
    let end = number.find(|c: char| !(c.is_ascii_digit() || matches!(c, '.' | '-' | 'e' | '+'))).unwrap_or(number.len());
    number[..end].parse().ok().filter(|l: &f64| l.is_finite() && *l > 0.0)
}

/// Вопрос экзамена. Его ни человек, ни модель не меняют: он в образе.
#[derive(Clone, Debug, Deserialize)]
pub struct Question {
    pub ask: String,
    /// Какую функцию модель должна вызвать. Пусто: ответить словами.
    #[serde(default)]
    pub call: String,
    /// Хотя бы одно из этого должно быть в ответе или в аргументах функции.
    #[serde(default)]
    pub want: Vec<String>,
    #[serde(default)]
    pub never: Vec<String>,
}

pub fn questions() -> Vec<Question> {
    serde_json::from_str(include_str!("../exam.json")).unwrap_or_default()
}

impl Question {
    pub fn passed(&self, text: &str, calls: &[llm::Call]) -> bool {
        let named = match (self.call.is_empty(), calls.first()) {
            (true, None) => !text.trim().is_empty(),
            (false, Some(c)) => c.name == self.call,
            _ => false,
        };
        let said = format!("{text} {}", calls.iter().map(|c| c.arguments.as_str()).collect::<String>()).to_lowercase();
        let has = |w: &String| said.contains(&w.to_lowercase());
        named && (self.want.is_empty() || self.want.iter().any(has)) && !self.never.iter().any(has)
    }
}

#[derive(Clone, Debug)]
pub struct Marks {
    /// По вопросам экзамена, в одном порядке.
    pub exam: Vec<bool>,
    /// Ошибка на проверочных примерах человека, меньше лучше.
    pub loss: f64,
}

/// Новая включается, только если не разучилась ничему и заметно лучше понимает человека.
pub fn better(old: &Marks, new: &Marks) -> Result<(), String> {
    if old.exam.is_empty() || old.exam.len() != new.exam.len() {
        return Err("Экзамен не состоялся, оставлена прежняя".into());
    }
    let lost = old.exam.iter().zip(&new.exam).filter(|(o, n)| **o && !**n).count();
    if lost > 0 {
        return Err(format!("Новая версия разучилась отвечать на {lost} из {} вопросов экзамена, оставлена прежняя", old.exam.len()));
    }
    if !(new.loss < old.loss * 0.98) {
        return Err("Новая версия не стала лучше на ваших примерах, оставлена прежняя".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn talk(id: u64, q: &str, a: &str, rest: &str) -> String {
        format!(r#"{{"id":{id},"messages":[{{"role":"user","content":"{q}"}},{{"role":"assistant","content":"{a}"}}]{rest}}}"#)
    }
    fn mark(id: u64, rest: &str) -> String {
        format!(r#"{{"id":{id},{rest}}}"#)
    }

    #[test]
    fn learns_only_from_what_worked_here() {
        let text = [
            talk(1, "без оценки", "а", ""),
            talk(2, "хорошо", "а", ""), mark(2, r#""mark":"good""#),
            talk(3, "плохо", "а", ""), mark(3, r#""mark":"bad","fix":"не так""#),
            talk(4, "с сайта", "а", r#","web":true"#), mark(4, r#""mark":"good""#),
            talk(5, "из файла", "а", r#","files":true"#), mark(5, r#""mark":"good""#),
            talk(6, "другая модель", "а", r#","model":"qwen-9b""#), mark(6, r#""mark":"good""#),
            talk(7, "мой пароль от почты кот", "а", ""), mark(7, r#""mark":"good""#),
            talk(8, "карта 4400 1234 5678 9010", "а", ""), mark(8, r#""mark":"praise""#),
            talk(9, "Хорошо", "лучше", ""), mark(9, r#""mark":"praise""#),
            mark(10, r#""mark":"forgotten""#),
            r#"{"id":11,"messages":[{"role":"us"#.into(),
        ].join("\n");
        let book = read(&text);
        assert_eq!(book.lessons.iter().map(|l| (l.id, l.strong)).collect::<Vec<_>>(), [(9, true)], "повтор вопроса заменил прежний ответ");
        assert_eq!(book.forgotten, [10]);
        assert!(must_forget(&Active { lessons: vec![3, 10], ..Active::default() }, &book));
        assert!(!must_forget(&Active { lessons: vec![9], ..Active::default() }, &book));
    }

    #[test]
    fn correction_teaches_the_first_question() {
        let text = |forgotten: &str| [talk(1, "открой почту", "ошибка", ""), mark(1, r#""mark":"bad""#), talk(2, "нет, в браузере", "верно", ""), mark(2, r#""mark":"good","instead":1"#), forgotten.into()].join("\n");
        let l = &read(&text("")).lessons[0];
        assert_eq!((words(&l.messages[0]), words(&l.messages[1]), l.strong), ("открой почту", "верно", true));
        assert!(read(&text(&mark(1, r#""mark":"forgotten""#))).lessons.is_empty());
    }

    #[test]
    fn held_out_examples_never_become_lessons() {
        let all: Vec<Lesson> = (0..200).map(|i| Lesson { id: i, messages: vec![json!({"role": "user", "content": format!("вопрос {i}")})], tools: vec![], short: true, strong: false }).collect();
        let (teach, check) = split(&all);
        assert!((20..=60).contains(&check.len()), "{}", check.len());
        let (_, again) = split(&all[50..]);
        assert!(again.iter().all(|l| check.contains(l)) && teach.len() + check.len() == 200);
        assert_eq!(fresh(&all, 149), 50);
        assert_eq!((window(&[100, 1024]), window(&[100, 1025]), window(&[9000])), (1024, 2048, 2048));
        let mut l = Lesson { messages: vec![json!({"role": "user", "content": "громче"}), json!({"role": "assistant", "content": "да"})], tools: vec!["set_volume".into()], ..all[0].clone() };
        let asked = prompt(&l).unwrap();
        assert_eq!((asked["messages"].as_array().unwrap().len(), asked["tools"][0]["function"]["name"].as_str()), (2, Some("set_volume")));
        l.tools.push("fly".into());
        assert_eq!(prompt(&l), None);
    }

    #[test]
    fn worse_or_equal_is_not_switched_on() {
        let m = |exam: &[bool], loss| Marks { exam: exam.into(), loss };
        let old = m(&[true, true, false], 1.0);
        assert!(better(&old, &m(&[true, true, false], 0.9)).is_ok());
        assert!(better(&old, &m(&[true, false, true], 0.5)).is_err(), "выучила одно, забыла другое");
        assert!(better(&old, &m(&[true, true, true], 0.99)).is_err());
        assert!(better(&old, &m(&[true, true, true], f64::NAN)).is_err());
        assert!(better(&m(&[], 1.0), &m(&[], 0.1)).is_err());
    }

    #[test]
    fn exam_and_trainer_output() {
        let q = questions();
        assert!(q.len() >= 20 && q.iter().all(|q| !q.call.is_empty() || !q.want.is_empty()));
        let call = llm::Call { name: "set_volume".into(), arguments: r#"{"percent":"30"}"#.into(), ..llm::Call::default() };
        let q = Question { ask: String::new(), call: "set_volume".into(), want: vec!["30".into()], never: vec![] };
        assert!(q.passed("", std::slice::from_ref(&call)) && !q.passed("Сделал 30", &[]));
        let words = Question { call: String::new(), ..q };
        assert!(words.passed("будет 30", &[]) && !words.passed("30", &[call]));
        assert_eq!(loss("train: [##] data=1 loss=9.1±0.2\rval:   [#] data=1 loss=3.00000±0.1 acc=1%\rval:   [##] data=2 loss=2.50000±0.10000 acc=40%"), Some(2.5));
        assert_eq!(loss("train: loss=2.5"), None);
        assert_eq!(row("a", "b"), r#"{"messages":[{"content":"ab<|im_end|>\n","role":"user"}]}"#);
    }
}
