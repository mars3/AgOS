//! «Программы»: найти, поставить и удалить программы Linux (ADR 0037).
//!
//! Пакеты берутся из магазина Ubuntu (ADR 0067). Ищет `agos-program`, ему права не нужны. Поставить и удалить просим службу прав тем же путём,
//! что и все программы человека (`/run/agos/mcp.sock`): вопрос появится на экране доверия.
//! Ход установки пишет сам `agos-program`, окно можно закрыть.

use agos_shell::ui::{self, ACCENT, BIG, BODY, LIGHT, Look, MUTED, RED, SMALL, TEXT, icon, label, press, small, title};
use agos_shell::windows;
use iced::widget::{column, container, operation, progress_bar, row, scrollable, text, text_input};
use iced::{Alignment, Color, Element, Length, Padding, Size, Task, border, time, window};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};
use std::time::Duration;

const WINDOW: &str = "agos-programs";
const TOOL: &str = "/usr/sbin/agos-program";
const SOCKET: &str = "/run/agos/mcp.sock";
const STATE: &str = "/run/agos/program";
const LINE: &str = "line";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Has {
    No,
    /// Поставил человек.
    Mine,
    /// Часть AgOS.
    System,
}

#[derive(Clone, Debug, PartialEq)]
struct Program {
    name: String,
    title: String,
    about: String,
    has: Has,
}

/// Строка `agos-program`: имя, версия, байты, состояние, описание, русское название.
fn read(line: &str) -> Option<Program> {
    let [name, _, _, has, about, title] = line.split('\t').collect::<Vec<_>>()[..] else { return None };
    let has = match has {
        "installed" => Has::Mine,
        "system" => Has::System,
        _ => Has::No,
    };
    Some(Program { name: name.into(), title: if title.is_empty() { name } else { title }.into(), about: about.into(), has })
}

/// Что сейчас ставится или чем закончилось.
#[derive(Clone, Debug, Default, PartialEq)]
struct Work {
    what: String,
    names: String,
    percent: f32,
    words: String,
}

impl Work {
    fn read(said: &str) -> Work {
        let mut parts = said.trim_end_matches('\n').split('\t').map(String::from);
        let mut next = || parts.next().unwrap_or_default();
        Work { what: next(), names: next(), percent: next().parse().unwrap_or(0.0), words: next() }
    }

    fn running(&self) -> bool {
        matches!(self.what.as_str(), "add" | "del")
    }
}

type Found = Result<Vec<Program>, String>;

fn call(words: &[&str]) -> Found {
    let tool = std::env::var("AGOS_PROGRAM").unwrap_or_else(|_| TOOL.into());
    let out = Command::new(tool).args(words).stdin(Stdio::null()).output().map_err(|e| format!("Поиск не запустился: {e}"))?;
    let said = String::from_utf8_lossy(&out.stdout);
    if out.status.success() { Ok(said.lines().filter_map(read).collect()) } else { Err(said.trim().into()) }
}

/// Просьба службе прав. Ответ приходит после решения человека.
fn ask(tool: &str, name: &str) -> Result<String, String> {
    let odd = |e: std::io::Error| format!("Служба прав не отвечает: {e}");
    let s = UnixStream::connect(std::env::var("AGOS_MCP").unwrap_or_else(|_| SOCKET.into())).map_err(odd)?;
    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/clientInfo": {"name": "Программы", "version": env!("CARGO_PKG_VERSION")}});
    let line = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": {"name": name}, "_meta": meta}});
    (&s).write_all(format!("{line}\n").as_bytes()).map_err(odd)?;
    let mut said = String::new();
    BufReader::new((&s).take(256 * 1024)).read_line(&mut said).map_err(odd)?;
    let said: Value = serde_json::from_str(&said).map_err(|_| "Служба прав ответила непонятно")?;
    let words = said["result"]["content"][0]["text"].as_str().unwrap_or("Служба прав этого пока не умеет").trim().to_string();
    if said["result"]["isError"] == false { Ok(words) } else { Err(words) }
}

fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<T> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || tx.send(work()));
    Task::perform(async move { rx.await.expect("фоновая работа не падает") }, |t| t)
}

#[derive(Default)]
struct App {
    line: String,
    /// Номер поиска: опоздавший ответ на прошлые буквы не нужен.
    search: usize,
    found: Option<Vec<Program>>,
    mine: Vec<Program>,
    popular: Vec<Program>,
    searching: bool,
    trouble: Option<String>,
    /// Ждёт ответа человека на экране доверия.
    asking: Option<String>,
    work: Work,
    redraw: bool,
}

