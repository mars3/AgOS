//! Панель агентов под полосой. Кто подключён, кто главный, сколько потрачено, что упало.
//! Рисует её `shell/qml/Agents.qml`.

use crate::assist;
use crate::task::{Part, Task, blocking};
use agos_shell::agents::cloud::{Agent, Ask, Reply, Spent};
use agos_shell::agents::{self, OWN, Show, crash::Crash, rules};
use agos_shell::code::{self, Account, Limits};
use agos_shell::local;
use serde_json::{Value, json};
use std::sync::mpsc::Sender;
use std::time::Duration;

#[derive(Clone, Debug)]
pub enum Message {
    Tick,
    /// Клавиша или кнопка на полосе: открыть, а открытую закрыть.
    Toggle,
    Agents(Result<Reply, String>),
    Spent(Result<Reply, String>),
    Accounts(Vec<(Account, Option<Limits>)>),
    Better(Option<local::Model>),
    Main(String),
    Open(Show),
    Seen(String),
    Mute(String),
    Unmute,
    Close,
}

#[derive(Default)]
pub struct Panel {
    /// Свой ИИ отвечает в полоске.
    strip: Option<Sender<assist::Message>>,
    open: bool,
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
    pub fn new(strip: Sender<assist::Message>) -> Panel {
        Panel { strip: Some(strip), ..Panel::default() }
    }

    /// Всё, что лежит в файлах рядом: читается сразу.
    fn reread(&mut self) {
        (self.crashes, self.muted, self.accounts, self.running) = (agents::crashes(), agents::muted(), accounts(), local::running());
    }

    fn bot(&self, id: &str, name: &str, note: String) -> Value {
        json!({ "id": id, "name": name, "note": note, "main": self.main == id, "bars": [] })
    }

    fn account(&self, a: &Account, limits: Option<&Limits>) -> Value {
        let now = code::now();
        let mut bot = self.bot(&a.id(), a.kind.name, a.name.clone());
        bot["bars"] = limits.iter().flat_map(|l| l.windows()).map(|(name, w)| json!({ "name": name, "used": w.percent(now), "left": w.left(now) })).collect();
        if limits.is_none() {
            bot["hint"] = "Пределы появятся после входа и первого ответа".into();
        } else if let Some(old) = limits.and_then(|l| l.old(now)) {
            bot["hint"] = old.into();
        }
        bot
    }

    fn list(&self) -> Vec<Value> {
        let mut list = vec![self.bot(OWN, "ИИ компьютера", local::note(&self.running))];
        list.extend(self.accounts.iter().map(|(a, limits)| self.account(a, limits.as_ref())));
        list.extend(self.agents.iter().map(|a| {
            let spent = self.spent.iter().find(|s| s.model == a.model).filter(|s| s.week > 0);
            let note = spent.map_or_else(|| a.model_name().to_string(), |s| format!("Токены: {} сегодня, {} за 7 дней", agents::short(s.today), agents::short(s.week)));
            self.bot(&a.id, &a.name, note)
        }));
        list
    }
}

impl Part for Panel {
    type Message = Message;
    const NAME: &'static str = "agents";

    /// Закрытая панель ничего не читает.
    fn every(&self) -> Option<Duration> {
        self.open.then_some(Duration::from_secs(5))
    }

    fn tick() -> Message {
        Message::Tick
    }

    fn press(&self, what: &str, arg: &Value) -> Option<Message> {
        let text = || arg.as_str().map(String::from);
        Some(match what {
            "toggle" => Message::Toggle,
            "close" => Message::Close,
            "main" => Message::Main(text()?),
            "open" => Message::Open(Show::from_words(&serde_json::from_value::<Vec<String>>(arg.clone()).ok()?)?),
            "seen" => Message::Seen(text()?),
            "mute" => Message::Mute(text()?),
            "unmute" => Message::Unmute,
            _ => return None,
        })
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.reread();
                return load();
            }
            Message::Toggle if self.open => self.open = false,
            Message::Toggle => {
                self.open = true;
                agents::set_invited();
                self.reread();
                if self.main.is_empty() {
                    self.main = OWN.into();
                }
                return Task::batch([load(), blocking(fresh, Message::Accounts), blocking(local::better, Message::Better)]);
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
            Message::Spent(_) => {}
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
                    let program = self.crashes.iter().find(|c| c.id == *id).map(|c| c.program.clone());
                    agents::seen(id);
                    self.open = false;
                    // Внешнего агента нет или главный свой: разбирает он.
                    if let (true, Some(program), Some(strip)) = (self.main == OWN, program, &self.strip) {
                        let _ = strip.send(assist::Message::Typed(format!("Почему упала программа {program}?")));
                        return Task::none();
                    }
                }
                show.open();
                self.open = false;
            }
            Message::Seen(id) => {
                agents::seen(&id);
                self.reread();
            }
            Message::Mute(program) => {
                agents::mute(&program);
                self.reread();
            }
            Message::Unmute => {
                agents::unmute_all();
                self.reread();
            }
            Message::Close => self.open = false,
        }
        Task::none()
    }

    fn view(&self) -> Value {
        let some = !self.agents.is_empty() || !self.accounts.is_empty();
        let hint = if self.trouble.is_some() || !self.loaded {
            ""
        } else if some {
            "Звезда: главный агент, его зовёт Super+Shift+Ctrl+A. Деньги за токены видны на сайте сервиса."
        } else {
            "Подключите ChatGPT, Claude, Gemini или другой ИИ. Он сможет отвечать, делать файлы и игры, разбирать сбои."
        };
        let crash = |c: &Crash| {
            let times = if c.times > 1 { format!(". С включения компьютера: {}", c.times) } else { String::new() };
            json!({ "id": c.id, "program": c.program, "note": format!("{}{times}", c.time) })
        };
        json!({
            "open": self.open,
            "crashes": self.crashes.iter().map(crash).collect::<Vec<_>>(),
            "list": self.list(),
            "better": self.better.as_ref().map(|m| &m.name),
            "some": some,
            "trouble": self.trouble,
            "hint": hint,
            "muted": self.muted.join(", "),
        })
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
