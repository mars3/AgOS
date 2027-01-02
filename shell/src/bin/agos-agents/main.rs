//! «Агенты»: подключить внешние ИИ и спросить сразу нескольких (ADR 0027).
//! Сюда же ведут панель на полосе и сочетания клавиш (ADR 0030): `agos-agents ask main`, `crash`, `game`, `rules`, `model`.
//! Ответы стоят рядом. Идея одного вопроса многим взята у ChatALL, код свой.

mod connect;
mod local;
mod rules;
mod servers;
mod talk;

use agos_shell::agents::{self, Show};
use agos_shell::code::{self, Account};
use agos_shell::windows;
use agos_shell::ui::{self, BIG, BODY, Look, SMALL, card, divider, icon, label, press, small, title};
use agos_shell::ui::paint;
use connect::Connect;
use local::Local;
use rules::Rules;
use servers::Servers;
use iced::widget::{Space, checkbox, column, container, operation, row, scrollable, text, text_input};
use iced::{Alignment, Color, Element, Length, Size, Subscription, Task, border, time, window};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::Duration;
use talk::cloud::{Agent, Ask, Reply};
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
    rules: Option<Rules>,
    local: Option<Local>,
    /// Аккаунты Claude Code и Codex.
    accounts: Vec<Account>,
    /// Кого зовёт сочетание клавиш.
    main: String,
    /// Сведения о сбое: уйдут вместе с вопросом, человек их видит.
    attached: Option<String>,
    /// Просьба пришла раньше списка агентов.
    wanted: Option<Show>,
    redraw: bool,
}

