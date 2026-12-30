//! Первый запуск (ADR 0056): один экран, который можно пройти одним нажатием. Какая модель отвечает на
//! компьютере, читать ли ответы вслух, ходить ли в интернет и нужен ли облачный ИИ. Рисует `shell/qml/First.qml`.

use crate::ai;
use crate::say;
use crate::task::{Part, Task, blocking};
use agos_shell::agents::{self, Show};
use agos_shell::local::{self, Ask, BUILT_IN, NONE, View, gb};
use agos_shell::tier::{Hw, Tier};
use serde_json::{Value, json};
use std::time::Duration;

const SAMPLE: &str = "Привет! Я искусственный интеллект этого компьютера.";

#[derive(Clone, Debug)]
pub enum Message {
    Tick,
    Models(Result<View, String>),
    Settings(Option<ai::Settings>),
    Set(&'static str),
    Listen,
    Pick(String),
    /// `true`: после выбора открыть подключение облачного ИИ.
    Done(bool),
    Applied(Result<View, String>, bool),
    Said,
}

pub struct First {
    open: bool,
    tier: Tier,
    models: Option<View>,
    settings: Option<ai::Settings>,
    /// `None`: человек не трогал, остаётся то, что есть.
    pick: Option<String>,
    busy: bool,
    speaking: bool,
    /// Выбор модели не применился. Второе «Готово» закрывает экран как есть.
    trouble: Option<String>,
}

fn load() -> Task<Message> {
    Task::batch([blocking(|| local::ask(&Ask::State), Message::Models), blocking(|| ai::settings(None), Message::Settings)])
}

impl First {
    pub fn new() -> (First, Task<Message>) {
        // В безопасном режиме ИИ выключен целиком: выбирать нечего, спросим в следующий раз.
        let open = !ai::safe() && !agents::first_run_done();
        let first = First { open, tier: Hw::read().tier, models: None, settings: None, pick: None, busy: false, speaking: false, trouble: None };
        (first, if open { load() } else { Task::none() })
    }

    /// Что стоит сейчас.
    fn now(&self) -> String {
        self.models.as_ref().map_or(String::new(), |v| v.choice.clone())
    }

    fn picked(&self) -> String {
        if self.tier == Tier::None { NONE.into() } else { self.pick.clone().unwrap_or_else(|| self.now()) }
    }

    /// Без модели, встроенная и, если компьютеру по силам, одна посильнее.
    fn choices(&self) -> Vec<Value> {
        let picked = self.picked();
        let one = |id: &str, name: &str, note: String| json!({ "id": id, "name": name, "note": note, "picked": picked == id });
        let none = one(NONE, "Без модели", "Свой ИИ не отвечает. Быстрые команды работают".into());
        if self.tier == Tier::None {
            return vec![none];
        }
        let mut all = vec![none, one("", BUILT_IN, "Уже на компьютере, отвечает без интернета".into())];
        if let Some(v) = self.models.as_ref().filter(|_| self.tier == Tier::Large) {
            // Уже выбранную сильную показываем, даже если лучшей считается другая.
            let id = if v.choice.is_empty() || v.choice == NONE { &v.best } else { &v.choice };
            if let Some(m) = v.models.iter().find(|m| m.id == *id) {
                let note = if v.ready.contains(&m.id) { "Умнее встроенной, уже скачана".into() } else { format!("Умнее встроенной. Скачается {}, нужен интернет", gb(m.size_bytes)) };
                all.push(one(&m.id, &m.name, note));
            }
        }
        all
    }

    /// Что попросить у службы моделей. `None`: выбор не менялся.
    fn wish(&self) -> Option<Ask> {
        let (id, now) = (self.picked(), self.now());
        // Слабой машине без модели просить нечего: модели в памяти и так нет.
        if id == now || self.tier == Tier::None {
            return None;
        }
        let have = id.is_empty() || id == NONE || self.models.as_ref().is_some_and(|v| v.ready.contains(&id));
        Some(if have { Ask::Use { id } } else { Ask::Get { id } })
    }

    fn finish(&mut self, connect: bool) {
        agents::set_first_run_done();
        self.open = false;
        if connect {
            Show::Connect.open();
        }
    }
}

impl Part for First {
    type Message = Message;
    const NAME: &'static str = "first";

