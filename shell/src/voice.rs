//! Клавиша диктовки. Протокол описан в `voice/src/session.rs`.

use iced::{Event, keyboard, mouse, touch};
use std::env;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Короче этого клавишу задели случайно.
pub const TAP: Duration = Duration::from_millis(350);
/// Столько ждём запоздавшую просьбу от labwc.
const LATE: Duration = Duration::from_secs(1);

/// Чем держат запись. Отпустить её может только то же самое.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    Key,
    Button,
}

/// Что говорит служба.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    Listening,
    /// Фраза кончилась, микрофон закрыт, речь разбирается.
    Heard,
    Text(String),
    /// Объяснение для человека.
    Nothing(&'static str),
    Cancelled,
}

type Lines = Arc<Mutex<BufReader<UnixStream>>>;

pub struct Talk {
    out: UnixStream,
    lines: Lines,
    hold: Hold,
    since: Instant,
    pub released: bool,
}

impl Talk {
    pub fn start(hold: Hold, english: bool) -> Result<Talk, &'static str> {
        Talk::open(hold, if english { "en" } else { "ru" })
    }

    /// Конец фразы служба заметит сама, второго нажатия не нужно.
    pub fn free() -> Result<Talk, &'static str> {
        Talk::open(Hold::Button, "ru free")
    }

    fn open(hold: Hold, how: &str) -> Result<Talk, &'static str> {
        let open = || {
            let path = env::var("XDG_RUNTIME_DIR").ok()? + "/agos-voice.sock";
            let mut out = UnixStream::connect(path).ok()?;
            writeln!(out, "start {how}").ok()?;
            let lines = Arc::new(Mutex::new(BufReader::new(out.try_clone().ok()?)));
            Some(Talk { out, lines, hold, since: Instant::now(), released: false })
        };
        open().ok_or("Диктовка ещё не запустилась. Попробуйте через минуту")
    }

    pub fn release(&mut self, hold: Hold) {
        if hold != self.hold || self.released {
            return;
        }
        self.released = true;
        let word = if self.since.elapsed() < TAP { "cancel" } else { "stop" };
        // Если службы уже нет, об этом скажет чтение ответа.
        let _ = writeln!(self.out, "{word}");
    }

    pub fn cancel(&mut self) {
        self.released = true;
        let _ = writeln!(self.out, "cancel");
    }

    pub fn lines(&self) -> Lines {
        self.lines.clone()
    }
}

/// Ждёт следующую строку. Работает в отдельном потоке.
pub fn next(lines: Lines) -> Answer {
    let mut line = String::new();
    let read = lines.lock().map(|mut l| l.read_line(&mut line));
    if !matches!(read, Ok(Ok(n)) if n > 0) {
        return Answer::Nothing("Диктовка прервалась. Попробуйте ещё раз");
    }
    parse(line.trim_end())
}

fn parse(line: &str) -> Answer {
    match line.split_once(' ').unwrap_or((line, "")) {
        ("listening", _) => Answer::Listening,
        ("heard", _) => Answer::Heard,
        ("text", t) => Answer::Text(t.into()),
        ("cancelled", _) => Answer::Cancelled,
        ("empty", _) => Answer::Nothing("Ничего не расслышал. Говорите ближе к микрофону"),
        (_, "busy") => Answer::Nothing("Микрофон уже занят"),
        (_, "no-mic") => Answer::Nothing("Микрофон не найден или не отвечает"),
        (_, "no-model") => Answer::Nothing("Нет модели распознавания речи"),
        (_, "no-service") => Answer::Nothing("Распознавание ещё не запустилось. Попробуйте через минуту"),
        _ => Answer::Nothing("Не получилось разобрать речь. Попробуйте ещё раз"),
    }
}

/// Что сделала рука.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hand {
    Down(Hold),
    Up(Hold),
    /// Правый Ctrl оказался частью сочетания вроде Ctrl+C: это не просьба говорить.
    Combo,
}

/// Саму клавишу правого Ctrl забирает labwc (`rc.xml`), чтобы она работала поверх приложений.
/// Окну остаётся только «Ctrl зажат». Если левый Ctrl при этом не нажимали, значит, это правый.
#[derive(Default)]
struct Keys {
    /// Окно только что вышло вперёд: зажатый Ctrl нажали ещё в другом приложении.
    fresh: bool,
    other: bool,
    right: bool,
}

impl Keys {
    fn see(&mut self, event: &Event) -> Option<Hand> {
        use keyboard::{Event::*, Key, Location, key::Named};
        match event {
            Event::Window(iced::window::Event::Focused) => *self = Keys { fresh: true, ..Keys::default() },
            Event::Keyboard(ModifiersChanged(m)) => {
                let fresh = std::mem::take(&mut self.fresh);
                if !m.control() {
                    self.other = false;
                    return std::mem::take(&mut self.right).then_some(Hand::Up(Hold::Key));
                }
                self.other |= fresh;
                if !self.other && !self.right {
                    self.right = true;
                    return Some(Hand::Down(Hold::Key));
                }
            }
            Event::Keyboard(KeyPressed { key: Key::Named(Named::Control), location: Location::Right, .. }) => {}
            Event::Keyboard(KeyPressed { key, .. }) => {
                self.other |= *key == Key::Named(Named::Control);
                if std::mem::take(&mut self.right) {
                    self.other = true;
                    return Some(Hand::Combo);
                }
            }
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) | Event::Touch(touch::Event::FingerLifted { .. } | touch::Event::FingerLost { .. }) => return Some(Hand::Up(Hold::Button)),
            _ => {}
        }
        None
    }
}

