//! Разговоры с агентами: через `agos-agent`, а подключения через `agos-cloud`.

#[path = "../../../../cloud/src/wire.rs"]
#[allow(dead_code)]
pub mod cloud;
#[path = "../../../../cloud/src/vendors.rs"]
#[allow(dead_code)]
pub mod vendors;
#[path = "../../../../agent/src/wire.rs"]
#[allow(dead_code)]
mod wire;

use cloud::{Agent, Ask, Reply};
use iced::Task;
use iced::futures::channel::mpsc;
use iced::task::Handle;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;
pub use wire::MAX_QUESTION;
use wire::State;

const LOCAL_AI: &str = "/run/agos/agent.sock";
const OUTSIDE: &str = "/run/agos/outside.sock";
const MANAGE: &str = "/run/agos/cloud.sock";

/// Свой ИИ этого компьютера среди собеседников.
pub const OWN: &str = "own";

#[derive(Clone, Debug, PartialEq)]
pub struct Bot {
    pub id: String,
    pub name: String,
    pub note: String,
}

impl Bot {
    pub fn own() -> Bot {
        Bot { id: OWN.into(), name: "ИИ компьютера".into(), note: "работает без интернета".into() }
    }

    pub fn is_own(&self) -> bool {
        self.id == OWN
    }
}

impl From<&Agent> for Bot {
    fn from(a: &Agent) -> Bot {
        Bot { id: a.id.clone(), name: a.name.clone(), note: a.model_name().into() }
    }
}

/// Просьба к службе подключений. Проверка ключа идёт через интернет, поэтому ждём долго.
pub fn manage(ask: &Ask) -> Result<Reply, String> {
    let talk = || -> std::io::Result<Reply> {
        let mut s = UnixStream::connect(MANAGE)?;
        s.set_read_timeout(Some(Duration::from_secs(90)))?;
        writeln!(s, "{}", serde_json::to_string(ask)?)?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    match talk() {
        Ok(Reply::Error(why)) => Err(why),
        Ok(reply) => Ok(reply),
        Err(_) => Err("Служба внешних ИИ не отвечает".into()),
    }
}

/// Ответ состоит из слов агента и слов самой AgOS: например, что заметка создана.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub parts: Vec<(bool, String)>,
    pub error: Option<String>,
    ours: bool,
}

impl Said {
    pub fn hear(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\u{1}' => self.error = Some(String::new()),
                '\u{2}' => self.ours = true,
                '\u{3}' => self.ours = false,
                c => {
                    if let Some(why) = &mut self.error {
                        why.push(c);
                    } else if let Some((_, last)) = self.parts.last_mut().filter(|(ours, _)| *ours == self.ours) {
                        last.push(c);
                    } else {
                        self.parts.push((self.ours, c.into()));
                    }
                }
            }
        }
    }

    /// Только слова агента: они уходят ему же в следующем вопросе.
    pub fn agent(&self) -> String {
        self.parts.iter().filter(|(ours, _)| !ours).map(|(_, t)| t.as_str()).collect::<String>().trim().into()
    }

    pub fn all(&self) -> String {
        self.parts.iter().map(|(_, t)| t.as_str()).collect::<String>().trim().into()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    End(Option<String>),
}

/// Ответ одного собеседника.
pub struct Answer {
    pub bot: Bot,
    pub said: Said,
    pub best: bool,
    pub hidden: bool,
    running: Option<Handle>,
}

impl Answer {
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn stop(&mut self) {
        if self.running.take().is_some() && self.said.parts.is_empty() {
            self.said.error = Some("Остановлено".into());
        }
    }

    pub fn hear(&mut self, piece: Piece) {
        match piece {
            Piece::Text(t) => self.said.hear(&t),
            Piece::End(why) => {
                self.running = None;
                if self.said.error.is_none() {
                    self.said.error = why;
                }
            }
        }
    }
}

pub struct Round {
    pub question: String,
    pub answers: Vec<Answer>,
}

#[derive(serde::Serialize)]
struct Outside<'a> {
    agent: &'a str,
    question: &'a str,
    turns: Vec<(&'a str, String)>,
    act: bool,
}

