//! «Агенты»: подключить внешние ИИ и спросить сразу нескольких (ADR 0027).
//! Ответы стоят рядом. Идея одного вопроса многим взята у ChatALL, код свой.

mod connect;
mod servers;
mod talk;

use agos_shell::ui::{self, ACCENT, BIG, BODY, LIGHT, Look, MUTED, RED, SMALL, TEXT, card, divider, icon, label, press, small, title};
use connect::Connect;
use servers::Servers;
use iced::widget::{Space, checkbox, column, container, operation, row, scrollable, text, text_input};
use iced::{Alignment, Color, Element, Length, Size, Task, border, window};
use std::collections::BTreeSet;
use std::path::PathBuf;
use talk::cloud::{Agent, Ask, MAX_AGENTS, Reply};
use talk::{Bot, OWN, Piece, Round};

const LINE: &str = "line";
const PAGE: &str = "page";

struct App {
    agents: Vec<Agent>,
    /// Почему список агентов не загрузился.
    trouble: Option<String>,
    /// Кого спрашивать.
    chosen: BTreeSet<String>,
    /// Нажато «Отключить», ждём второго нажатия.
    removing: Option<String>,
    line: String,
    rounds: Vec<Round>,
    /// Номер разговора: опоздавшие слова прошлого не попадут в новый.
    talk: usize,
    connect: Option<Connect>,
    servers: Option<Servers>,
    redraw: bool,
}

#[derive(Clone, Debug)]
enum Message {
    Agents(Result<Reply, String>),
    Choose(String, bool),
    AskRemove(Option<String>),
    Remove(String),
    Line(String),
    Send,
    Heard { talk: usize, round: usize, answer: usize, piece: Piece },
    Stop,
    New,
    Copy(String),
    Best(usize, usize),
    Hide(usize, usize),
    ShowAll(usize),
    Connect,
    Connecting(connect::Message),
    Servers,
    Serving(servers::Message),
}

/// Долгая работа идёт в отдельном потоке: окно не замирает.
fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> Task<T> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || tx.send(work()));
    Task::perform(async move { rx.await.expect("фоновая работа не падает") }, |t| t)
}

fn manage(ask: Ask) -> Task<Result<Reply, String>> {
    blocking(move || talk::manage(&ask))
}

/// Здесь помнится только то, кого человек отметил. Разговоры живут, пока окно открыто.
fn memory() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/agos/agents"))
}

fn remember(chosen: &BTreeSet<String>) {
    if let Some(path) = memory() {
        let _ = std::fs::create_dir_all(path.parent().expect("папка есть"));
        let _ = std::fs::write(path, chosen.iter().map(String::as_str).collect::<Vec<_>>().join("\n"));
    }
}

fn recall() -> BTreeSet<String> {
    let text = memory().and_then(|p| std::fs::read_to_string(p).ok());
    text.map_or_else(|| BTreeSet::from([OWN.into()]), |t| t.lines().map(Into::into).collect())
}

fn columns(answers: usize) -> usize {
    answers.clamp(1, 3)
}

impl App {
    fn new() -> (App, Task<Message>) {
        let app = App {
            agents: vec![],
            trouble: None,
            chosen: recall(),
            removing: None,
            line: String::new(),
            rounds: vec![],
            talk: 0,
            connect: None,
            servers: None,
            redraw: false,
        };
        (app, Task::batch([manage(Ask::Agents).map(Message::Agents), operation::focus(LINE)]))
    }

    fn bots(&self) -> Vec<Bot> {
        std::iter::once(Bot::own()).chain(self.agents.iter().map(Into::into)).collect()
    }

    fn asked(&self) -> Vec<Bot> {
        self.bots().into_iter().filter(|b| self.chosen.contains(&b.id)).collect()
    }

    fn running(&self) -> bool {
        self.rounds.last().is_some_and(|r| r.answers.iter().any(|a| a.running()))
    }

