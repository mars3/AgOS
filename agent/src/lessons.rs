//! Из каких разговоров модель учится и как решается, стала ли она лучше (ADR 0043).

use crate::learn::{Active, Pair};
use crate::{llm, service, skills};
use agos_control::apps::{self, App};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap};

/// В пробе хватило 60 коротких. Меньше сорока не мерили.
pub const NEED: usize = 40;
/// Больше ноутбук за ночь не пройдёт. Берутся последние.
const MOST: usize = 300;
/// Длиннее этого пара в списке не показывается целиком и в сравнении не участвует.
const LONG: usize = 1000;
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
    /// Кто предложил пару.
    by: String,
    /// Верный ответ дан вместо того, неудачного.
    instead: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Lesson {
    pub id: u64,
    pub messages: Vec<Value>,
    pub tools: Vec<String>,
    pub short: bool,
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

#[derive(Default)]
struct Mark {
    /// Человек сам сказал, что ответ верный. Собственная догадка ИИ («good») сюда не идёт.
    praised: bool,
    bad: bool,
    skipped: bool,
    instead: u64,
}

/// Читает записи `agos-agent` и свои. Битая строка пропускается: питание могли выключить посреди записи.
pub fn read(text: &str) -> Book {
    let (mut talks, mut marks, mut book) = (BTreeMap::new(), HashMap::<u64, Mark>::new(), Book::default());
    for line in text.lines().filter_map(|l| serde_json::from_str::<Line>(l).ok()) {
        if !line.messages.is_empty() {
            talks.insert(line.id, line);
            continue;
        }
        let m = marks.entry(line.id).or_default();
        match line.mark.as_str() {
            "praise" => (m.praised, m.bad) = (true, false),
            "bad" => m.bad = true,
            "skip" => m.skipped = true,
            "good" => m.instead = line.instead,
            "forgotten" => book.forgotten.push(line.id),
            _ => {}
        }
    }
    // Один вопрос учится один раз, верен последний ответ.
    let mut by_question: HashMap<String, Lesson> = HashMap::new();
    for (id, t) in &talks {
        let Some(m) = marks.get(id).filter(|m| m.praised && !m.bad && !m.skipped) else { continue };
        if book.forgotten.contains(id) || t.web || t.files || !t.model.is_empty() || !whole(&t.messages) || secret(&t.messages) {
            continue;
        }
        let mut messages = t.messages.clone();
        if m.instead != 0 {
            // Поправка: учим отвечать верно на самый первый вопрос, а не на «нет, не так».
            let failed = talks.get(&m.instead).filter(|f| !f.web && !f.files && !book.forgotten.contains(&m.instead) && !secret(&f.messages));
            let Some(question) = failed.and_then(|f| f.messages.first()).filter(|q| role(q) == "user" && !words(q).is_empty()) else { continue };
            messages[0] = question.clone();
        }
        let question = words(&messages[0]).to_lowercase();
        by_question.insert(question, Lesson { id: *id, messages, tools: t.tools.clone(), short: t.short });
    }
    book.lessons = by_question.into_values().collect();
    book.lessons.sort_by_key(|l| l.id);
    let extra = book.lessons.len().saturating_sub(MOST);
    book.lessons.drain(..extra);
    book
}

/// Строки для своей пары человека: такая же запись, как у разговора, и его же пометка.
pub fn own(id: u64, ask: &str, answer: &str, apps: &[App]) -> Result<String, String> {
    let (ask, answer) = (ask.trim(), answer.trim());
    if ask.is_empty() || answer.is_empty() || ask.chars().count() > LONG || answer.chars().count() > LONG {
        return Err("Нужны просьба и ответ, каждый не длиннее тысячи знаков".into());
    }
    let messages = [json!({"role": "user", "content": ask}), json!({"role": "assistant", "content": answer})];
    if secret(&messages) {
        return Err("Похоже на пароль или номер. Такое модель не учит: выученное назад не вынуть".into());
    }
    let tools: Vec<String> = skills::functions(ask, apps).iter().filter_map(|f| f["function"]["name"].as_str().map(Into::into)).collect();
    Ok(format!("{}\n{}\n", json!({"id": id, "messages": messages, "tools": tools, "short": true}), json!({"id": id, "mark": "praise"})))
}

/// Список для человека: ровно то, что уйдёт в обучение.
pub fn pairs(lessons: &[Lesson]) -> Vec<Pair> {
    lessons.iter().map(|l| Pair { id: l.id, ask: words(&l.messages[0]).into(), answer: l.answer().into(), check: held(l), by: String::new() }).collect()
}

/// Предложенное подключёнными ИИ, чего человек ещё не принял и не убрал.
pub fn offered(text: &str) -> Vec<Pair> {
    let lines: Vec<Line> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    let marked = |id: u64, word: &str| lines.iter().any(|l| l.id == id && l.messages.is_empty() && l.mark == word);
    let talk = |id: u64| lines.iter().find(|l| l.id == id && !l.messages.is_empty());
    let offers = lines.iter().filter(|l| l.messages.is_empty() && l.mark == "offered");
    offers
        .filter(|o| !marked(o.id, "praise") && !marked(o.id, "skip"))
        .filter_map(|o| talk(o.id).map(|t| (o, t)))
        .filter(|(_, t)| t.messages.len() > 1)
        .map(|(o, t)| Pair { id: o.id, ask: words(&t.messages[0]).into(), answer: words(&t.messages[t.messages.len() - 1]).into(), check: false, by: o.by.clone() })
        .collect()
}

/// Больше предложенного в очереди не держим: человек всё это читает сам.
pub const MAX_OFFERED: usize = 200;

/// Предложенная пара: та же запись, что своя, но без «верно».
pub fn offer(id: u64, ask: &str, answer: &str, by: &str, apps: &[App]) -> Result<String, String> {
    let lines = own(id, ask, answer, apps)?;
    let talk = lines.lines().next().unwrap_or_default();
    Ok(format!("{talk}\n{}\n", json!({"id": id, "mark": "offered", "by": by.chars().take(40).collect::<String>()})))
}

impl Lesson {
    pub fn answer(&self) -> &str {
        self.messages.last().map_or("", words)
    }
}

/// Проверочный пример узнаётся по вопросу и поэтому всегда один и тот же.
fn held(l: &Lesson) -> bool {
    let hash = words(&l.messages[0]).to_lowercase().bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    (hash >> 32) % HOLD == 0
}

/// Что учить и на чём проверять.
pub fn split(lessons: &[Lesson]) -> (Vec<&Lesson>, Vec<&Lesson>) {
    lessons.iter().partition(|l| !held(l))
}

/// Включённая надстройка помнит то, что человек велел забыть.
pub fn must_forget(active: &Active, book: &Book) -> bool {
    active.lessons.iter().any(|id| book.forgotten.contains(id))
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

/// Вопрос экзамена или обычная просьба, как их задал бы `agos-agent`.
pub fn plain(question: &str) -> Value {
    let functions = skills::functions(question, &apps::load());
    let mut body = json!({"messages": [llm::system(llm::Mode::of(&functions), true, ""), {"role": "user", "content": question}], "chat_template_kwargs": {"enable_thinking": false}});
    if !functions.is_empty() {
        body["tools"] = functions.into();
    }
    body
}

/// Обычные просьбы. Ответов к ним нет: программа обучения следит, чтобы модель начинала отвечать на них как раньше.
pub fn usual() -> Vec<String> {
    serde_json::from_str(include_str!("../usual.json")).unwrap_or_default()
}

/// Так программа обучения подписывает слой: какие примеры в нём, служба помнит по этому номеру.
pub fn signed(layer: &[u8]) -> Option<u64> {
    const MARK: &[u8] = b"agos-pack-";
    let head = &layer[..layer.len().min(1 << 16)];
    if !head.starts_with(b"GGUF") {
        return None;
    }
    let at = head.windows(MARK.len()).position(|w| w == MARK)? + MARK.len();
    let digits: String = head[at..].iter().take(20).take_while(|b| b.is_ascii_digit()).map(|b| char::from(*b)).collect();
    digits.parse().ok()
}

/// Насколько ответ похож на принятый человеком, от 0 до 1: доля общих знаков в том же порядке.
pub fn alike(said: &str, right: &str) -> f64 {
    let cut = |t: &str| t.trim().chars().take(LONG).collect::<Vec<_>>();
    let (a, b) = (cut(said), cut(right));
    let mut row = vec![0_u32; b.len() + 1];
    for x in &a {
        let mut corner = 0;
        for (j, y) in b.iter().enumerate() {
            let up = row[j + 1];
            row[j + 1] = if x == y { corner + 1 } else { up.max(row[j]) };
            corner = up;
        }
    }
    if a.is_empty() || b.is_empty() { 0.0 } else { 2.0 * f64::from(row[b.len()]) / (a.len() + b.len()) as f64 }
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
    /// Насколько ответы на проверочные просьбы похожи на принятые человеком, от 0 до 1.
    pub alike: f64,
}

/// Новая включается, только если не разучилась ничему и заметно лучше понимает человека.
pub fn better(old: &Marks, new: &Marks) -> Result<(), String> {
    if old.exam.is_empty() || old.exam.len() != new.exam.len() {
        return Err("Экзамен не состоялся, оставлена прежняя".into());
    }
    let lost = old.exam.iter().zip(&new.exam).filter(|(o, n)| **o && !**n).count();
    if lost > 0 {
        return Err(format!("С новым слоем модель разучилась отвечать на {lost} из {} обычных вопросов. Оставлена прежняя", old.exam.len()));
    }
    if !(new.alike >= old.alike + 0.02) {
        return Err("Новый слой не помог: на проверочные просьбы модель отвечает так же, как раньше. Оставлена прежняя".into());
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
    fn learns_only_what_the_person_accepted() {
        let praise = r#""mark":"praise""#;
        let text = [
            talk(1, "без оценки", "а", ""),
            talk(2, "ИИ сам решил, что удалось", "а", ""), mark(2, r#""mark":"good""#),
            talk(3, "плохо", "а", ""), mark(3, praise), mark(3, r#""mark":"bad","fix":"не так""#),
            talk(4, "с сайта", "а", r#","web":true"#), mark(4, praise),
            talk(5, "из файла", "а", r#","files":true"#), mark(5, praise),
            talk(6, "другая модель", "а", r#","model":"qwen-9b""#), mark(6, praise),
            talk(7, "мой пароль от почты кот", "а", ""), mark(7, praise),
            talk(8, "карта 4400 1234 5678 9010", "а", ""), mark(8, praise),
            talk(9, "Хорошо", "старый", ""), mark(9, praise),
            mark(10, r#""mark":"forgotten""#),
            talk(11, "хорошо", "лучше", ""), mark(11, praise),
            talk(12, "убрано из списка", "а", ""), mark(12, praise), mark(12, r#""mark":"skip""#),
            r#"{"id":13,"messages":[{"role":"us"#.into(),
        ].join("\n");
        let book = read(&text);
        assert_eq!(pairs(&book.lessons).iter().map(|p| (p.id, p.ask.as_str(), p.answer.as_str())).collect::<Vec<_>>(), [(11, "хорошо", "лучше")], "повтор вопроса заменил прежний ответ");
        assert_eq!(book.forgotten, [10]);
        assert!(must_forget(&Active { lessons: vec![3, 10], ..Active::default() }, &book));
        assert!(!must_forget(&Active { lessons: vec![11], ..Active::default() }, &book));
    }

    #[test]
    fn correction_teaches_the_first_question() {
        let text = |more: &str| [talk(1, "открой почту", "ошибка", ""), mark(1, r#""mark":"bad""#), talk(2, "нет, в браузере", "верно", ""), mark(2, r#""mark":"good","instead":1"#), more.into()].join("\n");
        assert!(read(&text("")).lessons.is_empty(), "человек ещё не сказал, что теперь верно");
        let praised = text(&mark(2, r#""mark":"praise""#));
        let p = &pairs(&read(&praised).lessons)[0];
        assert_eq!((p.ask.as_str(), p.answer.as_str()), ("открой почту", "верно"));
        assert!(read(&format!("{praised}\n{}", mark(1, r#""mark":"forgotten""#))).lessons.is_empty());
    }

    #[test]
    fn offered_pairs_wait_for_the_person() {
        let text = offer(7, "громче", "Сделано.", "Claude Code (MCP)", &[]).unwrap();
        assert!(read(&text).lessons.is_empty());
        let o = offered(&text);
        assert_eq!((o.len(), o[0].id, o[0].by.as_str()), (1, 7, "Claude Code (MCP)"));
        for mark in ["praise", "skip"] {
            let after = format!("{text}{}\n", json!({"id": 7, "mark": mark}));
            assert!(offered(&after).is_empty(), "{mark}");
        }
        assert_eq!(read(&format!("{text}{}\n", json!({"id": 7, "mark": "praise"}))).lessons.len(), 1);
        assert!(offer(8, "мой пароль", "кот", "x", &[]).is_err());
    }

    #[test]
    fn own_pairs() {
        let line = own(5, " Сделай громкость 30 процентов ", "Готово.", &[]).unwrap();
        let l = &read(&line).lessons[0];
        assert_eq!((words(&l.messages[0]), l.answer(), l.tools.contains(&"set_volume".to_string())), ("Сделай громкость 30 процентов", "Готово.", true));
        for (a, b) in [("", "б"), ("а", " "), ("мой пароль", "кот")] {
            assert!(own(5, a, b, &[]).is_err());
        }
    }

    #[test]
    fn held_out_examples_never_become_lessons() {
        let all: Vec<Lesson> = (0..200).map(|i| Lesson { id: i, messages: vec![json!({"role": "user", "content": format!("вопрос {i}")})], tools: vec![], short: true }).collect();
        let (teach, check) = split(&all);
        assert!((20..=60).contains(&check.len()), "{}", check.len());
        let (_, again) = split(&all[50..]);
        assert!(again.iter().all(|l| check.contains(l)) && teach.len() + check.len() == 200);
        assert_eq!(pairs(&all).iter().filter(|p| p.check).count(), check.len());
        let mut l = Lesson { messages: vec![json!({"role": "user", "content": "громче"}), json!({"role": "assistant", "content": "да"})], tools: vec!["set_volume".into()], ..all[0].clone() };
        let asked = prompt(&l).unwrap();
        assert_eq!((asked["messages"].as_array().unwrap().len(), asked["tools"][0]["function"]["name"].as_str()), (2, Some("set_volume")));
        l.tools.push("fly".into());
        assert_eq!(prompt(&l), None);
    }

    #[test]
    fn worse_or_equal_is_not_switched_on() {
        let m = |exam: &[bool], alike| Marks { exam: exam.into(), alike };
        let old = m(&[true, true, false], 0.5);
        assert!(better(&old, &m(&[true, true, false], 0.6)).is_ok());
        assert!(better(&old, &m(&[true, false, true], 0.9)).is_err(), "выучила одно, забыла другое");
        assert!(better(&old, &m(&[true, true, true], 0.51)).is_err());
        assert!(better(&old, &m(&[true, true, true], f64::NAN)).is_err());
        assert!(better(&m(&[], 0.0), &m(&[], 1.0)).is_err());
    }

    #[test]
    fn exam_and_layer() {
        let q = questions();
        assert!(q.len() >= 20 && q.iter().all(|q| !q.call.is_empty() || !q.want.is_empty()));
        assert!(usual().len() >= 20 && usual().iter().all(|u| q.iter().all(|q| q.ask != *u)), "экзамен не подсказан");
        let call = llm::Call { name: "set_volume".into(), arguments: r#"{"percent":"30"}"#.into(), ..llm::Call::default() };
        let q = Question { ask: String::new(), call: "set_volume".into(), want: vec!["30".into()], never: vec![] };
        assert!(q.passed("", std::slice::from_ref(&call)) && !q.passed("Сделал 30", &[]));
        let words = Question { call: String::new(), ..q };
        assert!(words.passed("будет 30", &[]) && !words.passed("30", &[call]));
        assert_eq!((alike("Сделано: кот", "Сделано: кот"), alike("", "а"), alike("абв", "где")), (1.0, 0.0, 0.0));
        assert!((alike("аб", "аббб") - 2.0 / 3.0).abs() < 0.001);
        assert_eq!((signed(b"GGUF..agos-pack-17.."), signed(b"ELF.agos-pack-17"), signed(b"GGUF")), (Some(17), None, None));
    }
}