/// Прошлый разговор именно этого агента. Чужих ответов он не видит.
fn turns<'a>(rounds: &'a [Round], id: &str) -> Vec<(&'a str, String)> {
    rounds
        .iter()
        .filter_map(|r| {
            let said = r.answers.iter().find(|a| a.bot.id == id)?.said.agent();
            (!said.is_empty()).then_some((r.question.as_str(), said))
        })
        .collect()
}

fn explain(state: State) -> &'static str {
    match state {
        State::Loading | State::Ready => "ИИ компьютера ещё загружается, это до минуты",
        State::NoModel => "Модели ИИ нет в этом образе",
        State::LowMemory => "Для ИИ компьютера не хватает памяти, нужно от 4 ГБ",
        State::Busy => "ИИ компьютера занят прошлым вопросом",
        State::TooLong => "Вопрос слишком длинный",
        State::Failed => "ИИ компьютера не запустился",
    }
}

/// Один вопрос всем сразу. Действия разрешены, только если спрашивают одного.
pub fn ask(rounds: &[Round], question: &str, bots: Vec<Bot>) -> (Round, Vec<Task<(usize, Piece)>>) {
    let act = bots.len() == 1;
    let mut tasks = vec![];
    let answers = bots.into_iter().enumerate().map(|(i, bot)| {
        let (socket, request) = if bot.is_own() {
            (LOCAL_AI, format!("ask\n{question}"))
        } else {
            let ask = Outside { agent: &bot.id, question, turns: turns(rounds, &bot.id), act };
            (OUTSIDE, format!("ask\n{}", serde_json::to_string(&ask).expect("строки всегда JSON")))
        };
        let (tx, rx) = mpsc::unbounded();
        std::thread::spawn(move || {
            // Окно перестало слушать: сокет закрывается, и агент замолкает.
            let end = wire::call(Path::new(socket), &request, |t| tx.unbounded_send(Piece::Text(t.into())).is_ok());
            let _ = tx.unbounded_send(Piece::End(match end {
                Ok(State::Ready) => None,
                Ok(state) => Some(explain(state).into()),
                Err(_) => Some("Ответ оборвался. Попробуйте ещё раз".into()),
            }));
        });
        let (task, handle) = Task::stream(rx).abortable();
        tasks.push(task.map(move |p| (i, p)));
        Answer { bot, said: Said::default(), best: false, hidden: false, running: Some(handle.abort_on_drop()) }
    });
    (Round { question: question.into(), answers: answers.collect() }, tasks)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(pieces: &[&str]) -> Said {
        let mut s = Said::default();
        pieces.iter().for_each(|p| s.hear(p));
        s
    }

    #[test]
    fn own_words_of_the_system_are_not_sent_back() {
        let s = said(&["Сейчас ", "сделаю.\u{2}\nГотово.", " Заметка\u{3}"]);
        assert_eq!((s.agent().as_str(), s.all().as_str(), &s.error), ("Сейчас сделаю.", "Сейчас сделаю.\nГотово. Заметка", &None));
    }

    #[test]
    fn reason_of_failure_is_separate() {
        let s = said(&["Нача", "ло\u{1}Нет ", "связи"]);
        assert_eq!((s.agent().as_str(), s.error.as_deref()), ("Начало", Some("Нет связи")));
    }

    #[test]
    fn each_agent_remembers_only_its_own_talk() {
        let answer = |id: &str, text: &str| Answer { bot: Bot { id: id.into(), ..Bot::own() }, said: said(&[text]), best: false, hidden: false, running: None };
        let rounds = [
            Round { question: "а".into(), answers: vec![answer("1", "раз"), answer("2", "два")] },
            Round { question: "б".into(), answers: vec![answer("2", "\u{1}сбой")] },
            Round { question: "в".into(), answers: vec![answer("1", "три")] },
        ];
        assert_eq!(turns(&rounds, "1"), [("а", "раз".to_string()), ("в", "три".into())]);
        assert_eq!(turns(&rounds, "2"), [("а", "два".to_string())]);
    }
}