    fn ready(&self) -> bool {
        let long = self.line.trim().chars().count();
        !self.running() && (1..=talk::MAX_QUESTION).contains(&long) && !self.asked().is_empty()
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // iced пропускает надписи, добавленные в середину. Подробнее в main.rs экрана.
        if !matches!(message, Message::Line(_) | Message::Heard { piece: Piece::Text(_), .. }) {
            self.redraw = !self.redraw;
        }
        match message {
            Message::Agents(Ok(Reply::Agents(all))) => {
                // Только что подключённого сразу и спрашиваем.
                if self.connect.take().is_some() {
                    let new = all.iter().filter(|a| !self.agents.iter().any(|b| b.id == a.id));
                    self.chosen.extend(new.map(|a| a.id.clone()));
                }
                self.chosen.retain(|id| id == OWN || all.iter().any(|a| a.id == *id));
                remember(&self.chosen);
                (self.agents, self.trouble) = (all, None);
                return operation::focus(LINE);
            }
            Message::Agents(Ok(_)) => {}
            Message::Agents(Err(why)) => self.trouble = Some(why),
            Message::Choose(id, on) => {
                if on { self.chosen.insert(id) } else { self.chosen.remove(&id) };
                remember(&self.chosen);
            }
            Message::AskRemove(id) => self.removing = id,
            Message::Remove(id) => {
                self.removing = None;
                return manage(Ask::Remove { id }).map(Message::Agents);
            }
            Message::Line(line) => self.line = line,
            Message::Send => {
                if !self.ready() {
                    return Task::none();
                }
                let question = std::mem::take(&mut self.line).trim().to_string();
                let (round, tasks) = talk::ask(&self.rounds, &question, self.asked());
                self.rounds.push(round);
                let (talk, round) = (self.talk, self.rounds.len() - 1);
                let hear = tasks.into_iter().map(|t| t.map(move |(answer, piece)| Message::Heard { talk, round, answer, piece }));
                return Task::batch(hear.chain([operation::snap_to_end(PAGE)]));
            }
            Message::Heard { talk, round, answer, piece } => {
                if let Some(a) = self.rounds.get_mut(round).filter(|_| talk == self.talk).and_then(|r| r.answers.get_mut(answer)) {
                    a.hear(piece);
                }
            }
            Message::Stop => self.rounds.iter_mut().flat_map(|r| &mut r.answers).for_each(|a| a.stop()),
            Message::New => {
                self.rounds.clear();
                self.talk += 1;
                return operation::focus(LINE);
            }
            Message::Copy(text) => return iced::clipboard::write(text),
            Message::Best(round, answer) => {
                let a = &mut self.rounds[round].answers[answer];
                a.best = !a.best;
            }
            Message::Hide(round, answer) => self.rounds[round].answers[answer].hidden = true,
            Message::ShowAll(round) => self.rounds[round].answers.iter_mut().for_each(|a| a.hidden = false),
            Message::Connect => (self.connect, self.servers) = (Some(Connect::default()), None),
            Message::Servers => {
                let (page, task) = Servers::new();
                (self.servers, self.connect) = (Some(page), None);
                return task.map(Message::Serving);
            }
            Message::Serving(m) => {
                let Some(s) = &mut self.servers else { return Task::none() };
                return match s.update(m) {
                    Some(task) => task.map(Message::Serving),
                    None => {
                        self.servers = None;
                        operation::focus(LINE)
                    }
                };
            }
            Message::Connecting(m) => {
                let Some(c) = &mut self.connect else { return Task::none() };
                return match c.update(m, &self.agents) {
                    connect::Next::Stay(task) => task.map(Message::Connecting),
                    connect::Next::Added(agents) => self.update(Message::Agents(Ok(Reply::Agents(agents)))),
                    connect::Next::Close => {
                        self.connect = None;
                        operation::focus(LINE)
                    }
                };
            }
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let main: Element<_> = match (&self.connect, &self.servers) {
            (Some(c), _) => c.view(&self.agents).map(Message::Connecting),
            (_, Some(s)) => s.view().map(Message::Serving),
            _ => column![self.page(), self.input()].into(),
        };
        // Незаметная смена фона и есть просьба перерисовать окно целиком.
        let under = Color { b: if self.redraw { ui::BG.b } else { ui::BG.b + 0.004 }, ..ui::BG };
        container(row![self.side(), main]).width(Length::Fill).height(Length::Fill).style(move |_| container::background(under)).into()
    }

    fn side(&self) -> Element<'_, Message> {
        let mut list = column![container(title("Кого спросить")).padding([8, 4])].spacing(4);
        for bot in self.bots() {
            list = list.push(self.bot(bot));
        }
        if let Some(why) = &self.trouble {
            list = list.push(container(text(why).size(SMALL).color(RED)).padding(8));
        }
        let more = self.connect.is_none() && self.trouble.is_none() && self.agents.len() < MAX_AGENTS;
        let add = row![icon("plus", 20.0, TEXT), label("Подключить ИИ")].spacing(10).align_y(Alignment::Center);
        let tools = row![icon("cable", 20.0, TEXT), label("Серверы MCP")].spacing(10).align_y(Alignment::Center);
        let fresh = row![icon("reload", 20.0, TEXT), label("Новый разговор")].spacing(10).align_y(Alignment::Center);
        let side = column![
            scrollable(list).height(Length::Fill),
            press(add, Look::Glass, more.then_some(Message::Connect)).width(Length::Fill),
            press(tools, Look::Glass, (self.servers.is_none() && self.trouble.is_none()).then_some(Message::Servers)).width(Length::Fill),
            press(fresh, Look::Glass, (!self.rounds.is_empty()).then_some(Message::New)).width(Length::Fill),
        ];
        container(side.spacing(10))
            .padding(14)
            .width(292)
            .height(Length::Fill)
            .style(|_| container::Style { background: Some(ui::BAR.into()), border: border::width(1).color(ui::EDGE), ..container::Style::default() })
            .into()
    }