#[derive(Clone, Debug)]
enum Message {
    Line(String),
    /// Человек перестал печатать.
    Pause(usize),
    Find,
    Found(usize, Found),
    Mine(Found),
    Popular(Found),
    Do(&'static str, String),
    Answered(Result<String, String>),
    Tick,
    Work(Work),
}

fn own() -> Task<Message> {
    blocking(|| call(&["list"])).map(Message::Mine)
}

impl App {
    fn new() -> (App, Task<Message>) {
        let start = Task::batch([own(), blocking(|| call(&["popular"])).map(Message::Popular), operation::focus(LINE)]);
        (App { searching: true, ..App::default() }, start)
    }

    fn find(&mut self) -> Task<Message> {
        self.search += 1;
        let (words, number) = (self.line.trim().to_string(), self.search);
        if words.is_empty() {
            (self.found, self.trouble, self.searching) = (None, None, false);
            return Task::none();
        }
        self.searching = true;
        blocking(move || call(&["find", &words])).map(move |f| Message::Found(number, f))
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // iced пропускает надписи, добавленные в середину. Подробнее в main.rs экрана.
        if !matches!(message, Message::Line(_) | Message::Tick | Message::Pause(_)) {
            self.redraw = !self.redraw;
        }
        match message {
            Message::Line(line) => {
                self.line = line;
                self.search += 1;
                let number = self.search;
                return blocking(move || {
                    std::thread::sleep(Duration::from_millis(400));
                    number
                })
                .map(Message::Pause);
            }
            Message::Pause(number) if number == self.search => return self.find(),
            Message::Pause(_) => {}
            Message::Find => return self.find(),
            Message::Found(number, found) if number == self.search => {
                self.searching = false;
                match found {
                    Ok(f) => (self.found, self.trouble) = (Some(f), None),
                    Err(e) => (self.found, self.trouble) = (Some(vec![]), Some(e)),
                }
            }
            Message::Found(..) => {}
            Message::Mine(Ok(mine)) => self.mine = mine,
            Message::Popular(Ok(popular)) => (self.popular, self.searching) = (popular, false),
            Message::Mine(Err(e)) | Message::Popular(Err(e)) => (self.trouble, self.searching) = (Some(e), false),
            Message::Do(tool, name) => {
                (self.asking, self.trouble) = (Some(name.clone()), None);
                return blocking(move || ask(tool, &name)).map(Message::Answered);
            }
            Message::Answered(said) => {
                self.asking = None;
                self.trouble = said.err();
                return self.relist();
            }
            Message::Tick => return blocking(|| Work::read(&std::fs::read_to_string(std::env::var("AGOS_STATE").unwrap_or_else(|_| STATE.into())).unwrap_or_default())).map(Message::Work),
            Message::Work(work) => {
                let ended = self.work.running() && !work.running();
                self.work = work;
                if ended {
                    return self.relist();
                }
            }
        }
        Task::none()
    }

    /// После установки и удаления меняются все списки.
    fn relist(&mut self) -> Task<Message> {
        let again = if self.line.trim().is_empty() { Task::none() } else { self.find() };
        Task::batch([own(), blocking(|| call(&["popular"])).map(Message::Popular), again])
    }

    fn view(&self) -> Element<'_, Message> {
        let field = text_input("Название или что нужно делать: калькулятор, монтаж видео", &self.line)
            .id(LINE)
            .on_input(Message::Line)
            .on_submit(Message::Find)
            .padding([12, 16])
            .size(BODY)
            .style(ui::input_style);
        let mut page = column![text("Программы").size(BIG).font(LIGHT).color(TEXT), field].spacing(16);
        if let Some(card) = self.progress() {
            page = page.push(card);
        }
        if let Some(why) = &self.trouble {
            page = page.push(text(why).size(BODY).color(RED));
        }
        let mut lists = column![].spacing(16);
        match &self.found {
            Some(found) if found.is_empty() && self.trouble.is_none() => lists = lists.push(small("Ничего не нашлось. Попробуйте название программы по-английски")),
            Some(found) => lists = lists.push(self.list(found)),
            None => {
                if !self.mine.is_empty() {
                    lists = lists.push(title("Вы поставили")).push(self.list(&self.mine));
                }
                let new: Vec<_> = self.popular.iter().filter(|p| p.has == Has::No).collect();
                if !new.is_empty() {
                    lists = lists.push(title("Что можно поставить")).push(self.list(new));
                }
            }
        }
        if self.searching {
            lists = lists.push(small("Ищу"));
        }
        lists = lists.push(small("Программы скачиваются из Ubuntu. Если программа со своим окном, её значок появится среди остальных. В первый раз Ubuntu занимает около 500 МБ."));
        let inside = column![page, scrollable(lists.width(Length::Fill).padding(Padding::ZERO.right(14))).direction(ui::thin()).height(Length::Fill)].spacing(20).max_width(820);
        let under = Color { a: if self.redraw { 0.002 } else { 0.001 }, ..Color::BLACK };
        container(inside).padding(24).center_x(Length::Fill).height(Length::Fill).style(move |_| container::background(under)).into()
    }

