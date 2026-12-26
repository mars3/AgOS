//! Подключение: сервис, ключ, модель и имя.

use crate::talk::cloud::{Agent, Ask, MAX_NAME, Reply};
use crate::talk::vendors::{self, VENDORS};
use crate::{manage, thin};
use agos_shell::ui::{self, BIG, BODY, LIGHT, Look, MUTED, RED, SMALL, TEXT, icon, label, press, small, title};
use agos_shell::code::{self, Account, KINDS, Kind};
use iced::widget::{Space, column, container, operation, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Task};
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
    /// Официальная программа: имя аккаунта.
    Account(&'static Kind),
    Model { link: String, models: Vec<String>, picked: Option<String> },
}

#[derive(Clone, Debug)]
pub enum Message {
    Back,
    Vendor(&'static str),
    Account(&'static Kind),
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
    Account(Account),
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

fn field<'a>(hint: &'a str, value: &'a str) -> text_input::TextInput<'a, Message> {
    text_input(hint, value).padding([14, 16]).size(BODY).font(ui::REGULAR).style(ui::input_style)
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
                self.name = code::free_name(kind, &code::accounts());
                self.step = Step::Account(kind);
                return Next::Stay(operation::focus(FIRST));
            }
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
                        self.step = Step::Model { link, models, picked: None };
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
                    self.name = free_name(link, model.split_once('/').map_or(&model, |(_, m)| m), agents);
                    *picked = Some(model);
                }
            }
            Message::Name(name) => self.name = name.chars().take(MAX_NAME).collect(),
            Message::Add => {
                if let Step::Account(kind) = self.step {
                    let a = Account { kind, name: self.name.trim().into() };
                    if !code::good_name(&a.name) {
                        self.error = Some("В имени подойдут буквы, цифры, пробел, точка, дефис и подчёркивание".into());
                    } else if a.exists() {
                        self.error = Some("Аккаунт с таким именем уже есть".into());
                    } else if let Err(e) = a.create() {
                        self.error = Some(format!("Папка аккаунта не создалась: {e}"));
                    } else {
                        return Next::Account(a);
                    }
                    return Next::Stay(Task::none());
                }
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
            Step::Account(kind) => (kind.name.into(), self.account(kind)),
            Step::Key(None) => ("Другой сервис".into(), self.key(None)),
            Step::Model { link, models, picked } => (format!("Модель {}", service(link)), self.models(link, models, picked.as_deref())),
        };
        let back = press(icon("back", 20.0, TEXT), Look::Row { selected: false }, Some(Message::Back)).padding(12);
        let head = row![back, text(name).size(BIG).font(LIGHT).color(TEXT)].spacing(10).align_y(Alignment::Center);
        let mut page = column![head].spacing(20);
        if let Some(why) = &self.error {
            page = page.push(text(why).size(BODY).color(RED));
        }
        if self.busy {
            page = page.push(small("Спрашиваю сервис, это несколько секунд…"));
        }
        container(page.push(inside).max_width(820)).padding(24).center_x(Length::Fill).height(Length::Fill).into()
    }

    fn vendors<'a>(&'a self, agents: &'a [Agent]) -> Element<'a, Message> {
        let tile = |name: &'a str, note: &'a str, message| {
            let words = column![text(name).size(BODY).font(ui::BOLD).color(TEXT), text(note).size(SMALL).color(MUTED)].spacing(4);
            press(words, Look::Tile, Some(message)).width(Length::Fill)
        };
        let has = |link: &str| agents.iter().any(|a| a.link() == link);
        let known = VENDORS.iter().map(|v| if has(v.id) { tile(v.name, "Ключ уже есть", Message::Link(v.id.into())) } else { tile(v.name, v.company, Message::Vendor(v.id)) });
        let mut mine: Vec<&str> = agents.iter().map(Agent::link).filter(|l| vendors::find(l).is_none()).collect();
        mine.sort_unstable();
        mine.dedup();
        let mine = mine.into_iter().map(|l| tile(l, "Ключ уже есть", Message::Link(l.into())));
        let mut tiles: Vec<_> = known.chain(mine).chain([tile("Другой сервис", "По адресу, как у OpenAI", Message::Other)]).map(Element::from).collect();
        let own = KINDS.iter().map(|k| tile(k.name, k.plans, Message::Account(k)).into());
        let own = row(own.chain([Space::new().width(Length::Fill).into()])).spacing(12);
        let mut rows = column![].spacing(12);
        while !tiles.is_empty() {
            let n = tiles.len().min(3);
            let mut line = row(tiles.drain(..n)).spacing(12);
            for _ in n..3 {
                line = line.push(Space::new().width(Length::Fill));
            }
            rows = rows.push(line);
        }
        let subscription = column![title("По подписке"), small("Официальные программы сервисов. Работают в своём окне, пределы подписки видны в панели агентов.")].spacing(4);
        let note = column![title("По ключу"), small("Ключ API выдаёт сам сервис, обычно за отдельную плату. Подписка его не заменяет.")].spacing(4);
        scrollable(column![subscription, own, note, rows].spacing(18).padding(iced::Padding::ZERO.right(14))).direction(thin()).into()
    }

    fn account(&self, kind: &'static Kind) -> Element<'_, Message> {
        let terms = row![icon("browser", 20.0, TEXT), label("Условия сервиса")].spacing(10).align_y(Alignment::Center);
        let ready = !self.name.trim().is_empty();
        column![
            small(format!("Подойдёт подписка {} или ключ API. {} это программа {}. В AgOS она не входит и скачается из официального выпуска в каталоге npm, когда вы согласитесь.", kind.plans, kind.name, kind.company)),
            small("Как назвать аккаунт? Их может быть несколько, у каждого свой вход, настройки и история."),
            field("Имя", &self.name).id(FIRST).on_input(Message::Name).on_submit(Message::Add),
            row![press(label("Продолжить"), Look::Accent, ready.then_some(Message::Add)), press(terms, Look::Glass, Some(Message::Keys(kind.terms)))].spacing(12),
            small("Агент откроется в своём окне и видит только папку «Агенты» и интернет. Вход вы делаете в самой программе."),
        ]
        .spacing(16)
        .into()
    }

    fn key(&self, vendor: Option<&'static str>) -> Element<'_, Message> {
        let mut form = column![].spacing(14);
        match vendor.and_then(vendors::find) {
            Some(v) => {
                let open = row![icon("browser", 20.0, TEXT), label("Открыть страницу с ключом")].spacing(10).align_y(Alignment::Center);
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
    fn key_is_forgotten_once_sent() {
        let mut c = Connect { step: Step::Key(Some("openai")), key: "sk-1".into(), ..Connect::default() };
        assert!(matches!(c.update(Message::Check, &[]), Next::Stay(_)));
        assert!(c.key.is_empty() && c.busy);
    }
}
