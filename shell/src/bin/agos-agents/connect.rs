//! Подключение: сервис, ключ, модель и имя.

use crate::talk::cloud::{Agent, Ask, MAX_NAME, Reply};
use crate::talk::vendors::{self, VENDORS};
use crate::{manage, thin};
use agos_shell::ui::{self, BIG, BODY, Look, SMALL, icon, label, press, small, title};
use agos_shell::ui::paint;
use agos_shell::code::{self, Account, KINDS, Kind};
use iced::widget::{Space, column, container, operation, row, scrollable, text, text_input};
use iced::{Alignment, Color, Element, Length, Task, border};
use std::process::{Command, Stdio};

const FIRST: &str = "first";
/// Больше строк человек не просмотрит: дальше помогает поиск.
const SHOWN: usize = 40;

#[derive(Default)]
pub struct Connect {
    step: Step,
    url: String,
    key: String,
    filter: String,
    name: String,
    busy: bool,
    error: Option<String>,
}

#[derive(Default, PartialEq)]
enum Step {
    #[default]
    Vendor,
    /// Ключ сервиса из списка. `None`: другой сервис по адресу.
    Key(Option<&'static str>),
    Model { link: String, models: Vec<String>, picked: Option<String> },
}

#[derive(Clone, Debug)]
pub enum Message {
    Back,
    Vendor(&'static str),
    /// Официальная программа: новый аккаунт и сразу вход.
    Account(&'static Kind),
    Open(Account),
    Other,
    /// Ещё одна модель по ключу, который уже есть.
    Link(String),
    Url(String),
    Key(String),
    Keys(&'static str),
    Check,
    Reply(Result<Reply, String>),
    Filter(String),
    Pick(String),
    Name(String),
    Add,
}

pub enum Next {
    Stay(Task<Message>),
    Added(Vec<Agent>),
    /// Открыть окно агента. `true`: он только что подключён.
    Account(Account, bool),
    Close,
}

fn service(link: &str) -> &str {
    vendors::find(link).map_or(link, |v| v.name)
}

/// Имя по умолчанию: как зовут ИИ, а если такой уже есть, то по модели.
fn free_name(link: &str, model: &str, agents: &[Agent]) -> String {
    let short = model.rsplit('/').next().unwrap_or(model);
    // У сервисов со многими моделями имя сервиса ничего не говорит.
    let service = Some(service(link)).filter(|_| !matches!(link, "openrouter" | "groq") && vendors::find(link).is_some());
    let cut = |s: &str| s.chars().take(MAX_NAME).collect::<String>();
    let taken = |n: &str| agents.iter().any(|a| a.name.to_lowercase() == n.to_lowercase());
    let numbered = (2..).map(|i| format!("{} {i}", short.chars().take(MAX_NAME - 3).collect::<String>()));
    service.map(cut).into_iter().chain([cut(short)]).chain(numbered).find(|n| !taken(n)).expect("чисел хватит")
}

fn model_name(model: &str) -> &str {
    model.split_once('/').map_or(model, |(_, m)| m)
}

/// Обычная модель сервиса, чтобы не выбирать из десятков: свежая из главной линейки.
/// Сервис переименовал её или линейки нет: человек выбирает сам, как раньше.
fn usual(link: &str, models: &[String]) -> Option<String> {
    let line = match link {
        "openai" => "gpt-",
        "anthropic" => "claude-sonnet-",
        "google" => "gemini-",
        "xai" => "grok-",
        "deepseek" => "deepseek-",
        "moonshot" => "kimi-",
        "mistral" => "mistral-large",
        _ => return None,
    };
    const SPECIAL: [&str; 17] = ["mini", "nano", "lite", "embed", "tts", "image", "audio", "vision", "realtime", "search", "code", "instruct", "live", "turbo", "transcribe", "preview", "robotics"];
    // Числа с начала имени: 5.4 новее 5.1. Дата выпуска в конце не считается.
    let version = |m: &str| m.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map_while(|n| n.parse::<u32>().ok().filter(|n| *n < 100)).collect::<Vec<_>>();
    let fit = models.iter().filter(|m| {
        let name = model_name(m);
        name.starts_with(line) && !name.split('-').any(|part| SPECIAL.iter().any(|w| part.starts_with(w)))
    });
    fit.max_by_key(|m| (version(model_name(m)), std::cmp::Reverse(m.len()))).cloned()
}

fn field<'a>(hint: &'a str, value: &'a str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).padding([14, 16]).size(BODY).font(paint::regular()).style(ui::input_style)
}

impl Connect {
    fn go(&mut self, ask: Ask) -> Next {
        (self.busy, self.error) = (true, None);
        Next::Stay(manage(ask).map(Message::Reply))
    }

    pub fn update(&mut self, message: Message, agents: &[Agent]) -> Next {
        // Пока служба занята, её ответ важнее нажатий. Уйти можно всегда.
        if self.busy && !matches!(message, Message::Reply(_) | Message::Back) {
            return Next::Stay(Task::none());
        }
        match message {
            Message::Back if self.step == Step::Vendor || self.busy => return Next::Close,
            Message::Back => *self = Connect::default(),
            Message::Vendor(id) => {
                self.step = Step::Key(Some(id));
                return Next::Stay(operation::focus(FIRST));
            }
            Message::Account(kind) => {
                // Имя придумываем сами: второй аккаунт бывает редко, а вопрос остановил бы каждого.
                let a = Account { kind, name: code::free_name(kind, &code::accounts()) };
                match a.create() {
                    Ok(()) => return Next::Account(a, true),
                    Err(e) => self.error = Some(format!("Папка аккаунта не создалась: {e}")),
                }
            }
            Message::Open(a) => return Next::Account(a, false),
            Message::Other => {
                self.step = Step::Key(None);
                return Next::Stay(operation::focus(FIRST));
            }
            Message::Link(link) => return self.go(Ask::Models { link }),
            Message::Url(url) => self.url = url,
            Message::Key(key) => self.key = key,
            Message::Keys(url) => {
                std::thread::spawn(move || Command::new("/usr/bin/agos-browser").arg(url).stdin(Stdio::null()).status());
            }
            Message::Check => {
                let key = std::mem::take(&mut self.key);
                if key.trim().is_empty() {
                    return Next::Stay(Task::none());
                }
                return match self.step {
                    Step::Key(Some(vendor)) => self.go(Ask::Connect { vendor: vendor.into(), key }),
                    _ => {
                        let url = self.url.clone();
                        self.go(Ask::ConnectOther { url, key })
                    }
                };
            }
            Message::Reply(reply) => {
                self.busy = false;
                match reply {
                    Ok(Reply::Models { link, models }) => {
                        let picked = usual(&link, &models);
                        if let Some(m) = &picked {
                            self.name = free_name(&link, model_name(m), agents);
                        }
                        self.step = Step::Model { link, models, picked };
                        return Next::Stay(operation::focus(FIRST));
                    }
                    Ok(Reply::Agents(agents)) => return Next::Added(agents),
                    Ok(Reply::Servers(_) | Reply::Spent(_)) => {}
                    Ok(Reply::Error(why)) | Err(why) => self.error = Some(why),
                }
            }
            Message::Filter(filter) => self.filter = filter,
            Message::Pick(model) => {
                if let Step::Model { link, picked, .. } = &mut self.step {
                    self.name = free_name(link, model_name(&model), agents);
                    *picked = Some(model);
                }
            }
            Message::Name(name) => self.name = name.chars().take(MAX_NAME).collect(),
            Message::Add => {
                if let Step::Model { picked: Some(model), .. } = &self.step {
                    let ask = Ask::Add { name: self.name.clone(), model: model.clone() };
                    return self.go(ask);
                }
            }
        }
        Next::Stay(Task::none())
    }

    pub fn view<'a>(&'a self, agents: &'a [Agent]) -> Element<'a, Message> {
        let (name, inside): (String, Element<_>) = match &self.step {
            Step::Vendor => ("Подключить ИИ".into(), self.vendors(agents)),
            Step::Key(Some(id)) => (format!("Ключ {}", service(id)), self.key(Some(id))),
            Step::Key(None) => ("Другой сервис".into(), self.key(None)),
            Step::Model { link, models, picked } => (format!("Модель {}", service(link)), self.models(link, models, picked.as_deref())),
        };
        let back = press(icon("back", 20.0, paint::text()), Look::Row { selected: false }, Some(Message::Back)).padding(12);
        let head = row![back, text(name).size(BIG).font(paint::light()).color(paint::text())].spacing(10).align_y(Alignment::Center);
        let mut page = column![head].spacing(20);
        if let Some(why) = &self.error {
            page = page.push(text(why).size(BODY).color(paint::red()));
        }
        if self.busy {
            page = page.push(small("Спрашиваю сервис, это несколько секунд…"));
        }
        container(page.push(inside).max_width(820)).padding(24).center_x(Length::Fill).height(Length::Fill).into()
    }

    fn vendors<'a>(&'a self, agents: &'a [Agent]) -> Element<'a, Message> {
        let tile = |name: &'a str, note: &'a str, message| {
            let words = column![text(name).size(BODY).font(paint::bold()).color(paint::text()), text(note).size(SMALL).color(paint::muted())].spacing(4);
            press(words, Look::Tile, Some(message)).width(Length::Fill)
        };
        let has = |link: &str| agents.iter().any(|a| a.link() == link);
        let known = VENDORS.iter().map(|v| if has(v.id) { tile(v.name, "Ключ уже есть", Message::Link(v.id.into())) } else { tile(v.name, v.company, Message::Vendor(v.id)) });
        let mut mine: Vec<&str> = agents.iter().map(Agent::link).filter(|l| vendors::find(l).is_none()).collect();
        mine.sort_unstable();
        mine.dedup();
        let mine = mine.into_iter().map(|l| tile(l, "Ключ уже есть", Message::Link(l.into())));
        let mut tiles: Vec<_> = known.chain(mine).chain([tile("Другой сервис", "По адресу, как у OpenAI", Message::Other)]).map(Element::from).collect();
        let mut rows = column![].spacing(12);
        while !tiles.is_empty() {
            let n = tiles.len().min(3);
            let mut line = row(tiles.drain(..n)).spacing(12);
            for _ in n..3 {
                line = line.push(Space::new().width(Length::Fill));
            }
            rows = rows.push(line);
        }
        let accounts = code::accounts();
        let own = row(KINDS.iter().map(|k| program(k, accounts.iter().find(|a| a.kind == k)))).spacing(12);
        let subscription = column![title("По подписке"), small("Ключ не нужен. Нажмите кнопку, и AgOS скачает официальную программу и откроет вход в браузере.")].spacing(4);
        let terms = KINDS.iter().map(|k| press(text(format!("Условия {}", k.company)).size(SMALL), Look::Row { selected: false }, Some(Message::Keys(k.terms))).padding([6, 8]).into());
        let agree = column![small("Программы скачиваются с npmjs.org, каждая около 170 МБ, на диске около 500. Нажимая кнопку, вы принимаете условия производителя."), row(terms).spacing(4)].spacing(2);
        let note = column![title("По ключу"), small("Ключ API выдаёт сам сервис, обычно за отдельную плату. Подписка его не заменяет.")].spacing(4);
        scrollable(column![subscription, own, agree, note, rows].spacing(18).padding(iced::Padding::ZERO.right(14))).direction(thin()).into()
    }

    fn key(&self, vendor: Option<&'static str>) -> Element<'_, Message> {
        let mut form = column![].spacing(14);
        match vendor.and_then(vendors::find) {
            Some(v) => {
                let open = row![icon("browser", 20.0, paint::text()), label("Открыть страницу с ключом")].spacing(10).align_y(Alignment::Center);
                form = form.push(small("1. Создайте ключ на сайте сервиса и скопируйте его.")).push(press(open, Look::Glass, Some(Message::Keys(v.keys)))).push(small("2. Вставьте ключ сюда."));
            }
            None => {
                form = form.push(small("Подойдёт любой сервис с адресом вида OpenAI. Только https."));
                form = form.push(field("https://api.example.com/v1", &self.url).id(FIRST).on_input(Message::Url));
            }
        }
        let mut key = field("Ключ", &self.key).secure(true).on_input(Message::Key).on_submit(Message::Check);
        if vendor.is_some() {
            key = key.id(FIRST);
        }
        let ready = !self.busy && !self.key.trim().is_empty() && (vendor.is_some() || !self.url.trim().is_empty());
        form.push(key)
            .push(press(label("Проверить ключ"), Look::Accent, ready.then_some(Message::Check)))
            .push(small("Ключ хранится в зашифрованном разделе. Ни экран, ни ИИ, ни другие программы его не видят."))
            .into()
    }

    fn models<'a>(&'a self, link: &'a str, models: &'a [String], picked: Option<&'a str>) -> Element<'a, Message> {
        let filter = self.filter.to_lowercase();
        let found: Vec<_> = models.iter().filter(|m| m.to_lowercase().contains(&filter)).collect();
        let mut list = column![].spacing(2);
        for m in found.iter().take(SHOWN) {
            let name = m.strip_prefix(link).and_then(|m| m.strip_prefix('/')).unwrap_or(m);
            list = list.push(press(text(name).size(BODY), Look::Row { selected: picked == Some(m) }, Some(Message::Pick(m.to_string()))).width(Length::Fill));
        }
        if found.is_empty() {
            list = list.push(small("Ничего не нашлось"));
        } else if found.len() > SHOWN {
            list = list.push(container(small(format!("И ещё {}. Начните вводить название.", found.len() - SHOWN))).padding(14));
        }
        let mut page = column![
            field("Найти модель", &self.filter).id(FIRST).on_input(Message::Filter),
            scrollable(list.padding(iced::Padding::ZERO.right(14))).direction(thin()).width(Length::Fill).height(Length::Fill),
        ];
        if picked.is_some() {
            let ready = !self.busy && !self.name.trim().is_empty();
            let name = field("Имя", &self.name).on_input(Message::Name).on_submit(Message::Add);
            page = page.push(row![small("Имя"), name, press(label("Подключить"), Look::Accent, ready.then_some(Message::Add))].spacing(12).align_y(Alignment::Center));
        }
        page.spacing(14).into()
    }
}

/// Claude Code или Codex: одна кнопка до входа.
fn program<'a>(kind: &'static Kind, have: Option<&Account>) -> Element<'a, Message> {
    let button = |words: &'static str, look, m| press(label(words), look, Some(m)).padding([12, 18]);
    let buttons = match have {
        Some(a) => row![button("Открыть", Look::Accent, Message::Open(a.clone())), button("Ещё аккаунт", Look::Glass, Message::Account(kind))],
        None => row![button(if code::installed(kind) { "Войти" } else { "Установить и войти" }, Look::Accent, Message::Account(kind))],
    };
    let words = column![text(kind.name).size(BIG).font(paint::light()).color(paint::text()), small(format!("Для подписки {}", kind.plans))].spacing(4);
    container(column![words, buttons.spacing(8)].spacing(16))
        .padding(18)
        .width(Length::Fill)
        .style(|_| container::Style { background: Some(paint::veil(0.05).into()), border: border::rounded(paint::field()).width(1).color(Color { a: 0.5, ..paint::accent() }), ..container::Style::default() })
        .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_name_is_short_and_free() {
        let a = |name: &str| Agent { id: "1".into(), name: name.into(), model: "openai/x".into() };
        assert_eq!(free_name("openai", "gpt", &[]), "ChatGPT");
        assert_eq!(free_name("openai", "gpt", &[a("chatgpt")]), "gpt");
        assert_eq!(free_name("openai", "gpt", &[a("ChatGPT"), a("gpt")]), "gpt 2");
        assert_eq!(free_name("openrouter", "meta/llama:free", &[]), "llama:free");
        assert_eq!(free_name("my-host", &"м".repeat(50), &[]).chars().count(), MAX_NAME);
    }

    #[test]
    fn usual_model_is_fresh_and_general() {
        let pick = |link: &str, all: &[&str]| usual(link, &all.iter().map(|m| format!("{link}/{m}")).collect::<Vec<_>>()).map(|m| m.split_once('/').unwrap().1.to_string());
        assert_eq!(pick("openai", &["gpt-4o", "gpt-5.1", "gpt-5.4-mini", "gpt-5.4", "gpt-5.4-2026-03-05", "gpt-image-2", "o3"]).as_deref(), Some("gpt-5.4"));
        assert_eq!(pick("anthropic", &["claude-opus-4-6", "claude-sonnet-4-5-20250929", "claude-sonnet-4-6"]).as_deref(), Some("claude-sonnet-4-6"));
        assert_eq!(pick("google", &["gemini-2.5-flash-lite", "gemini-2.5-pro", "gemini-3-flash"]).as_deref(), Some("gemini-3-flash"));
        assert_eq!(pick("openrouter", &["meta/llama"]), None);
        assert_eq!(pick("openai", &["whisper-1"]), None);
    }

    #[test]
    fn key_is_forgotten_once_sent() {
        let mut c = Connect { step: Step::Key(Some("openai")), key: "sk-1".into(), ..Connect::default() };
        assert!(matches!(c.update(Message::Check, &[]), Next::Stay(_)));
        assert!(c.key.is_empty() && c.busy);
    }
}