#[derive(Clone, Debug)]
enum Message {
    Agents(Result<Reply, String>),
    Choose(String, bool),
    AskRemove(Option<String>),
    Remove(String),
    Look,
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
    Rules,
    Ruling(rules::Message),
    Local,
    Choosing(local::Message),
    Main(String),
    Open(Account),
    RemoveAccount(Account),
    Show(Show),
    Detach,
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
    fn new(show: Show) -> (App, Task<Message>) {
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
            rules: None,
            local: None,
            accounts: code::accounts(),
            main: agents::main_agent(&[]),
            attached: None,
            wanted: Some(show),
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
            Message::Look => {
                paint::refresh();
            }
            Message::Agents(Ok(Reply::Agents(all))) => {
                // Только что подключённого сразу и спрашиваем.
                if self.connect.take().is_some() {
                    let new = all.iter().filter(|a| !self.agents.iter().any(|b| b.id == a.id));
                    self.chosen.extend(new.map(|a| a.id.clone()));
                }
                self.chosen.retain(|id| id == OWN || all.iter().any(|a| a.id == *id));
                remember(&self.chosen);
                (self.main, self.agents, self.trouble) = (agents::main_agent(&all), all, None);
                if let Some(show) = self.wanted.take() {
                    return self.show(show);
                }
                return operation::focus(LINE);
            }
            Message::Agents(Ok(_)) => {}
            Message::Agents(Err(why)) => {
                self.trouble = Some(why);
                // Правилам, своей модели и входу по подписке служба внешних ИИ не нужна.
                if let Some(show) = self.wanted.take_if(|s| matches!(s, Show::Rules | Show::Model | Show::Connect)) {
                    return self.show(show);
                }
            }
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
                let mut question = std::mem::take(&mut self.line).trim().to_string();
                if let Some(facts) = self.attached.take() {
                    question = format!("{question}\n\n{facts}");
                }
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
            Message::Connect => {
                self.close_pages();
                self.connect = Some(Connect::default());
            }
            Message::Servers => {
                let (page, task) = Servers::new();
                self.close_pages();
                self.servers = Some(page);
                return task.map(Message::Serving);
            }
            Message::Rules => {
                self.close_pages();
                self.rules = Some(Rules::new());
            }
            Message::Local => {
                let (page, task) = Local::new();
                self.close_pages();
                self.local = Some(page);
                return task.map(Message::Choosing);
            }
            Message::Choosing(m) => {
                let Some(l) = &mut self.local else { return Task::none() };
                return match l.update(m) {
                    Some(task) => task.map(Message::Choosing),
                    None => {
                        self.local = None;
                        operation::focus(LINE)
                    }
                };
            }
            Message::Ruling(m) => {
                if self.rules.as_mut().is_some_and(|r| !r.update(m)) {
                    self.rules = None;
                    return operation::focus(LINE);
                }
            }
            Message::Main(id) => {
                if let Err(e) = agents::rules::set_main_agent(&id) {
                    self.trouble = Some(format!("Не записалось: {e}"));
                }
                self.main = agents::main_agent(&self.agents);
            }
            Message::Open(a) => a.open(code::Task::Talk),
            Message::RemoveAccount(a) => {
                self.removing = None;
                if let Err(e) = a.remove() {
                    self.trouble = Some(format!("Аккаунт не удалился: {e}"));
                }
                self.accounts = code::accounts();
                self.main = agents::main_agent(&self.agents);
            }
            Message::Show(show) => {
                self.accounts = code::accounts();
                // Список мог измениться, а мог ещё и не прийти.
                self.wanted = Some(show);
                return manage(Ask::Agents).map(Message::Agents);
            }
            Message::Detach => self.attached = None,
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
                    connect::Next::Account(a, new) => {
                        a.open(if new { code::Task::New } else { code::Task::Talk });
                        (self.connect, self.accounts) = (None, code::accounts());
                        self.main = agents::main_agent(&self.agents);
                        Task::none()
                    }
                    connect::Next::Close => {
                        self.connect = None;
                        operation::focus(LINE)
                    }
                };
            }
        }
        Task::none()
    }

    fn close_pages(&mut self) {
        (self.connect, self.servers, self.rules, self.local) = (None, None, None, None);
    }

    /// Просьба снаружи: полоса, клавиши, вторая копия программы.
    fn show(&mut self, show: Show) -> Task<Message> {
        if show == Show::Window {
            return operation::focus(LINE);
        }
        // Человек ничего главным не назначал, а внешний агент есть только в своём окне.
        if self.agents.is_empty()
            && let Some(a) = agents::account(&self.main)
            && !matches!(show, Show::Connect | Show::Rules | Show::Model)
        {
            a.open(show.task());
            return Task::none();
        }
        self.close_pages();
        let id = match &show {
            Show::Connect => return self.update(Message::Connect),
            Show::Rules => return self.update(Message::Rules),
            Show::Model => return self.update(Message::Local),
            // Маленькой модели компьютера это не по силам.
            Show::Crash(_) | Show::Game if self.agents.is_empty() => return self.update(Message::Connect),
            _ if agents::account(&self.main).is_some() => self.agents[0].id.clone(),
            Show::Crash(_) | Show::Game if self.main == OWN => self.agents[0].id.clone(),
            Show::Ask(id) if self.bots().iter().any(|b| b.id == *id) => id.clone(),
            _ => self.main.clone(),
        };
        self.chosen = BTreeSet::from([id]);
        remember(&self.chosen);
        match show {
            Show::Crash(id) => {
                if let Some(c) = agents::crash(&id) {
                    (self.line, self.attached) = (format!("Почему упала программа {}?", c.program), Some(c.question()));
                }
            }
            Show::Game => (self.line, self.attached) = ("Сделай игру: ".into(), None),
            _ => {}
        }
        Task::batch([operation::focus(LINE), operation::move_cursor_to_end(LINE)])
    }

    fn view(&self) -> Element<'_, Message> {
        let main: Element<_> = match (&self.connect, &self.servers, &self.rules, &self.local) {
            (Some(c), ..) => c.view(&self.agents).map(Message::Connecting),
            (_, Some(s), ..) => s.view().map(Message::Serving),
            (_, _, Some(r), _) => r.view().map(Message::Ruling),
            (.., Some(l)) => l.view().map(Message::Choosing),
            _ => column![self.page(), self.input()].into(),
        };
        // Незаметная смена фона и есть просьба перерисовать окно целиком.
        let under = Color { b: if self.redraw { paint::bg().b } else { paint::bg().b + 0.004 }, ..paint::bg() };
        container(row![self.side(), main]).width(Length::Fill).height(Length::Fill).style(move |_| container::background(under)).into()
    }

    fn side(&self) -> Element<'_, Message> {
        let mut list = column![container(title("Кого спросить")).padding([8, 4])].spacing(4);
        for bot in self.bots() {
            list = list.push(self.bot(bot));
        }
        if !self.accounts.is_empty() {
            list = list.push(container(small("В своём окне")).padding(iced::Padding::from([4, 4]).top(14)));
        }
        for a in &self.accounts {
            list = list.push(self.account(a));
        }
        if let Some(why) = &self.trouble {
            list = list.push(container(text(why).size(SMALL).color(paint::red())).padding(8));
        }
        let more = self.connect.is_none();
        // Пока никто не подключён, это главная кнопка.
        let first = self.agents.is_empty() && self.accounts.is_empty();
        let add = row![icon("plus", 20.0, if first { paint::bg() } else { paint::text() }), label("Подключить ИИ")].spacing(10).align_y(Alignment::Center);
        let tools = row![icon("cable", 20.0, paint::text()), label("Серверы MCP")].spacing(10).align_y(Alignment::Center);
        let shared = row![icon("document", 20.0, paint::text()), label("Правила и навыки")].spacing(10).align_y(Alignment::Center);
        let model = row![icon("download", 20.0, paint::text()), label("Локальная модель")].spacing(10).align_y(Alignment::Center);
        let fresh = row![icon("reload", 20.0, paint::text()), label("Новый разговор")].spacing(10).align_y(Alignment::Center);
        let side = column![
            scrollable(container(list).padding(iced::Padding::ZERO.right(12))).direction(thin()).height(Length::Fill),
            press(add, if first { Look::Accent } else { Look::Glass }, more.then_some(Message::Connect)).width(Length::Fill),
            press(tools, Look::Glass, (self.servers.is_none() && self.trouble.is_none()).then_some(Message::Servers)).width(Length::Fill),
            press(shared, Look::Glass, self.rules.is_none().then_some(Message::Rules)).width(Length::Fill),
            press(model, Look::Glass, self.local.is_none().then_some(Message::Local)).width(Length::Fill),
            press(fresh, Look::Glass, (!self.rounds.is_empty()).then_some(Message::New)).width(Length::Fill),
        ];
        container(side.spacing(10))
            .padding(14)
            .width(312)
            .height(Length::Fill)
            .style(|_| container::Style { background: Some(paint::bar().into()), border: border::width(1).color(paint::edge()), ..container::Style::default() })
            .into()
    }

    fn bot(&self, bot: Bot) -> Element<'_, Message> {
        if self.removing.as_ref() == Some(&bot.id) {
            let sure = column![
                text(format!("Отключить «{}»?", bot.name)).size(BODY).font(paint::medium()),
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
        let words = column![text(bot.name).size(BODY).font(paint::medium()).color(paint::text()), text(bot.note).size(SMALL).color(paint::muted()).wrapping(text::Wrapping::None)].spacing(2);
        let choose = press(row![mark, container(words).width(Length::Fill).clip(true)].spacing(12).align_y(Alignment::Center), Look::Row { selected: on }, Some(Message::Choose(bot.id, !on)))
            .width(Length::Fill);
        let main = self.main == id;
        let star = press(icon("star", 18.0, if main { paint::accent() } else { paint::muted() }), Look::Row { selected: false }, Some(Message::Main(id.clone()))).padding([13, 8]);
        let mut line = row![choose, star].align_y(Alignment::Center);
        if !own {
            line = line.push(press(icon("trash", 18.0, paint::muted()), Look::Row { selected: false }, Some(Message::AskRemove(Some(id)))).padding([13, 8]));
        }
        line.into()
    }

    fn account<'a>(&'a self, a: &'a Account) -> Element<'a, Message> {
        let id = a.id();
        if self.removing.as_ref() == Some(&id) {
            let sure = column![
                text(format!("Удалить «{}»? Вход и история этого аккаунта сотрутся с компьютера.", a.title())).size(BODY).font(paint::medium()),
                row![
                    press(label("Удалить"), Look::Danger, Some(Message::RemoveAccount(a.clone()))).padding([10, 16]),
                    press(label("Нет"), Look::Glass, Some(Message::AskRemove(None))).padding([10, 16]),
                ]
                .spacing(8),
            ];
            return container(sure.spacing(10)).padding(12).into();
        }
        let words = column![text(a.kind.name).size(BODY).font(paint::medium()).color(paint::text()), text(&a.name).size(SMALL).color(paint::muted()).wrapping(text::Wrapping::None)].spacing(2);
        let open = press(container(words).width(Length::Fill).clip(true), Look::Row { selected: false }, Some(Message::Open(a.clone()))).width(Length::Fill);
        let main = self.main == id;
        let star = press(icon("star", 18.0, if main { paint::accent() } else { paint::muted() }), Look::Row { selected: false }, Some(Message::Main(id.clone()))).padding([13, 8]);
        let trash = press(icon("trash", 18.0, paint::muted()), Look::Row { selected: false }, Some(Message::AskRemove(Some(id)))).padding([13, 8]);
        row![open, star, trash].align_y(Alignment::Center).into()
    }

    fn page(&self) -> Element<'_, Message> {
        if self.rounds.is_empty() {
            let hint = if self.agents.is_empty() {
                "Подключите ChatGPT, Claude, Gemini или другой ИИ. Потом один вопрос уйдёт сразу всем, кого вы отметили слева."
            } else {
                "Отметьте слева, кого спросить. Ответы появятся рядом, их можно сравнить."
            };
            let words = column![text("Один вопрос, несколько ответов").size(BIG).font(paint::light()).color(paint::text()), text(hint).size(BODY).color(paint::muted()).center()];
            return container(words.spacing(14).align_x(Alignment::Center).max_width(520)).center(Length::Fill).into();
        }
        let rounds = self.rounds.iter().enumerate().map(|(i, r)| self.round(i, r));
        let page = column(rounds).spacing(34).padding(24);
        scrollable(page).id(PAGE).direction(thin()).width(Length::Fill).height(Length::Fill).anchor_bottom().into()
    }

    fn round<'a>(&'a self, i: usize, round: &'a Round) -> Element<'a, Message> {
        let shown: Vec<_> = round.answers.iter().enumerate().filter(|(_, a)| !a.hidden).collect();
        let mut head = row![container(text(&round.question).size(BODY).font(paint::bold()).color(paint::text())).width(Length::Fill)].spacing(12).align_y(Alignment::Center);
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
            .font(paint::regular())
            .style(ui::input_style);
        let button = if self.running() { press(label("Стоп"), Look::Glass, Some(Message::Stop)) } else { press(label("Спросить"), Look::Accent, self.ready().then_some(Message::Send)) };
        let asked = self.asked();
        let out: Vec<_> = asked.iter().filter(|b| !b.is_own()).map(|b| b.name.as_str()).collect();
        let note = if self.line.trim().chars().count() > talk::MAX_QUESTION {
            text(format!("Вопрос слишком длинный, предел {} знаков", talk::MAX_QUESTION)).color(paint::red())
        } else if asked.is_empty() {
            text("Отметьте слева, кого спросить").color(paint::accent())
        } else if out.is_empty() {
            text("Вопрос не покинет этот компьютер").color(paint::muted())
        } else {
            let more = match asked.len() {
                1 if agents::rules::trusted() => ". Мелкие дела и команды в своей папке сделает сам",
                1 => ". Может попросить о действии или команде, решать вам",
                _ => "",
            };
            text(format!("Вопрос и прошлые ответы уйдут в интернет: {}{more}", out.join(", "))).color(paint::muted())
        };
        let mut input = column![].spacing(8);
        if let Some(facts) = &self.attached {
            let off = press(icon("close", 18.0, paint::muted()), Look::Row { selected: false }, Some(Message::Detach)).padding(12);
            let words = column![text("Уйдёт вместе с вопросом").size(SMALL).font(paint::medium()).color(paint::accent()), text(facts).size(SMALL).color(paint::muted())].spacing(6);
            input = input.push(card(row![container(words).width(Length::Fill), off]).padding([12, 16]));
        }
        let input = input.push(row![field, button].spacing(12).align_y(Alignment::Center)).push(note.size(SMALL));
        column![divider(), container(input).padding([14, 24])].into()
    }
}