pub fn hand(event: &Event) -> Option<Hand> {
    static KEYS: Mutex<Keys> = Mutex::new(Keys { fresh: false, other: false, right: false });
    KEYS.lock().unwrap_or_else(|e| e.into_inner()).see(event)
}

/// labwc запускает `agos-shell talk key`, когда правый Ctrl отпустили, и не знает, долго ли его держали.
/// На домашнем экране это решает сам экран, а метка говорит, что клавиша его.
fn mark() -> Option<PathBuf> {
    Some(PathBuf::from(env::var_os("XDG_RUNTIME_DIR")?).join("agos-ctrl"))
}

pub fn ours() -> bool {
    mark().is_some_and(|p| p.exists())
}

pub fn take(held: bool) {
    let Some(path) = mark() else { return };
    let _ = std::fs::write(&path, "");
    if !held {
        std::thread::spawn(move || {
            std::thread::sleep(LATE);
            // За это время клавишу могли нажать снова.
            if std::fs::metadata(&path).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e >= LATE)) {
                let _ = std::fs::remove_file(path);
            }
        });
    }
}

/// После падения экрана метка осталась бы навсегда.
pub fn forget() {
    let _ = mark().map(std::fs::remove_file);
}

/// Новая фраза встаёт после уже набранного.
pub fn append(line: &mut String, said: &str) {
    if !line.is_empty() && !line.ends_with(' ') {
        line.push(' ');
    }
    line.push_str(said);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn answers() {
        assert_eq!(parse("listening"), Answer::Listening);
        assert_eq!(parse("text Сделай звук тише."), Answer::Text("Сделай звук тише.".into()));
        assert_eq!(parse("cancelled"), Answer::Cancelled);
        for code in ["empty", "error busy", "error no-mic", "error no-model", "error no-service", "error failed", "???"] {
            assert!(matches!(parse(code), Answer::Nothing(_)), "{code}");
        }
        assert_ne!(parse("error no-mic"), parse("error failed"));
    }

    #[test]
    fn phrases_are_joined() {
        let mut line = String::new();
        append(&mut line, "Сделай звук");
        append(&mut line, "тише");
        assert_eq!(line, "Сделай звук тише");
    }

    #[test]
    fn right_ctrl_is_told_from_the_left_one() {
        use keyboard::{Event::*, Key, Location, Modifiers, key::Named};
        let press = |key: Key, location| {
            Event::Keyboard(KeyPressed { modified_key: key.clone(), physical_key: keyboard::key::Physical::Unidentified(keyboard::key::NativeCode::Unidentified), key, location, modifiers: Modifiers::empty(), text: None, repeat: false })
        };
        let ctrl = || Event::Keyboard(ModifiersChanged(Modifiers::CTRL));
        let none = || Event::Keyboard(ModifiersChanged(Modifiers::empty()));
        let left = || press(Key::Named(Named::Control), Location::Left);
        let c = || press(Key::Character("c".into()), Location::Standard);
        let front = || Event::Window(iced::window::Event::Focused);
        let (down, up) = (Some(Hand::Down(Hold::Key)), Some(Hand::Up(Hold::Key)));
        for (events, want) in [
            (vec![ctrl(), none(), ctrl(), none()], vec![down, up, down, up]),
            (vec![left(), ctrl(), c(), none()], vec![None; 4]),
            (vec![ctrl(), c(), c(), none(), ctrl()], vec![down, Some(Hand::Combo), None, None, down]),
            // Ctrl+W закрыл последнее приложение, и домашний экран вышел вперёд с зажатым Ctrl.
            (vec![front(), ctrl(), none(), ctrl()], vec![None, None, None, down]),
            (vec![front(), none(), ctrl(), none()], vec![None, None, down, up]),
            // Если labwc клавишу не забрал, она приходит и сама.
            (vec![press(Key::Named(Named::Control), Location::Right), ctrl(), none()], vec![None, down, up]),
        ] {
            let mut keys = Keys::default();
            assert_eq!(events.iter().map(|e| keys.see(e)).collect::<Vec<_>>(), want);
        }
    }

    #[test]
    fn only_the_same_hand_releases() {
        let dir = env::temp_dir().join(format!("agos-talk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("agos-voice.sock");
        let _ = std::fs::remove_file(&path);
        let server = UnixListener::bind(&path).unwrap();
        // SAFETY: другие тесты переменные окружения не читают.
        unsafe { env::set_var("XDG_RUNTIME_DIR", &dir) };
        let mut talk = Talk::start(Hold::Key, false).unwrap();
        let mut heard = BufReader::new(server.accept().unwrap().0);
        talk.release(Hold::Button);
        assert!(!talk.released);
        talk.release(Hold::Key);
        talk.release(Hold::Key);
        drop(talk);
        let mut all = String::new();
        std::io::Read::read_to_string(&mut heard, &mut all).unwrap();
        // Мгновенное нажатие — случайность, речь не разбирается.
        assert_eq!(all, "start ru\ncancel\n");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
