//! Серверы MCP: чужие инструменты, о которых могут просить подключённые агенты.

use crate::talk::cloud::{Ask, MAX_NAME, MAX_SERVERS, Reply, Server};
use crate::{manage, thin};
use agos_shell::ui::{self, BIG, BODY, Look, SMALL, card, icon, label, press, small};
use agos_shell::ui::paint;
use iced::widget::{Space, column, container, operation, row, scrollable, text, text_input};
use iced::{Alignment, Element, Length, Task};

const FIRST: &str = "server";

#[derive(Default)]
pub struct Servers {
    all: Vec<Server>,
    name: String,
    url: String,
    token: String,
    busy: bool,
    /// Нажато «Отключить», ждём второго нажатия.
    removing: Option<String>,
    error: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Back,
    Name(String),
    Url(String),
    Token(String),
    Add,
    AskRemove(Option<String>),
    Remove(String),
    Reply(Result<Reply, String>),
}

/// Имя по адресу: `https://mcp.notion.com/mcp` это «notion».
fn guess(url: &str) -> String {
    let host = url.trim().strip_prefix("https://").and_then(|r| r.split(['/', ':']).next()).unwrap_or("");
    let parts: Vec<_> = host.split('.').collect();
    let main = if parts.len() >= 2 { parts[parts.len() - 2] } else { "" };
    main.chars().take(MAX_NAME).collect()
}

fn count(n: usize) -> String {
    let word = match (n % 10, n % 100) {
        (_, 11..=14) => "инструментов",
        (1, _) => "инструмент",
        (2..=4, _) => "инструмента",
        _ => "инструментов",
    };
    format!("{n} {word}")
}

impl Servers {
    pub fn new() -> (Servers, Task<Message>) {
        let new = Servers { busy: true, ..Servers::default() };
        (new, Task::batch([manage(Ask::Servers).map(Message::Reply), operation::focus(FIRST)]))
    }

    fn ready(&self) -> bool {
        !self.busy && !self.url.trim().is_empty() && self.all.len() < MAX_SERVERS
    }

    /// `None`: человек уходит со страницы.
    pub fn update(&mut self, message: Message) -> Option<Task<Message>> {
        match message {
            Message::Back => return None,
            Message::Name(name) => self.name = name.chars().take(MAX_NAME).collect(),
            Message::Url(url) => self.url = url,
            Message::Token(token) => self.token = token,
            Message::AskRemove(id) => self.removing = id,
            Message::Add if self.ready() => {
                let name = Some(self.name.trim()).filter(|n| !n.is_empty()).map_or_else(|| guess(&self.url), Into::into);
                (self.busy, self.error) = (true, None);
                let ask = Ask::AddServer { name, url: self.url.clone(), token: std::mem::take(&mut self.token) };
                return Some(manage(ask).map(Message::Reply));
            }
            Message::Remove(id) if !self.busy => {
                (self.busy, self.error, self.removing) = (true, None, None);
                return Some(manage(Ask::RemoveServer { id }).map(Message::Reply));
            }
            Message::Add | Message::Remove(_) => {}
            Message::Reply(reply) => {
                self.busy = false;
                match reply {
                    Ok(Reply::Servers(all)) => {
                        // Список вырос, значит сервер принят и поля больше не нужны.
                        if all.len() > self.all.len() {
                            (self.name, self.url) = Default::default();
                        }
                        self.all = all;
                    }
                    Ok(_) => {}
                    Err(why) => self.error = Some(why),
                }
            }
        }
        Some(Task::none())
    }

    pub fn view(&self) -> Element<'_, Message> {
        let back = press(icon("back", 20.0, paint::text()), Look::Row { selected: false }, Some(Message::Back)).padding(12);
        let head = row![back, text("Серверы MCP").size(BIG).font(paint::light()).color(paint::text())].spacing(10).align_y(Alignment::Center);
        let note = small("Сервер даёт агентам новые инструменты: поиск, задачи, документы. Каждое обращение вы увидите целиком и разрешите сами. Имена и описания инструментов уходят агенту вместе с вопросом, если вы спрашиваете его одного.");
        let mut page = column![head, note].spacing(18);
        for s in &self.all {
            page = page.push(self.server(s));
        }
        if let Some(why) = &self.error {
            page = page.push(text(why).size(BODY).color(paint::red()));
        }
        if self.busy {
            page = page.push(small("Спрашиваю службу, это несколько секунд…"));
        }
        if self.all.len() < MAX_SERVERS {
            let field = |hint, value| text_input(hint, value).padding([14, 16]).size(BODY).font(paint::regular()).style(ui::input_style);
            let form = column![
                field("https://mcp.example.com/mcp", &self.url).id(FIRST).on_input(Message::Url).on_submit(Message::Add),
                field("Имя, по желанию", &self.name).on_input(Message::Name).on_submit(Message::Add),
                field("Токен, если сервер его просит", &self.token).secure(true).on_input(Message::Token).on_submit(Message::Add),
                press(label("Подключить сервер"), Look::Accent, self.ready().then_some(Message::Add)),
                small("Подходят серверы с адресом https. Токен выдаёт сайт сервера, хранится он в зашифрованном разделе, и агенты его не видят. Серверы, которые запускаются на самом компьютере через npx, пока не поддерживаются."),
            ];
            page = page.push(form.spacing(12));
        }
        let page = scrollable(page.max_width(820).padding(iced::Padding::ZERO.right(14))).direction(thin());
        container(page).padding(24).center_x(Length::Fill).height(Length::Fill).into()
    }

    fn server<'a>(&'a self, s: &'a Server) -> Element<'a, Message> {
        let words = column![
            text(&s.name).size(BODY).font(paint::bold()).color(paint::text()),
            text(&s.url).size(SMALL).color(paint::muted()).wrapping(text::Wrapping::None),
            text(format!("{}: {}", count(s.tools.len()), s.tools.join(", "))).size(SMALL).color(paint::muted()).wrapping(text::Wrapping::None),
        ];
        let mut line = row![container(words.spacing(4)).width(Length::Fill).clip(true), Space::new().width(8)].align_y(Alignment::Center).spacing(8);
        if self.removing.as_ref() == Some(&s.id) {
            line = line.push(press(label("Отключить"), Look::Danger, Some(Message::Remove(s.id.clone()))).padding([10, 16]));
            line = line.push(press(label("Нет"), Look::Glass, Some(Message::AskRemove(None))).padding([10, 16]));
        } else {
            line = line.push(press(icon("trash", 18.0, paint::muted()), Look::Row { selected: false }, Some(Message::AskRemove(Some(s.id.clone())))).padding(13));
        }
        card(line).padding([14, 18]).into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_comes_from_the_address() {
        assert_eq!((guess("https://mcp.notion.com/mcp").as_str(), guess(" https://example.com:443/").as_str(), guess("чушь").as_str()), ("notion", "example", ""));
        assert_eq!((count(1).as_str(), count(3).as_str(), count(12).as_str(), count(25).as_str()), ("1 инструмент", "3 инструмента", "12 инструментов", "25 инструментов"));
    }

    #[test]
    fn token_is_forgotten_once_sent() {
        let mut s = Servers { url: "https://a.example.com/".into(), token: "t0k".into(), ..Servers::default() };
        assert!(s.update(Message::Add).is_some());
        assert!(s.token.is_empty() && s.busy);
        s.update(Message::Reply(Err("Сервер не отвечает".into())));
        assert_eq!(s.url, "https://a.example.com/", "адрес остаётся, чтобы его поправить");
    }
}
