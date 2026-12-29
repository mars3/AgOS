//! Вопрос к локальной модели. Протокол общий со службой: `agent/src/wire.rs`.

#[path = "../../agent/src/wire.rs"]
#[allow(dead_code)]
mod wire;

use crate::task::Task;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
pub use wire::State;

const SOCKET: &str = "/run/agos/agent.sock";

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    /// Ответ закончился. `Err` хранит объяснение для человека.
    End(Result<(), &'static str>),
}

/// Последний вопрос и ответ на него. Живут только в памяти экрана.
pub struct Talk {
    pub question: String,
    pub answer: String,
    pub error: Option<&'static str>,
    /// Есть, пока модель отвечает.
    running: Option<Wanted>,
}

/// Ответ ещё нужен. Исчез вместе с разговором: модель замолкает.
struct Wanted(Arc<AtomicBool>);

impl Drop for Wanted {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Relaxed);
    }
}

impl Talk {
    /// `find`: ответ обязательно искать в интернете. `front`: `app_id` окна, которое видит человек.
    pub fn start<M: Send + 'static>(question: String, find: bool, front: &str, tell: impl Fn(Piece) -> M + Send + 'static) -> (Talk, Task<M>) {
        let request = if find { format!("find\n{question}") } else { format!("ask {front}\n{question}") };
        let wanted = Arc::new(AtomicBool::new(true));
        let running = Some(Wanted(wanted.clone()));
        let task = Task::new(move |out| {
            let out = out.clone();
            std::thread::spawn(move || {
                let send = |piece| wanted.load(Ordering::Relaxed) && out.send(tell(piece)).is_ok();
                // Экран перестал слушать: выходим, сокет закрывается, модель замолкает.
                let end = wire::call(Path::new(SOCKET), &request, |t| send(Piece::Text(t.into())));
                send(Piece::End(match end {
                    Ok(State::Ready) => Ok(()),
                    Ok(state) => Err(explain(state)),
                    Err(_) => Err("Ответ оборвался. Попробуйте ещё раз"),
                }));
            });
        });
        (Talk { question, answer: String::new(), error: None, running }, task)
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn hear(&mut self, piece: Piece) {
        match piece {
            Piece::Text(t) => self.answer += &t,
            Piece::End(end) => {
                self.running = None;
                self.error = end.err();
            }
        }
    }
}

/// Ответ и адреса источников под ним. Список пишет служба: название, под ним адрес (`agent/src/search.rs`).
pub fn sources(answer: &str) -> (&str, Vec<(&str, &str)>) {
    let Some((text, list)) = answer.rsplit_once("\n\nИсточники:\n") else { return (answer, vec![]) };
    let lines: Vec<&str> = list.lines().collect();
    let found = lines.chunks(2).filter_map(|p| Some((*p.first()?, *p.get(1).filter(|u| u.starts_with("https://"))?))).collect();
    (text, found)
}

/// Имя сайта из адреса.
pub fn site(url: &str) -> &str {
    let host = url.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or("");
    host.strip_prefix("www.").unwrap_or(host)
}

/// Настройки ответов хранит agos-agent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub short: bool,
    pub web: bool,
    pub voice: bool,
    /// Помнит ли ИИ разговоры и факты о человеке. `None`: служба этого ещё не умеет.
    pub memory: Option<bool>,
}

/// Без просьбы только читает, с просьбой вида `web=0` ещё и меняет.
pub fn settings(change: Option<&'static str>) -> Option<Settings> {
    let mut line = String::new();
    let request = change.map_or("settings\n".into(), |c| format!("set\n{c}"));
    wire::call(Path::new(SOCKET), &request, |t| {
        line += t;
        true
    })
    .ok()?;
    read(&line)
}

fn read(line: &str) -> Option<Settings> {
    let on = |name: &str| line.split_whitespace().find_map(|w| w.strip_prefix(name)?.strip_prefix('=')).map(|v| v == "1");
    Some(Settings { short: on("short")?, web: on("web")?, voice: on("voice")?, memory: on("memory") })
}

pub fn state() -> State {
    wire::call(Path::new(SOCKET), "status\n", |_| true).unwrap_or(State::Loading)
}

/// Загрузчик запустил безопасный режим: служб ИИ в нём нет (ADR 0023).
static SAFE: LazyLock<bool> =
    LazyLock::new(|| std::fs::read_to_string("/proc/cmdline").is_ok_and(|line| line.split_whitespace().any(|word| word == "agos.safe=1")));

pub fn safe() -> bool {
    *SAFE
}

pub fn explain(state: State) -> &'static str {
    match state {
        State::Loading if *SAFE => "Безопасный режим: ИИ и диктовка выключены",
        State::Ready => "ИИ готов",
        State::Loading => "ИИ загружается, это до минуты",
        State::NoModel => "Модели ИИ нет в этом образе",
        State::LowMemory => "Для ИИ не хватает памяти, нужно от 4 ГБ",
        State::Busy => "ИИ ещё занят прошлым вопросом. Попробуйте снова",
        State::TooLong => "Вопрос слишком длинный",
        State::Failed => "ИИ не запустился",
        State::Off => "Модель выключена. Включить: ИИ-агенты, «Локальная модель»",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_is_collected() {
        let (mut t, _task) = Talk::start("Привет".into(), false, "", |p| p);
        assert!(t.running());
        t.hear(Piece::Text("Доб".into()));
        t.hear(Piece::Text("рый день".into()));
        assert!(t.running());
        t.hear(Piece::End(Ok(())));
        assert_eq!((t.answer.as_str(), t.error, t.running()), ("Добрый день", None, false));
    }

    #[test]
    fn sources_become_links() {
        let answer = "Ищу в интернете: курс\n\n512,4 тенге\n\nИсточники:\nБанк\nhttps://www.bank.kz/usd?x=1\nОбман\njavascript:alert(1)";
        let (text, list) = sources(answer);
        assert_eq!((text, list), ("Ищу в интернете: курс\n\n512,4 тенге", vec![("Банк", "https://www.bank.kz/usd?x=1")]));
        assert_eq!(site("https://www.bank.kz/usd?x=1"), "bank.kz");
        assert_eq!(sources("Просто ответ"), ("Просто ответ", vec![]));
        assert_eq!(read("short=1 web=0 voice=1"), Some(Settings { short: true, web: false, voice: true, memory: None }));
        assert_eq!(read("short=1 web=0 voice=1 memory=0").unwrap().memory, Some(false));
        assert_eq!(read(""), None);
    }

    #[test]
    fn broken_answer_says_so() {
        let (mut t, _task) = Talk::start("Привет".into(), false, "", |p| p);
        t.hear(Piece::Text("Доб".into()));
        t.hear(Piece::End(Err("Ответ оборвался")));
        assert_eq!((t.answer.as_str(), t.error), ("Доб", Some("Ответ оборвался")));
    }
}
