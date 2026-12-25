//! Вопрос к локальной модели. Протокол общий со службой: `agent/src/wire.rs`.

#[path = "../../agent/src/wire.rs"]
#[allow(dead_code)]
mod wire;

use iced::Task;
use iced::futures::channel::mpsc;
use iced::task::Handle;
use std::path::Path;
use std::sync::LazyLock;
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
    running: Option<Handle>,
}

impl Talk {
    pub fn start(question: String) -> (Talk, Task<Piece>) {
        let (tx, rx) = mpsc::unbounded();
        let request = format!("ask\n{question}");
        std::thread::spawn(move || {
            // Экран перестал слушать: выходим, сокет закрывается, модель замолкает.
            let end = wire::call(Path::new(SOCKET), &request, |t| tx.unbounded_send(Piece::Text(t.into())).is_ok());
            let _ = tx.unbounded_send(Piece::End(match end {
                Ok(State::Ready) => Ok(()),
                Ok(state) => Err(explain(state)),
                Err(_) => Err("Ответ оборвался. Попробуйте ещё раз"),
            }));
        });
        let (task, handle) = Task::stream(rx).abortable();
        (Talk { question, answer: String::new(), error: None, running: Some(handle.abort_on_drop()) }, task)
    }

    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn stop(&mut self) {
        self.running = None;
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

pub fn state() -> State {
    wire::call(Path::new(SOCKET), "status\n", |_| true).unwrap_or(State::Loading)
}

/// Загрузчик запустил безопасный режим: служб ИИ в нём нет (ADR 0023).
static SAFE: LazyLock<bool> =
    LazyLock::new(|| std::fs::read_to_string("/proc/cmdline").is_ok_and(|line| line.split_whitespace().any(|word| word == "agos.safe=1")));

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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answer_is_collected() {
        let (mut t, _task) = Talk::start("Привет".into());
        assert!(t.running());
        t.hear(Piece::Text("Доб".into()));
        t.hear(Piece::Text("рый день".into()));
        assert!(t.running());
        t.hear(Piece::End(Ok(())));
        assert_eq!((t.answer.as_str(), t.error, t.running()), ("Добрый день", None, false));
    }

    #[test]
    fn broken_answer_says_so() {
        let (mut t, _task) = Talk::start("Привет".into());
        t.hear(Piece::Text("Доб".into()));
        t.hear(Piece::End(Err("Ответ оборвался")));
        assert_eq!((t.answer.as_str(), t.error), ("Доб", Some("Ответ оборвался")));
    }
}
