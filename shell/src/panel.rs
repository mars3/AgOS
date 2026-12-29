//! Панель агентов под полосой: `agos-shell agents`. Кто подключён, кто главный, сколько потрачено,
//! что упало. Второй запуск закрывает открытую панель.

use crate::blocking;
use agos_shell::agents::cloud::{Agent, Ask, Reply, Spent};
use agos_shell::agents::{self, OWN, Show, crash::Crash, rules};
use agos_shell::code::{self, Account, Limits};
use agos_shell::local;
use agos_shell::ui::{self, ACCENT, BODY, Look, MUTED, RED, SMALL, TEXT, divider, icon, label, press, small, title};
use iced::keyboard::{Key, key::Named};
use iced::widget::{column, container, progress_bar, row, scrollable, text};
use iced::{Alignment, Color, Element, Event, Length, Padding, Subscription, Task, border, event, keyboard, time};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer};
use iced_layershell::settings::LayerShellSettings;
use iced_layershell::to_layer_message;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

const SIZE: (u32, u32) = (440, 680);

#[to_layer_message]
#[derive(Clone, Debug)]
enum Message {
    Tick,
    Agents(Result<Reply, String>),
    Spent(Result<Reply, String>),
    Accounts(Vec<(Account, Option<Limits>)>),
    Better(Option<local::Model>),
    Main(String),
    Open(Show),
    Seen(String),
    Mute(Crash),
    Unmute,
    Close,
}

struct Panel {
    agents: Vec<Agent>,
    trouble: Option<String>,
    loaded: bool,
    spent: Vec<Spent>,
    accounts: Vec<(Account, Option<Limits>)>,
    main: String,
    crashes: Vec<Crash>,
    muted: Vec<String>,
    running: local::Running,
    /// Модель, которую стоит поставить вместо той, что есть.
    better: Option<local::Model>,
}

fn load() -> Task<Message> {
    Task::batch([blocking(|| agents::manage(&Ask::Agents), Message::Agents), blocking(|| agents::manage(&Ask::Spent), Message::Spent)])
}