fn answer<'a>(i: usize, j: usize, a: &'a talk::Answer) -> Element<'a, Message> {
    let star = if a.best { paint::accent() } else { paint::muted() };
    let state = if a.running() { "отвечает" } else if a.best { "лучший" } else { "" };
    let mut head = row![container(title(&a.bot.name)).clip(true), Space::new().width(Length::Fill), text(state).size(SMALL).color(paint::accent())].spacing(4).align_y(Alignment::Center);
    let all = a.said.all();
    if !a.running() {
        head = head.push(tool("star", star, Message::Best(i, j)));
        if !all.is_empty() {
            head = head.push(tool("copy", paint::muted(), Message::Copy(all)));
        }
    }
    head = head.push(tool("close", paint::muted(), Message::Hide(i, j)));
    let mut words = column![].spacing(10);
    for (ours, part) in a.said.parts.iter().filter(|(_, t)| !t.trim().is_empty()) {
        // Слова самой AgOS отличаются цветом: агент не может выдать за них свои.
        words = words.push(text(part.trim()).size(BODY).color(if *ours { paint::accent() } else { paint::text() }));
    }
    if let Some(why) = &a.said.error {
        words = words.push(text(why).size(SMALL).color(paint::red()));
    } else if a.said.parts.is_empty() {
        words = words.push(small(if a.running() { "Думает…" } else { "Пустой ответ" }));
    }
    let best = a.best;
    let card = card(column![head, words].spacing(12)).padding([14, 18]);
    let card = if best {
        card.style(|_| container::Style { background: Some(paint::veil(0.1).into()), border: border::rounded(paint::card()).width(1.5).color(paint::accent()), ..container::Style::default() })
    } else {
        card
    };
    card.into()
}