    fn bot(&self, bot: Bot) -> Element<'_, Message> {
        if self.removing.as_ref() == Some(&bot.id) {
            let sure = column![
                text(format!("Отключить «{}»?", bot.name)).size(BODY).font(ui::MEDIUM),
                row![
                    press(label("Отключить"), Look::Danger, Some(Message::Remove(bot.id))).padding([10, 16]),
                    press(label("Нет"), Look::Glass, Some(Message::AskRemove(None))).padding([10, 16]),
                ]
                .spacing(8),
            ];
            return container(sure.spacing(10)).padding(12).into();
        }
        let on = self.chosen.contains(&bot.id);
        let mark = checkbox(on).size(20).style(mark);
        let (id, own) = (bot.id.clone(), bot.is_own());
        let words = column![text(bot.name).size(BODY).font(ui::MEDIUM).color(TEXT), text(bot.note).size(SMALL).color(MUTED).wrapping(text::Wrapping::None)].spacing(2);
        let choose = press(row![mark, container(words).width(Length::Fill).clip(true)].spacing(12).align_y(Alignment::Center), Look::Row { selected: on }, Some(Message::Choose(bot.id, !on)))
            .width(Length::Fill);
        let mut line = row![choose].align_y(Alignment::Center);
        if !own {
            line = line.push(tool("trash", MUTED, Message::AskRemove(Some(id))));
        }
        line.into()
    }

    fn page(&self) -> Element<'_, Message> {
        if self.rounds.is_empty() {
            let hint = if self.agents.is_empty() {
                "Подключите ChatGPT, Claude, Gemini или другой ИИ. Потом один вопрос уйдёт сразу всем, кого вы отметили слева."
            } else {
                "Отметьте слева, кого спросить. Ответы появятся рядом, их можно сравнить."
            };
            let words = column![text("Один вопрос, несколько ответов").size(BIG).font(LIGHT).color(TEXT), text(hint).size(BODY).color(MUTED).center()];
            return container(words.spacing(14).align_x(Alignment::Center).max_width(520)).center(Length::Fill).into();
        }
        let rounds = self.rounds.iter().enumerate().map(|(i, r)| self.round(i, r));
        let page = column(rounds).spacing(34).padding(24);
        scrollable(page).id(PAGE).direction(thin()).width(Length::Fill).height(Length::Fill).anchor_bottom().into()
    }

    fn round<'a>(&'a self, i: usize, round: &'a Round) -> Element<'a, Message> {
        let shown: Vec<_> = round.answers.iter().enumerate().filter(|(_, a)| !a.hidden).collect();
        let mut head = row![container(text(&round.question).size(BODY).font(ui::BOLD).color(TEXT)).width(Length::Fill)].spacing(12).align_y(Alignment::Center);
        let hidden = round.answers.len() - shown.len();
        if hidden > 0 {
            head = head.push(press(text(format!("Показать скрытые: {hidden}")).size(SMALL), Look::Glass, Some(Message::ShowAll(i))).padding([10, 16]));
        }
        let wide = columns(shown.len());
        let mut all = column![head].spacing(14);
        for line in shown.chunks(wide) {
            let mut cells = row(line.iter().map(|(j, a)| answer(i, *j, a))).spacing(14);
            // Последний ряд не растягивается: столбцы остаются ровными.
            for _ in line.len()..wide {
                cells = cells.push(Space::new().width(Length::Fill));
            }
            all = all.push(cells);
        }
        all.into()
    }

    fn input(&self) -> Element<'_, Message> {
        let field = text_input("Спросите", &self.line)
            .id(LINE)
            .on_input(Message::Line)
            .on_submit(Message::Send)
            .padding([14, 16])
            .size(BODY)
            .font(ui::REGULAR)
            .style(ui::input_style);
        let button = if self.running() { press(label("Стоп"), Look::Glass, Some(Message::Stop)) } else { press(label("Спросить"), Look::Accent, self.ready().then_some(Message::Send)) };
        let asked = self.asked();
        let out: Vec<_> = asked.iter().filter(|b| !b.is_own()).map(|b| b.name.as_str()).collect();
        let note = if self.line.trim().chars().count() > talk::MAX_QUESTION {
            text(format!("Вопрос слишком длинный, предел {} знаков", talk::MAX_QUESTION)).color(RED)
        } else if asked.is_empty() {
            text("Отметьте слева, кого спросить").color(ACCENT)
        } else if out.is_empty() {
            text("Вопрос не покинет этот компьютер").color(MUTED)
        } else {
            let more = if asked.len() == 1 { ". Может попросить о действии или команде, решать вам" } else { "" };
            text(format!("Вопрос и прошлые ответы уйдут в интернет: {}{more}", out.join(", "))).color(MUTED)
        };
        let input = column![row![field, button].spacing(12).align_y(Alignment::Center), note.size(SMALL)].spacing(8);
        column![divider(), container(input).padding([14, 24])].into()
    }
}

