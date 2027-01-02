//! Полоса сверху: домой, открытые приложения, сеть, батарея, часы. Рисует её `shell/qml/Bar.qml`.

use crate::assist;
use crate::net;
use crate::panel;
use crate::pilot;
use crate::system::{self, Battery, Clock};
use crate::task::{Part, Task, blocking};
use agos_shell::agents::{self, Show};
use agos_shell::apps::{self, App};
use agos_shell::windows::{self, Window};
use serde_json::{Value, json};
use std::sync::mpsc::Sender;
use std::time::Duration;
use wayland_client::backend::ObjectId;

#[derive(Clone, Debug)]
pub enum Message {
    Tick,
    Now((Option<Clock>, Option<Battery>)),
    Link(Option<&'static str>),
    Windows(Vec<Window>),
    Home,
    Talk,
    Agents,
    AskMain,
    /// Упавшая программа и надо ли ещё звать в панель агентов.
    Trouble(Option<String>, bool),
    Show(ObjectId),
    Close(ObjectId),
    /// Открыть или убрать окно со снимком стола агента.
    Look,
    Shot(Option<String>),
    StopPilot,
    /// Открыть меню окна: того, что названо, или того, что перед человеком.
    Menu(Option<ObjectId>),
    CloseMenu,
    Manage(windows::Act),
}

pub struct Bar {
    strip: Sender<assist::Message>,
    panel: Sender<panel::Message>,
    ticks: u32,
    apps: Vec<App>,
    listed: Option<std::time::SystemTime>,
    windows: Vec<Window>,
    now: (Option<Clock>, Option<Battery>),
    link: Option<&'static str>,
    /// Программа, о сбое которой человек ещё не знает.
    crashed: Option<String>,
    /// Панель агентов ещё ни разу не открывали.
    invite: bool,
    /// Стол агента: что на нём открыто.
    pilot: Option<String>,
    looking: bool,
    /// Окно, меню которого открыто.
    menu: Option<ObjectId>,
    /// Подключено ли больше одного монитора.
    screens: bool,
    /// Снимок стола и его номер: файл один и тот же, а рисованию нужен новый адрес.
    shot: Option<(String, u64)>,
}

fn now() -> Task<Message> {
    blocking(system::clock_and_battery, Message::Now)
}

/// Имя окна для QML: сам `ObjectId` дальше процесса не уходит.
fn key(w: &Window) -> String {
    w.id.to_string()
}

impl Bar {
    pub fn new(strip: Sender<assist::Message>, panel: Sender<panel::Message>) -> (Bar, Task<Message>) {
        let bar = Bar { strip, panel, ticks: 0, listed: apps::changed(), apps: apps::load(), windows: vec![], now: (None, None), link: None, crashed: None, invite: false, pilot: None, looking: false, menu: None, screens: false, shot: None };
        (bar, Task::batch([now(), blocking(net::link, Message::Link)]))
    }