/// Кнопка-значок.
fn tool<'a>(name: &str, color: Color, message: Message) -> Element<'a, Message> {
    press(icon(name, 18.0, color), Look::Row { selected: false }, Some(message)).padding(13).into()
}

pub fn mark(_: &iced::Theme, status: checkbox::Status) -> checkbox::Style {
    let on = matches!(status, checkbox::Status::Active { is_checked: true } | checkbox::Status::Hovered { is_checked: true } | checkbox::Status::Disabled { is_checked: true });
    checkbox::Style {
        background: if on { paint::accent() } else { Color::TRANSPARENT }.into(),
        icon_color: paint::bg(),
        border: border::rounded(6).width(1.5).color(if on { paint::accent() } else { paint::muted() }),
        text_color: None,
    }
}

fn thin() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(6).scroller_width(6))
}

/// Просьбы от второй копии программы.
fn outside() -> iced::futures::channel::mpsc::UnboundedReceiver<Show> {
    let (tx, rx) = iced::futures::channel::mpsc::unbounded();
    std::thread::spawn(move || agents::listen(|show| tx.unbounded_send(show).is_ok()));
    rx
}

fn main() -> iced::Result {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let Some(show) = Show::from_words(&words) else {
        eprintln!("agos-agents [ask [АГЕНТ] | connect | rules | model | crash НОМЕР | game]");
        std::process::exit(2);
    };
    if let Some((account, task)) = show.elsewhere() {
        account.open(task);
        // Ждать нечего: окно агента живёт само.
        std::thread::sleep(std::time::Duration::from_millis(300));
        return Ok(());
    }
    if show.send() {
        windows::raise(agents::WINDOW);
        return Ok(());
    }
    let platform = window::settings::PlatformSpecific { application_id: "agos-agents".into(), ..Default::default() };
    let app = iced::application(move || App::new(show.clone()), App::update, App::view)
        .subscription(|app: &App| {
            let outside = Subscription::run(outside).map(Message::Show);
            // Скачивание идёт в службе, страница только спрашивает, как дела.
            let tick = time::every(Duration::from_secs(1)).map(|_| Message::Choosing(local::Message::Tick));
            // Вид могли сменить, пока окно открыто.
            let look = time::every(Duration::from_secs(2)).map(|_| Message::Look);
            if app.local.is_some() { Subscription::batch([outside, look, tick]) } else { Subscription::batch([outside, look]) }
        })
        .title("Агенты")
        .theme(|_: &App| ui::theme())
        .default_font(paint::regular())
        .scale_factor(|_| paint::scale())
        .window(window::Settings { size: Size::new(1280.0, 756.0), maximized: true, decorations: false, platform_specific: platform, ..window::Settings::default() });
    ui::FONTS.into_iter().fold(app, |app, font| app.font(font)).run()
}