fn answer<'a>(i: usize, j: usize, a: &'a talk::Answer) -> Element<'a, Message> {
    let star = if a.best { ACCENT } else { MUTED };
    let state = if a.running() { "отвечает" } else if a.best { "лучший" } else { "" };
    let mut head = row![container(title(&a.bot.name)).clip(true), Space::new().width(Length::Fill), text(state).size(SMALL).color(ACCENT)].spacing(4).align_y(Alignment::Center);
    let all = a.said.all();
    if !a.running() {
        head = head.push(tool("star", star, Message::Best(i, j)));
        if !all.is_empty() {
            head = head.push(tool("copy", MUTED, Message::Copy(all)));
        }
    }
    head = head.push(tool("close", MUTED, Message::Hide(i, j)));
    let mut words = column![].spacing(10);
    for (ours, part) in a.said.parts.iter().filter(|(_, t)| !t.trim().is_empty()) {
        // Слова самой AgOS отличаются цветом: агент не может выдать за них свои.
        words = words.push(text(part.trim()).size(BODY).color(if *ours { ACCENT } else { TEXT }));
    }
    if let Some(why) = &a.said.error {
        words = words.push(text(why).size(SMALL).color(RED));
    } else if a.said.parts.is_empty() {
        words = words.push(small(if a.running() { "Думает…" } else { "Пустой ответ" }));
    }
    let best = a.best;
    let card = card(column![head, words].spacing(12)).padding([14, 18]);
    let card = if best {
        card.style(|_| container::Style { background: Some(Color { a: 0.1, ..Color::WHITE }.into()), border: border::rounded(24).width(1.5).color(ACCENT), ..container::Style::default() })
    } else {
        card
    };
    card.into()
}

/// Кнопка-значок.
fn tool<'a>(name: &str, color: Color, message: Message) -> Element<'a, Message> {
    press(icon(name, 18.0, color), Look::Row { selected: false }, Some(message)).padding(13).into()
}

fn mark(_: &iced::Theme, status: checkbox::Status) -> checkbox::Style {
    let on = matches!(status, checkbox::Status::Active { is_checked: true } | checkbox::Status::Hovered { is_checked: true } | checkbox::Status::Disabled { is_checked: true });
    checkbox::Style {
        background: if on { ACCENT } else { Color::TRANSPARENT }.into(),
        icon_color: ui::BG,
        border: border::rounded(6).width(1.5).color(if on { ACCENT } else { MUTED }),
        text_color: None,
    }
}

fn thin() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(6).scroller_width(6))
}

fn main() -> iced::Result {
    let platform = window::settings::PlatformSpecific { application_id: "agos-agents".into(), ..Default::default() };
    let app = iced::application(App::new, App::update, App::view)
        .title("Агенты")
        .theme(|_: &App| ui::theme())
        .default_font(ui::REGULAR)
        .window(window::Settings { size: Size::new(1280.0, 756.0), maximized: true, decorations: false, platform_specific: platform, ..window::Settings::default() });
    ui::FONTS.into_iter().fold(app, |app, font| app.font(font)).run()
}