    /// Сразу после включения службы могут ещё подниматься.
    fn every(&self) -> Option<Duration> {
        (self.open && (self.models.is_none() || self.settings.is_none())).then_some(Duration::from_secs(2))
    }

    fn tick() -> Message {
        Message::Tick
    }

    fn press(&self, what: &str, arg: &Value) -> Option<Message> {
        Some(match what {
            "pick" => Message::Pick(arg.as_str()?.into()),
            "voice" => Message::Set(if self.settings?.voice { "voice=0" } else { "voice=1" }),
            "web" => Message::Set(if self.settings?.web { "web=0" } else { "web=1" }),
            "listen" => Message::Listen,
            "done" => Message::Done(false),
            "connect" => Message::Done(true),
            _ => return None,
        })
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => return load(),
            Message::Models(Ok(v)) => self.models = Some(v),
            Message::Models(Err(_)) => {}
            Message::Settings(s) => self.settings = s,
            Message::Set(change) => return blocking(move || ai::settings(Some(change)), Message::Settings),
            Message::Listen if !self.speaking => {
                self.speaking = true;
                return blocking(|| say::aloud(SAMPLE), |_| Message::Said);
            }
            Message::Listen => {}
            Message::Said => self.speaking = false,
            Message::Pick(id) => (self.pick, self.trouble) = (Some(id), None),
            Message::Done(connect) if !self.busy => match self.wish().filter(|_| self.trouble.is_none()) {
                Some(ask) => {
                    self.busy = true;
                    return blocking(move || local::ask(&ask), move |r| Message::Applied(r, connect));
                }
                None => self.finish(connect),
            },
            Message::Done(_) => {}
            Message::Applied(reply, connect) => {
                self.busy = false;
                match reply {
                    Ok(v) if v.trouble.is_empty() => self.finish(connect),
                    Ok(v) => self.trouble = Some(v.trouble),
                    Err(why) => self.trouble = Some(why),
                }
            }
        }
        Task::none()
    }

    fn view(&self) -> Value {
        if !self.open {
            return json!({ "open": false });
        }
        json!({
            "open": true,
            "choices": self.choices(),
            "short": self.tier == Tier::None,
            "voice": self.settings.map(|s| s.voice),
            "web": self.settings.map(|s| s.web),
            "speaking": self.speaking,
            "busy": self.busy,
            "trouble": self.trouble,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use agos_shell::local::Model;

    fn first(tier: Tier, choice: &str, ready: &[&str]) -> First {
        let model = |id: &str| Model { id: id.into(), name: id.into(), about: String::new(), source: String::new(), file: String::new(), size_bytes: 6_000_000_000, sha256: String::new(), license: String::new(), min_ram_mb: 1, min_cores: 1 };
        let view = View { models: ["4b", "9b"].map(model).into(), best: "9b".into(), choice: choice.into(), ready: ready.iter().map(|s| s.to_string()).collect(), ..View::default() };
        First { open: true, tier, models: Some(view), settings: None, pick: None, busy: false, speaking: false, trouble: None }
    }

    fn ids(f: &First) -> Vec<(String, bool)> {
        f.choices().iter().map(|c| (c["id"].as_str().unwrap().into(), c["picked"] == true)).collect()
    }

    #[test]
    fn offers_what_the_computer_can_hold() {
        let is = |id: &str, on: bool| (id.to_string(), on);
        assert_eq!(ids(&first(Tier::Large, "", &[])), [is(NONE, false), is("", true), is("9b", false)]);
        assert_eq!(ids(&first(Tier::Small, "", &[])), [is(NONE, false), is("", true)]);
        assert_eq!(ids(&first(Tier::None, "", &[])), [is(NONE, true)]);
    }

    #[test]
    fn asks_only_for_a_change() {
        let wish = |mut f: First, pick: &str| {
            f.pick = Some(pick.into());
            f.wish()
        };
        assert_eq!(first(Tier::Large, "", &[]).wish(), None);
        assert_eq!(wish(first(Tier::Large, "", &[]), NONE), Some(Ask::Use { id: NONE.into() }));
        assert_eq!(wish(first(Tier::Large, "", &[]), "9b"), Some(Ask::Get { id: "9b".into() }));
        assert_eq!(wish(first(Tier::Large, "", &["9b"]), "9b"), Some(Ask::Use { id: "9b".into() }));
        assert_eq!(wish(first(Tier::None, "", &[]), NONE), None);
    }
}