    fn progress(&self) -> Option<Element<'_, Message>> {
        let words = match self.work.what.as_str() {
            "add" => format!("Ставлю {}", self.work.names),
            "del" => format!("Удаляю {}", self.work.names),
            "failed" if self.asking.is_none() && self.trouble.is_none() => return Some(text(&self.work.words).size(BODY).color(RED).into()),
            _ => return None,
        };
        let bar = progress_bar(0.0..=100.0, self.work.percent).girth(6).length(Length::Fill).style(|_| progress_bar::Style {
            background: Color { a: 0.12, ..Color::WHITE }.into(),
            bar: ACCENT.into(),
            border: border::rounded(3),
        });
        // Долгий первый шаг объясняется словами самой установки.
        let note = if self.work.words.is_empty() { "Окно можно закрыть, установка продолжится" } else { &self.work.words };
        Some(framed(column![text(words).size(BODY).font(ui::MEDIUM).color(TEXT), bar, small(note)].spacing(10).into()))
    }

    fn list<'a>(&'a self, all: impl IntoIterator<Item = &'a Program>) -> Element<'a, Message> {
        column(all.into_iter().map(|p| self.program(p))).spacing(8).into()
    }

    fn program<'a>(&'a self, p: &'a Program) -> Element<'a, Message> {
        let mut name = row![text(&p.title).size(BODY).font(ui::MEDIUM).color(TEXT)].spacing(8).align_y(Alignment::Center);
        if p.title != p.name {
            name = name.push(small(&p.name));
        }
        let words = column![name, small(&p.about)].spacing(2);
        let busy = self.asking.is_some() || self.work.running();
        let state = |s: &'a str| text(s).size(SMALL).color(MUTED).into();
        let right: Element<_> = match p.has {
            _ if self.asking.as_deref() == Some(&p.name) => text("Ждёт вашего разрешения").size(SMALL).color(ACCENT).into(),
            Has::System => state("Есть в AgOS"),
            Has::Mine => press(row![icon("trash", 18.0, MUTED), label("Удалить")].spacing(8), Look::Glass, (!busy).then(|| Message::Do("remove_program", p.name.clone()))).padding([10, 16]).into(),
            Has::No => press(label("Поставить"), Look::Glass, (!busy).then(|| Message::Do("install_program", p.name.clone()))).padding([10, 16]).into(),
        };
        framed(row![container(words).width(Length::Fill), right].spacing(12).align_y(Alignment::Center).into())
    }
}

fn framed<'a>(inside: Element<'a, Message>) -> Element<'a, Message> {
    container(inside)
        .padding(16)
        .width(Length::Fill)
        .style(|_| container::Style { background: Some(Color { a: 0.05, ..Color::WHITE }.into()), border: border::rounded(14).width(1).color(ui::EDGE), ..container::Style::default() })
        .into()
}

fn main() -> iced::Result {
    if windows::raise(WINDOW) {
        return Ok(());
    }
    let platform = window::settings::PlatformSpecific { application_id: WINDOW.into(), ..Default::default() };
    let app = iced::application(App::new, App::update, App::view)
        .subscription(|_: &App| time::every(Duration::from_millis(700)).map(|_| Message::Tick))
        .title("Программы")
        .theme(|_: &App| ui::theme())
        .default_font(ui::REGULAR)
        .window(window::Settings { size: Size::new(1280.0, 756.0), maximized: true, decorations: false, platform_specific: platform, ..window::Settings::default() });
    ui::FONTS.into_iter().fold(app, |app, font| app.font(font)).run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_of_the_tool() {
        let p = read("gimp\t3.2.4-r2\t65356789\tinstalled\tРисование\tGIMP").unwrap();
        assert_eq!((p.name.as_str(), p.title.as_str(), p.has), ("gimp", "GIMP", Has::Mine));
        assert_eq!(read("musl\t1\t2\tsystem\tthe C library\t").unwrap().title, "musl");
        assert_eq!(read("Проверьте интернет"), None);
    }

    #[test]
    fn progress_of_the_tool() {
        let w = Work::read("add\tgimp\t45\t\n");
        assert!(w.running() && w.percent == 45.0);
        assert_eq!(Work::read("failed\tgimp\t0\tНе хватает места\n").words, "Не хватает места");
        assert!(!Work::read("").running());
    }
}