impl Panel {
    fn new() -> (Panel, Task<Message>) {
        let panel = Panel { agents: vec![], trouble: None, loaded: false, spent: vec![], accounts: accounts(), main: OWN.into(), crashes: agents::crashes(), muted: agents::muted(), running: local::running(), better: None };
        (panel, Task::batch([load(), blocking(fresh, Message::Accounts), blocking(local::better, Message::Better)]))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                (self.crashes, self.accounts, self.running) = (agents::crashes(), accounts(), local::running());
                return load();
            }
            Message::Agents(reply) => {
                self.loaded = true;
                match reply {
                    Ok(Reply::Agents(all)) => (self.main, self.agents, self.trouble) = (agents::main_agent(&all), all, None),
                    Ok(_) => {}
                    Err(why) => self.trouble = Some(why),
                }
            }
            Message::Spent(Ok(Reply::Spent(all))) => self.spent = all,
            Message::Accounts(all) => self.accounts = all,
            Message::Better(m) => self.better = m,
            Message::Main(id) => {
                if let Err(e) = rules::set_main_agent(&id) {
                    self.trouble = Some(format!("Не записалось: {e}"));
                }
                self.main = agents::main_agent(&self.agents);
            }
            Message::Open(show) => {
                if let Show::Crash(id) = &show {
                    agents::seen(id);
                }
                show.open();
                std::process::exit(0);
            }
            Message::Seen(id) => {
                agents::seen(&id);
                self.crashes = agents::crashes();
            }
            Message::Mute(c) => {
                agents::mute(&c.program);
                (self.crashes, self.muted) = (agents::crashes(), agents::muted());
            }
            Message::Unmute => {
                agents::unmute_all();
                (self.crashes, self.muted) = (agents::crashes(), vec![]);
            }
            Message::Close => std::process::exit(0),
            _ => {}
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let close = press(icon("close", 18.0, MUTED), Look::Row { selected: false }, Some(Message::Close)).padding(12);
        let head = row![container(title("ИИ-агенты")).width(Length::Fill), close].align_y(Alignment::Center);
        let mut list = column![].spacing(6);
        for c in &self.crashes {
            list = list.push(self.crash(c));
        }
        list = list.push(self.bot(OWN, "ИИ компьютера", local::note(&self.running)));
        if let Some(m) = &self.better {
            let words = container(small(format!("Компьютеру по силам {}, она умнее", m.name))).width(Length::Fill);
            let put = press(text("Поставить").size(SMALL).font(ui::MEDIUM), Look::Accent, Some(Message::Open(Show::Model))).padding([8, 14]);
            list = list.push(container(row![words, put].spacing(8).align_y(Alignment::Center)).padding(Padding::from([0, 14]).bottom(6)));
        }
        for (a, limits) in &self.accounts {
            list = list.push(self.account(a, limits.as_ref()));
        }
        for a in &self.agents {
            let spent = self.spent.iter().find(|s| s.model == a.model).filter(|s| s.week > 0);
            let note = spent.map_or_else(|| a.model_name().to_string(), |s| format!("Токены: {} сегодня, {} за 7 дней", agents::short(s.today), agents::short(s.week)));
            list = list.push(self.bot(&a.id, &a.name, note));
        }
        if let Some(why) = &self.trouble {
            list = list.push(text(why).size(SMALL).color(RED));
        } else if self.loaded && self.agents.is_empty() && self.accounts.is_empty() {
            list = list.push(container(small("Подключите ChatGPT, Claude, Gemini или другой ИИ. Он сможет отвечать, делать файлы и игры, разбирать сбои.")).padding([6, 4]));
        } else if self.loaded {
            list = list.push(container(small("Звезда: главный агент, его зовёт Super+Shift+Ctrl+A. Деньги за токены видны на сайте сервиса.")).padding([6, 4]));
        }
        if !self.muted.is_empty() {
            let words = container(small(format!("Не сообщаю о сбоях: {}", self.muted.join(", ")))).width(Length::Fill);
            list = list.push(row![words, press(text("Сообщать").size(SMALL), Look::Glass, Some(Message::Unmute)).padding([8, 14])].spacing(8).align_y(Alignment::Center));
        }
        let line = |name: &str, words: &'static str, show: Show| {
            press(row![icon(name, 20.0, ACCENT), label(words)].spacing(12).align_y(Alignment::Center), Look::Row { selected: false }, Some(Message::Open(show))).width(Length::Fill)
        };
        let some = !self.agents.is_empty() || !self.accounts.is_empty();
        let mut foot = column![divider()].spacing(2);
        if some {
            foot = foot.push(line("agents", "Спросить главного", Show::Ask("main".into()))).push(line("star", "Сделать игру", Show::Game));
        }
        foot = foot.push(line("plus", "Подключить ИИ", Show::Connect)).push(line("download", "Локальная модель", Show::Model)).push(line("document", "Правила и навыки", Show::Rules));
        let list = scrollable(container(list).padding(Padding::ZERO.right(14))).direction(ui::thin()).height(Length::Fill).width(Length::Fill);
        container(column![head, list, foot].spacing(8))
            .padding(16)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(|_| container::Style { background: Some(ui::SURFACE.into()), border: border::width(1).color(ui::EDGE), ..container::Style::default() })
            .into()
    }

    fn bot<'a>(&self, id: &str, name: &'a str, note: String) -> Element<'a, Message> {
        let main = self.main == id;
        let star = press(icon("star", 18.0, if main { ACCENT } else { MUTED }), Look::Row { selected: false }, Some(Message::Main(id.into()))).padding(13);
        let words = column![text(name).size(BODY).font(ui::MEDIUM).color(TEXT), text(note).size(SMALL).color(MUTED).wrapping(text::Wrapping::None)].spacing(2);
        let open = press(container(words).width(Length::Fill).clip(true), Look::Row { selected: main }, Some(Message::Open(Show::Ask(id.into())))).width(Length::Fill);
        row![open, star].spacing(4).align_y(Alignment::Center).into()
    }

    fn account<'a>(&self, a: &'a Account, limits: Option<&Limits>) -> Element<'a, Message> {
        let now = code::now();
        let mut row = column![self.bot(&a.id(), a.kind.name, a.name.clone())].spacing(6);
        if limits.is_none() {
            row = row.push(container(small("Пределы появятся после входа и первого ответа")).padding(Padding::from([0, 14]).bottom(6)));
        }
        for (name, w) in limits.iter().flat_map(|l| l.windows()) {
            let used = w.percent(now);
            let color = if used >= 90 { RED } else { ACCENT };
            let bar = progress_bar(0.0..=100.0, f32::from(used)).girth(6).length(Length::Fill).style(move |_| progress_bar::Style {
                background: Color { a: 0.12, ..Color::WHITE }.into(),
                bar: color.into(),
                border: border::rounded(3),
            });
            let words = row![container(small(format!("{name}: {used} %"))).width(Length::Fill), small(w.left(now))];
            row = row.push(container(column![words, bar].spacing(5)).padding(Padding::from([0, 14]).bottom(6)));
        }
        if let Some(old) = limits.and_then(|l| l.old(now)) {
            row = row.push(container(small(old)).padding(Padding::from([0, 14]).bottom(6)));
        }
        row.into()
    }

    fn crash<'a>(&self, c: &'a Crash) -> Element<'a, Message> {
        let times = if c.times > 1 { format!(". С включения компьютера: {}", c.times) } else { String::new() };
        let words = column![text(format!("Упала программа {}", c.program)).size(BODY).font(ui::MEDIUM).color(TEXT), small(format!("{}{times}", c.time))].spacing(2);
        let button = |s, look, m| press(text(s).size(SMALL).font(ui::MEDIUM), look, Some(m)).padding([9, 14]);
        let buttons = row![
            button("Разобрать", Look::Accent, Message::Open(Show::Crash(c.id.clone()))),
            button("Скрыть", Look::Glass, Message::Seen(c.id.clone())),
            button("Не сообщать", Look::Glass, Message::Mute(c.clone())),
        ];
        container(column![words, buttons.spacing(6)].spacing(10))
            .padding([12, 14])
            .width(Length::Fill)
            .style(|_| container::Style { background: Some(Color { a: 0.1, ..RED }.into()), border: border::rounded(14).width(1).color(Color { a: 0.4, ..RED }), ..container::Style::default() })
            .into()
    }

    fn subscription(&self) -> Subscription<Message> {
        let escape = event::listen_with(|e, _, _| match e {
            Event::Keyboard(keyboard::Event::KeyPressed { key: Key::Named(Named::Escape), .. }) => Some(Message::Close),
            _ => None,
        });
        Subscription::batch([escape, time::every(Duration::from_secs(5)).map(|_| Message::Tick)])
    }
}