    fn tab(&self, w: &Window) -> Value {
        let app = self.apps.iter().find(|a| a.owns(&w.app));
        // Два окна одной программы различаются только заголовком.
        let alone = self.windows.iter().filter(|o| o.app == w.app).count() == 1;
        let name = match app {
            Some(a) if alone => a.name.as_str(),
            _ if w.title.is_empty() => w.app.as_str(),
            _ => w.title.as_str(),
        };
        json!({ "id": key(w), "name": shorten(name), "icon": app.map_or("grid", |a| a.icon.as_str()), "picture": app.and_then(|a| a.picture.as_ref()), "active": w.active })
    }
}

impl Part for Bar {
    type Message = Message;
    const NAME: &'static str = "bar";

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(2))
    }

    fn tick() -> Message {
        Message::Tick
    }

    fn press(&self, what: &str, arg: &Value) -> Option<Message> {
        let window = || self.windows.iter().find(|w| arg == key(w).as_str()).map(|w| w.id.clone());
        Some(match what {
            "home" => Message::Home,
            "talk" => Message::Talk,
            "agents" => Message::Agents,
            "main" => Message::AskMain,
            "look" => Message::Look,
            "stop" => Message::StopPilot,
            "show" => Message::Show(window()?),
            "close" => Message::Close(window()?),
            "menu" => Message::Menu(Some(window()?)),
            "dismiss" => Message::CloseMenu,
            "manage" => Message::Manage(windows::Act::parse(arg.as_str()?)?),
            _ => return None,
        })
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                // Поставили или удалили программу.
                let changed = apps::changed();
                if changed != self.listed {
                    (self.listed, self.apps) = (changed, apps::load());
                }
                self.ticks += 1;
                let link = if self.ticks.is_multiple_of(3) { blocking(net::link, Message::Link) } else { Task::none() };
                self.pilot = pilot::open();
                if self.pilot.is_none() {
                    (self.looking, self.shot) = (false, None);
                }
                let shot = if self.looking { blocking(pilot::shot, Message::Shot) } else { Task::none() };
                return Task::batch([shot, now(), link, blocking(|| (agents::crashes().into_iter().next().map(|c| c.program), !agents::invited()), |(c, i)| Message::Trouble(c, i))]);
            }
            Message::Now(n) => self.now = n,
            Message::Link(l) => self.link = l,
            Message::Windows(w) => {
                self.windows = w;
                if !self.windows.iter().any(|w| Some(&w.id) == self.menu.as_ref()) {
                    self.menu = None;
                }
            }
            Message::Menu(id) => {
                let id = id.or_else(|| windows::front().map(|w| w.id));
                // Второй раз по тому же окну меню закрывает.
                self.menu = id.filter(|id| self.menu.as_ref() != Some(id));
                self.screens = windows::ask("j/monitors").and_then(|a| serde_json::from_str::<Vec<Value>>(&a).ok()).is_some_and(|m| m.len() > 1);
            }
            Message::CloseMenu => self.menu = None,
            Message::Manage(what) => {
                if let Some(id) = self.menu.take() {
                    windows::manage(Some(id), what);
                }
            }
            Message::Home => return Task::new(|_| _ = windows::home()),
            Message::Talk => drop(self.strip.send(assist::Message::Call)),
            Message::Agents => drop(self.panel.send(panel::Message::Toggle)),
            Message::AskMain => Show::Ask("main".into()).open(),
            Message::Look => {
                self.looking = !self.looking;
                if self.looking {
                    return blocking(pilot::shot, Message::Shot);
                }
                self.shot = None;
            }
            Message::Shot(at) => self.shot = at.filter(|_| self.looking).map(|at| (at, self.shot.as_ref().map_or(1, |s| s.1 + 1))),
            Message::StopPilot => return Task::new(|_| pilot::stop()),
            Message::Trouble(crashed, invite) => (self.crashed, self.invite) = (crashed, invite),
            Message::Show(id) => _ = windows::show(|w| w.id == id),
            Message::Close(id) => _ = windows::close(|w| w.id == id),
        }
        Task::none()
    }

    fn view(&self) -> Value {
        json!({
            "home": !self.windows.iter().any(|w| w.active),
            "tabs": self.windows.iter().map(|w| self.tab(w)).collect::<Vec<_>>(),
            "link": self.link,
            "battery": self.now.1.map(|b| json!({ "text": format!("{}%{}", b.percent, if b.charging { " от сети" } else { "" }), "low": b.percent <= 15 && !b.charging })),
            "time": self.now.0.map_or("--:--".into(), Clock::time),
            "crashed": self.crashed.as_deref().map(shorten),
            "invite": self.invite,
            "pilot": self.pilot,
            "looking": self.looking,
            "menu": self.windows.iter().find(|w| Some(&w.id) == self.menu.as_ref()).map(|w| json!({
                "id": key(w),
                "name": shorten(if w.title.is_empty() { &w.app } else { &w.title }),
                // В запасном labwc рабочий стол один и плитки нет.
                "desktops": windows::hyprland_runs(),
                "screens": self.screens,
            })),
            "shot": self.shot.as_ref().map(|(at, n)| format!("file://{at}?{n}")),
        })
    }
}

fn shorten(name: &str) -> String {
    if name.chars().count() <= 24 { name.into() } else { name.chars().take(23).chain(['…']).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_titles_are_cut_by_letters() {
        assert_eq!(shorten("Файлы"), "Файлы");
        assert_eq!(shorten("Очень длинное название страницы").chars().count(), 24);
    }
}
