//! Разговор экрана с `agos-agent`. Одно соединение, один запрос.
//!
//! Запрос: первая строка `status`, `group` (реплика в общем разговоре, дальше его текст), `ask`, `find`, `settings` или `set`, дальше текст, затем конец записи.
//! `ask` несёт вопрос, после него через пробел может стоять `app_id` окна, которое видит человек:
//! «найди» в открытом браузере и на домашнем экране значит разное. `find` вопрос, ответ на который надо искать в интернете,
//! `set` одну настройку вида `short=0` или `web=1`.
//! Ответ: строка состояния. На всё, кроме `status`, после `ready` идёт текст по мере готовности
//! и нулевой байт. Нет нулевого байта, значит ответ оборвался. На `settings` и `set` это текст
//! вида `short=1 web=1 voice=1 memory=1`, и отвечают они, даже когда модели нет.

use std::io::{self, BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;

/// Длиннее вопрос не влезает в окно модели вместе с ответом.
pub const MAX_QUESTION: usize = 4000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Ready,
    Loading,
    NoModel,
    LowMemory,
    /// Модель уже отвечает на другой вопрос.
    Busy,
    TooLong,
    Failed,
    /// Человек выбрал «без модели». Быстрые команды работают.
    Off,
}

const STATES: [(State, &str); 8] = [
    (State::Ready, "ready"),
    (State::Loading, "loading"),
    (State::NoModel, "no-model"),
    (State::LowMemory, "low-memory"),
    (State::Busy, "busy"),
    (State::TooLong, "too-long"),
    (State::Failed, "failed"),
    (State::Off, "off"),
];

impl State {
    pub fn word(self) -> &'static str {
        STATES.iter().find(|(s, _)| *s == self).map_or("failed", |(_, w)| w)
    }

    fn parse(word: &str) -> Option<State> {
        STATES.iter().find(|(_, w)| *w == word).map(|(s, _)| *s)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Request {
    Status,
    /// Вопрос и окно перед человеком, если оно известно.
    Ask(String, String),
    Find(String),
    /// Очередь своей модели в общем разговоре: на входе весь разговор.
    Group(String),
    Settings,
    Set(String),
    TooLong,
}

fn bad(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_string())
}

pub fn read_request(r: &mut impl Read) -> io::Result<Request> {
    // Символ UTF-8 не длиннее 4 байт.
    let limit = MAX_QUESTION * 4 + 16;
    let mut raw = Vec::new();
    r.take(limit as u64 + 1).read_to_end(&mut raw)?;
    if raw.len() > limit {
        return Ok(Request::TooLong);
    }
    let text = String::from_utf8(raw).map_err(|_| bad("не UTF-8"))?;
    let (verb, rest) = text.split_once('\n').unwrap_or((&text, ""));
    let (verb, front) = verb.split_once(' ').unwrap_or((verb, ""));
    if front.len() > 64 || !front.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) {
        return Err(bad("неизвестный запрос"));
    }
    match verb {
        "status" => Ok(Request::Status),
        "settings" => Ok(Request::Settings),
        "set" => Ok(Request::Set(rest.trim().to_string())),
        "ask" | "find" | "group" if rest.trim().is_empty() => Err(bad("пустой вопрос")),
        "ask" | "find" | "group" if rest.chars().count() > MAX_QUESTION => Ok(Request::TooLong),
        "ask" => Ok(Request::Ask(rest.trim().to_string(), front.to_string())),
        "find" => Ok(Request::Find(rest.trim().to_string())),
        "group" => Ok(Request::Group(rest.trim().to_string())),
        _ => Err(bad("неизвестный запрос")),
    }
}

/// Сторона экрана. `on_text` получает ответ кусками, границы символов соблюдены,
/// и возвращает `false`, когда дальше слушать не нужно.
pub fn call(socket: &Path, request: &str, mut on_text: impl FnMut(&str) -> bool) -> io::Result<State> {
    let mut stream = UnixStream::connect(socket)?;
    stream.write_all(request.as_bytes())?;
    stream.shutdown(Shutdown::Write)?;
    let mut r = BufReader::new(stream);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let state = State::parse(line.trim_end()).ok_or_else(|| bad("непонятный ответ"))?;
    if state != State::Ready || request.starts_with("status") {
        return Ok(state);
    }
    let mut kept: Vec<u8> = Vec::new();
    loop {
        let got = r.fill_buf()?;
        if got.is_empty() {
            return Err(Error::new(ErrorKind::UnexpectedEof, "ответ оборвался"));
        }
        let n = got.len();
        kept.extend_from_slice(got);
        r.consume(n);
        let done = kept.last() == Some(&0);
        if done {
            kept.pop();
        }
        let whole = match std::str::from_utf8(&kept) {
            Ok(_) => kept.len(),
            Err(e) if e.error_len().is_none() && !done => e.valid_up_to(),
            Err(_) => return Err(bad("не UTF-8")),
        };
        let rest = kept.split_off(whole);
        if let Ok(text) = std::str::from_utf8(&kept)
            && !text.is_empty()
            && !on_text(text)
        {
            return Ok(State::Ready);
        }
        kept = rest;
        if done {
            return Ok(State::Ready);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Option<Request> {
        read_request(&mut text.as_bytes()).ok()
    }

    #[test]
    fn requests() {
        assert_eq!(read("status"), Some(Request::Status));
        assert_eq!(read("status\n"), Some(Request::Status));
        assert_eq!(read("ask\nПривет,\nкто ты?\n"), Some(Request::Ask("Привет,\nкто ты?".into(), String::new())));
        assert_eq!(read("ask agos-browser\nНайди плов"), Some(Request::Ask("Найди плов".into(), "agos-browser".into())));
        assert_eq!(read("ask a/b\nНайди плов"), None);
        assert_eq!(read("find\nКурс"), Some(Request::Find("Курс".into())));
        assert_eq!(read("group\nЧеловек: привет"), Some(Request::Group("Человек: привет".into())));
        assert_eq!(read("group\n"), None);
        assert_eq!(read("settings\n"), Some(Request::Settings));
        assert_eq!(read("set\nweb=0\n"), Some(Request::Set("web=0".into())));
        assert_eq!(read("ask\n  \n"), None);
        assert_eq!(read("find\n"), None);
        assert_eq!(read("rm\n/"), None);
        assert!(matches!(read(&format!("ask\n{}", "я".repeat(MAX_QUESTION))), Some(Request::Ask(..))));
        assert_eq!(read(&format!("ask\n{}", "я".repeat(MAX_QUESTION + 1))), Some(Request::TooLong));
        assert_eq!(read(&format!("ask\n{}", "я".repeat(MAX_QUESTION * 9))), Some(Request::TooLong));
    }

    #[test]
    fn state_words_round_trip() {
        for (s, w) in STATES {
            assert_eq!(State::parse(s.word()), Some(s));
            assert_eq!(s.word(), w);
        }
    }
}