fn accounts() -> Vec<(Account, Option<Limits>)> {
    code::accounts().into_iter().map(|a| { let l = a.limits(); (a, l) }).collect()
}

/// Codex о пределах можно спросить, но это несколько секунд.
fn fresh() -> Vec<(Account, Option<Limits>)> {
    code::accounts().iter().for_each(Account::refresh);
    accounts()
}

/// `true`: панель уже была открыта и теперь закроется.
fn toggled() -> bool {
    let Some(path) = std::env::var_os("XDG_RUNTIME_DIR").map(|d| PathBuf::from(d).join("agos-panel.sock")) else { return false };
    if UnixStream::connect(&path).is_ok() {
        return true;
    }
    let _ = std::fs::remove_file(&path);
    if let Ok(l) = UnixListener::bind(path) {
        std::thread::spawn(move || {
            if l.accept().is_ok() {
                std::process::exit(0);
            }
        });
    }
    false
}

pub fn run() -> Result<(), iced_layershell::Error> {
    if toggled() {
        return Ok(());
    }
    agents::set_invited();
    let place = LayerShellSettings {
        anchor: Anchor::Top | Anchor::Right,
        layer: Layer::Top,
        size: Some(SIZE),
        exclusive_zone: 0,
        margin: (0, 0, 0, 0),
        // Esc закрывает панель, если её нажали. Набор в приложении она не перебивает.
        keyboard_interactivity: KeyboardInteractivity::OnDemand,
        ..LayerShellSettings::default()
    };
    let panel = iced_layershell::application(Panel::new, "agos-agents-panel", Panel::update, Panel::view)
        .subscription(Panel::subscription)
        .theme(|_: &Panel| ui::theme())
        .style(|_, _| iced::theme::Style { background_color: ui::SURFACE, text_color: TEXT })
        .default_font(ui::REGULAR)
        .layer_settings(place);
    ui::FONTS.into_iter().fold(panel, |p, font| p.font(font)).run()
}
