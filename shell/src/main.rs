//! Домашний экран AgOS: приложения, состояние компьютера, сеть, выключение, строка ввода с диктовкой, ответ ИИ.

mod ai;
mod assist;
mod bar;
mod desk;
mod hands;
mod net;
mod panel;
mod sound;
mod system;
mod voice;

use agos_shell::{apps, ui, windows};
use iced::widget::{Space, column, container, image, mouse_area, row, scrollable, stack, text, text_input};
use iced::{Event, event};
use iced::{Alignment, ContentFit, Element, Length, Size, Subscription, Task, time, window};
use net::{Net, Wifi};
use std::time::{Duration, Instant};
use system::{Machine, State, bytes, uptime};
use ui::{ACCENT, BIG, BODY, LIGHT, Look, RED, bars, card, divider, fact, label, lock, press, ring, small, title};

use voice::{Answer, Hand, Hold, Talk};

const PASSWORD: &str = "password";
const LINE: &str = "line";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Power {
    Off,
    Reboot,
}

#[derive(Clone, Debug)]
enum Message {
    Tick,
    NetTick,
    System(Box<State>),
    Net(Net),
    Machine(Machine),
    Pick(String),
    Password(String),
    Reveal,
    Connect,
    Connected(String, Result<(), String>),
    Cancel,
    Ask(Power),
    Do(Power),
    PowerFailed,
    Resized(Size),
    Line(String),
    Clear,
    Language,
    Press(Hold),
    Release(Hold),
    /// Ctrl нажали ради сочетания клавиш.
    Combo,
    Voice(Answer),
    AiState(ai::State),
    Settings(Option<ai::Settings>),
    Set(&'static str),
    Send,
    /// Тот же вопрос, но с поиском в интернете.
    Find,
    /// Страница источника в браузере.
    Visit(String),
    Stop,
    Ai(ai::Piece),
    CloseAnswer,
    Windows(Vec<windows::Window>),
    Open(usize),
    /// Программа закончилась. `false`: с ошибкой.
    Ended(usize, bool),
}

struct App {
    background: image::Handle,
    machine: Machine,
    state: State,
    load: f32,
    net: Net,
    net_seen: bool,
    picked: Option<String>,
    password: String,
    reveal: bool,
    busy: bool,
    error: Option<String>,
    ask: Option<Power>,
    power_failed: bool,
    size: Size,
    line: String,
    english: bool,
    talk: Option<Talk>,
    listening: bool,
    /// Когда нажали правый Ctrl.
    ctrl: Option<Instant>,
    /// Диктовка отменена: клавишу нажали коротко (`true`, нужен разговор) или ради сочетания.
    dropped: Option<bool>,
    voice_note: Option<&'static str>,
    ai: ai::State,
    settings: Option<ai::Settings>,
    chat: Option<ai::Talk>,
    apps: Vec<apps::App>,
    windows: Vec<windows::Window>,
    /// Нажато, окна ещё нет.
    opening: Option<usize>,
    failed: Option<usize>,
    /// Меняется, когда экран нужно перерисовать целиком.
    redraw: bool,
}

/// Долгая работа идёт в отдельном потоке: экран не замирает.
fn blocking<T: Send + 'static, M: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) -> M + Send + 'static) -> Task<M> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || tx.send(work()));
    Task::perform(async move { rx.await.expect("фоновая работа не падает") }, done)
}

fn load_net() -> Task<Message> {
    blocking(Net::load, Message::Net)
}

impl App {
    fn new() -> (App, Task<Message>) {
        let app = App {
            background: ui::backdrop(1280, 800),
            machine: Machine::default(),
            state: State::default(),
            load: 0.0,
            net: Net::default(),
            net_seen: false,
            picked: None,
            password: String::new(),
            reveal: false,
            busy: false,
            error: None,
            ask: None,
            power_failed: false,
            size: Size::new(1280.0, 800.0),
            line: String::new(),
            english: false,
            talk: None,
            listening: false,
            ctrl: None,
            dropped: None,
            voice_note: None,
            ai: ai::State::Loading,
            settings: None,
            chat: None,
            apps: apps::load(),
            windows: vec![],
            opening: None,
            failed: None,
            redraw: false,
        };
        let start = Task::batch([
            blocking(Machine::load, Message::Machine),
            blocking(State::load, |s| Message::System(Box::new(s))),
            load_net(),
            blocking(ai::state, Message::AiState),
            blocking(|| ai::settings(None), Message::Settings),
            window::latest().and_then(|id| window::size(id)).map(Message::Resized),
        ]);
        (app, start)
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            time::every(Duration::from_secs(2)).map(|_| Message::Tick),
            time::every(Duration::from_secs(6)).map(|_| Message::NetTick),
            window::resize_events().map(|(_, s)| Message::Resized(s)),
            event::listen_with(on_event),
            Subscription::run(windows::watch).map(Message::Windows),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // iced перерисовывает только изменившиеся места и пропускает надписи,
        // добавленные в середину. Раз в секунду меняются лишь числа, остальное рисуем целиком.
        if !matches!(message, Message::Tick | Message::NetTick | Message::System(_) | Message::Password(_) | Message::Line(_) | Message::Release(_) | Message::AiState(_) | Message::Settings(_) | Message::Ai(ai::Piece::Text(_))) {
            self.redraw = !self.redraw;
        }
        match message {
            Message::Tick => return blocking(State::load, |s| Message::System(Box::new(s))),
            Message::NetTick if self.busy => {}
            // Настройки могла поменять и консоль.
            Message::NetTick => return Task::batch([load_net(), blocking(ai::state, Message::AiState), blocking(|| ai::settings(None), Message::Settings)]),
            Message::System(s) => {
                self.load = s.ticks.load_since(self.state.ticks);
                self.state = *s;
            }
            Message::Net(n) => {
                self.net_seen |= n.ready;
                self.net = n;
            }
            Message::Machine(m) => self.machine = m,
            Message::Pick(ssid) => {
                self.error = None;
                self.password.clear();
                self.reveal = false;
                let direct = self.net.wifi.iter().any(|w| w.ssid == ssid && (w.known || !w.locked));
                self.picked = Some(ssid);
                return if direct { self.connect() } else { iced::widget::operation::focus(PASSWORD) };
            }
            Message::Password(p) => self.password = p,
            Message::Reveal => self.reveal = !self.reveal,
            Message::Connect => return self.connect(),
            Message::Connected(ssid, result) => {
                self.busy = false;
                match result {
                    Ok(()) => {
                        self.password.clear();
                        self.picked = None;
                    }
                    Err(e) if self.picked.as_ref() == Some(&ssid) => self.error = Some(e),
                    Err(_) => {}
                }
                return load_net();
            }
            Message::Cancel => {
                self.picked = None;
                self.password.clear();
                self.error = None;
                self.ask = None;
            }
            Message::Ask(p) => {
                self.power_failed = false;
                self.ask = Some(p);
            }
            Message::Do(p) => {
                let cmd = if p == Power::Off { "/sbin/poweroff" } else { "/sbin/reboot" };
                return blocking(move || std::process::Command::new("doas").args(["-n", cmd]).status().is_ok_and(|s| s.success()), |ok| if ok { Message::Cancel } else { Message::PowerFailed });
            }
            Message::PowerFailed => {
                self.ask = None;
                self.power_failed = true;
            }
            Message::Resized(s) => self.size = s,
            Message::Line(l) => self.line = l,
            Message::Clear => {
                self.line.clear();
                self.voice_note = None;
                return iced::widget::operation::focus(LINE);
            }
            Message::AiState(s) => self.ai = s,
            Message::Settings(s) => self.settings = s,
            Message::Set(change) => return blocking(move || ai::settings(Some(change)), Message::Settings),
            Message::Find => {
                let Some(chat) = self.chat.as_ref().filter(|c| !c.running() && self.ai == ai::State::Ready) else { return Task::none() };
                let (chat, answer) = ai::Talk::start(chat.question.clone(), true);
                self.chat = Some(chat);
                return answer.map(Message::Ai);
            }
            Message::Visit(url) => {
                let Some(i) = self.apps.iter().position(|a| a.window == "agos-browser") else { return Task::none() };
                let app = self.apps[i].clone();
                self.failed = None;
                self.opening = Some(i);
                // Браузер уже открыт: страница встанет вкладкой, и его окно надо показать.
                windows::show(|w| w.app == app.window);
                return blocking(move || apps::run(&app, Some(&url)), move |ok| Message::Ended(i, ok));
            }
            Message::Send => {
                let question = self.line.trim().to_string();
                if question.is_empty() || self.chat.as_ref().is_some_and(ai::Talk::running) {
                    return Task::none();
                }
                // Пока ИИ не готов, вопрос остаётся в строке.
                if self.ai != ai::State::Ready {
                    return Task::none();
                }
                let (chat, answer) = ai::Talk::start(question, false);
                self.chat = Some(chat);
                self.line.clear();
                self.voice_note = None;
                return answer.map(Message::Ai);
            }
            Message::Stop => {
                if let Some(chat) = &mut self.chat {
                    chat.stop();
                }
            }
            Message::Ai(piece) => {
                if let Some(chat) = &mut self.chat {
                    chat.hear(piece);
                }
            }
            Message::CloseAnswer => self.chat = None,
            Message::Windows(list) => {
                if self.opening.is_some_and(|i| list.iter().any(|w| w.app == self.apps[i].window)) {
                    self.opening = None;
                }
                self.windows = list;
            }
            Message::Open(i) => {
                self.failed = None;
                let app = self.apps[i].clone();
                if windows::show(|w| w.app == app.window) {
                    return Task::none();
                }
                self.opening = Some(i);
                return blocking(move || apps::run(&app, None), move |ok| Message::Ended(i, ok));
            }
            Message::Ended(i, ok) => {
                // Вторая копия могла передать просьбу первой и сразу закончиться.
                if self.opening == Some(i) {
                    self.opening = None;
                    self.failed = (!ok).then_some(i);
                }
            }
            Message::Language => self.english = !self.english,
            Message::Press(hold) => {
                if hold == Hold::Key {
                    voice::take(true);
                    self.ctrl = Some(Instant::now());
                }
                // Пока разбирается прошлая фраза, новую не начинаем.
                if self.talk.is_some() {
                    return Task::none();
                }
                self.dropped = None;
                match Talk::start(hold, self.english) {
                Ok(talk) => {
                    let lines = talk.lines();
                    self.talk = Some(talk);
                    self.voice_note = None;
                    return blocking(move || voice::next(lines), Message::Voice);
                }
                    Err(e) => self.voice_note = Some(e),
                }
            }
            Message::Combo => {
                self.ctrl = None;
                self.dropped = Some(false);
                if let Some(talk) = self.talk.as_mut().filter(|t| !t.released) {
                    talk.cancel();
                    self.listening = false;
                }
                voice::take(false);
            }
            Message::Release(hold) => {
                if hold == Hold::Key {
                    voice::take(false);
                    let tap = self.ctrl.take().is_some_and(|t| t.elapsed() < voice::TAP);
                    match &self.talk {
                        // Прошлая фраза ещё разбирается, микрофон освободится сам.
                        Some(talk) if talk.released => {}
                        Some(_) => self.dropped = tap.then_some(true),
                        None if tap => return self.converse(),
                        None => {}
                    }
                }
                if let Some(talk) = &mut self.talk {
                    talk.release(hold);
                    self.listening &= !talk.released;
                    self.redraw = !self.redraw;
                }
            }
            Message::Voice(Answer::Listening) => {
                let Some(talk) = &self.talk else { return Task::none() };
                self.listening = !talk.released;
                let lines = talk.lines();
                return blocking(move || voice::next(lines), Message::Voice);
            }
            Message::Voice(end) => {
                self.talk = None;
                self.listening = false;
                match (end, self.dropped.take()) {
                    (_, Some(false)) => {}
                    (Answer::Cancelled | Answer::Nothing(_), Some(true)) => return self.converse(),
                    (end, _) => return self.dictated(end),
                }
            }
        }
        Task::none()
    }

    /// Короткое нажатие: разговор ведёт панель (`assist.rs`), микрофон уже свободен.
    fn converse(&mut self) -> Task<Message> {
        self.voice_note = None;
        std::thread::spawn(assist::call);
        Task::none()
    }

    fn dictated(&mut self, end: Answer) -> Task<Message> {
        match end {
            Answer::Text(t) => {
                voice::append(&mut self.line, &t);
                return Task::batch([iced::widget::operation::focus(LINE), iced::widget::operation::move_cursor_to_end(LINE)]);
            }
            Answer::Nothing(e) => self.voice_note = Some(e),
            _ => self.voice_note = Some("Удерживайте, пока говорите"),
        }
        Task::none()
    }

    fn connect(&mut self) -> Task<Message> {
        let Some(ssid) = self.picked.clone() else { return Task::none() };
        if self.busy {
            return Task::none();
        }
        self.busy = true;
        self.error = None;
        let password = (!self.password.is_empty()).then(|| self.password.clone());
        let name = ssid.clone();
        blocking(move || net::connect(&ssid, password.as_deref()), move |r| Message::Connected(name, r))
    }

    fn view(&self) -> Element<'_, Message> {
        let wide = self.size.width >= 1080.0;
        let left = column![self.clock(), self.apps(), self.protection(), self.rings(), self.computer()].spacing(16).width(Length::FillPortion(3));
        let right = column![self.network(), self.power()].spacing(16).width(Length::FillPortion(2));
        let content: Element<_> = if wide { row![left, right].spacing(16).into() } else { column![left, right].spacing(16).into() };
        // На большом экране карточки стоят по центру, на маленьком прокручиваются.
        let top = if wide { ((self.size.height - 880.0) / 2.0).clamp(28.0, 160.0) } else { 28.0 };
        let page = container(container(content).max_width(1360)).padding([top, 36.0]).center_x(Length::Fill);
        let layers = stack![
            image(self.background.clone()).width(Length::Fill).height(Length::Fill).content_fit(ContentFit::Fill),
            column![scrollable(page).width(Length::Fill).height(Length::Fill), self.input()],
        ];
        // Незаметная смена фона под всем экраном и есть просьба перерисовать его.
        let under = iced::Color { a: if self.redraw { 0.002 } else { 0.001 }, ..iced::Color::BLACK };
        container(layers).style(move |_| container::background(under)).into()
    }

    /// Строка ввода внизу видна всегда, вместе с ней и знак открытого микрофона.
    fn input(&self) -> Element<'_, Message> {
        let field = text_input("Спросите или продиктуйте", &self.line)
            .id(LINE)
            .on_input(Message::Line)
            .on_submit(Message::Send)
            .padding([14, 16])
            .size(BODY)
            .font(ui::REGULAR)
            .style(ui::input_style);
        let thinking = self.talk.as_ref().is_some_and(|t| t.released);
        let talk = if self.listening { "Слушаю" } else if thinking { "Разбираю" } else { "Говорить" };
        let mut line = row![field].spacing(8).align_y(Alignment::Center);
        if !self.line.is_empty() {
            line = line.push(press(label("Очистить"), Look::Glass, Some(Message::Clear)));
            let free = self.ai == ai::State::Ready && !self.chat.as_ref().is_some_and(ai::Talk::running);
            line = line.push(press(label("Спросить"), Look::Accent, free.then_some(Message::Send)));
        }
        line = line
            .push(press(label(if self.english { "English" } else { "Русский" }), Look::Glass, self.talk.is_none().then_some(Message::Language)))
            .push(mouse_area(ui::hold(talk, self.listening)).interaction(iced::mouse::Interaction::Pointer).on_press(Message::Press(Hold::Button)));
        let (note, color) = if self.listening {
            ("Микрофон включён. Отпустите, когда закончите", ACCENT)
        } else if thinking {
            ("Микрофон выключен, превращаю речь в текст", ui::MUTED)
        } else if let Some(e) = self.voice_note {
            (e, RED)
        } else if self.ai != ai::State::Ready {
            (ai::explain(self.ai), ui::MUTED)
        } else if self.line.is_empty() {
            ("Правый Ctrl: нажмите, чтобы попросить ИИ, удерживайте, чтобы продиктовать. Речь не покидает компьютер", ui::MUTED)
        } else {
            let web = self.settings.is_some_and(|s| s.web);
            (if web { "Enter отправит вопрос. ИИ на этом компьютере, в интернет уйдёт только то, что нужно искать" } else { "Enter отправит вопрос. ИИ работает на этом компьютере" }, ui::MUTED)
        };
        let mut inner = column![].spacing(8);
        if let Some(chat) = &self.chat {
            inner = inner.push(answer(chat, self.settings.is_some_and(|s| s.web)));
        }
        let mut under = row![container(text(note).size(ui::SMALL).font(ui::REGULAR).color(color)).padding([0, 4]).width(Length::Fill)].spacing(4).align_y(Alignment::Center);
        if let Some(s) = self.settings {
            under = under
                .push(choice("Ответы:", if s.short { "коротко" } else { "подробно" }, if s.short { "short=0" } else { "short=1" }))
                .push(choice("Поиск в интернете:", if s.web { "включён" } else { "выключен" }, if s.web { "web=0" } else { "web=1" }));
        }
        let inner = inner.push(line).push(under);
        container(container(inner).max_width(1360)).padding([14, 36]).center_x(Length::Fill).style(|_| container::background(iced::Color { a: 0.35, ..iced::Color::BLACK })).into()
    }

    fn clock(&self) -> Element<'_, Message> {
        let (time, date) = self.state.clock.map_or(("--:--".into(), String::new()), |c| (c.time(), c.date()));
        let mut status = column![small(format!("AgOS, {}", self.machine.version))].spacing(6).align_x(Alignment::End);
        if let Some(b) = self.state.battery {
            status = status.push(small(format!("Батарея {}%{}", b.percent, if b.charging { ", от сети" } else { "" })));
        }
        status = status.push(small(format!("Включён {}", uptime(self.state.uptime_min))));
        row![column![text(time).size(92).font(LIGHT).line_height(1.0), text(date).size(BODY).font(ui::REGULAR).color(ui::MUTED)].spacing(10), Space::new().width(Length::Fill), status]
            .align_y(Alignment::Center)
            .padding([6, 8])
            .into()
    }

    fn apps(&self) -> Element<'_, Message> {
        let tile = |(i, app): (usize, &'_ apps::App)| {
            let open = self.windows.iter().any(|w| w.app == app.window);
            let (note, color) = if self.failed == Some(i) {
                ("Не открылось", RED)
            } else if self.opening == Some(i) {
                ("Открываю", ACCENT)
            } else if open {
                ("Открыто", ACCENT)
            } else {
                (app.note.as_str(), ui::MUTED)
            };
            let words = column![text(app.name.clone()).size(BODY).font(ui::BOLD), text(note.to_string()).size(ui::SMALL).font(ui::REGULAR).color(color)].spacing(4);
            let ready = self.opening != Some(i);
            press(row![ui::icon(&app.icon, 32.0, ACCENT), words].spacing(16).align_y(Alignment::Center), Look::Tile, ready.then_some(Message::Open(i))).width(Length::Fill).into()
        };
        let tiles: Vec<Element<_>> = self.apps.iter().enumerate().filter(|(_, a)| !a.hidden).map(tile).collect();
        let mut rows = column![].spacing(16);
        let mut tiles = tiles.into_iter().peekable();
        while tiles.peek().is_some() {
            rows = rows.push(row(tiles.by_ref().take(3)).spacing(16));
        }
        rows.into()
    }

    /// Главное обещание пробной версии: Windows не тронута.
    fn protection(&self) -> Element<'_, Message> {
        let disks = &self.state.others;
        let open: Vec<_> = disks.iter().filter(|d| !d.read_only).collect();
        let (head, note, color) = if self.state.clock.is_none() {
            ("Проверяю диски", String::new(), ui::MUTED)
        } else if disks.is_empty() {
            ("Других дисков не видно", "AgOS работает с флешки.".into(), ACCENT)
        } else if open.is_empty() {
            let list: Vec<_> = disks.iter().map(|d| format!("{}, {}", d.name, bytes(d.bytes))).collect();
            ("Ваши диски под защитой", format!("AgOS работает с флешки и не может на них писать: {}.", list.join("; ")), ACCENT)
        } else {
            let list: Vec<_> = open.iter().map(|d| d.name.as_str()).collect();
            ("Диск открыт для записи", format!("AgOS его не использует, но защита не включилась: {}.", list.join("; ")), RED)
        };
        card(column![text(head).size(BODY).font(ui::BOLD).color(color), small(note)].spacing(6)).into()
    }

    fn rings(&self) -> Element<'_, Message> {
        let of = |u: system::Usage| format!("{} из {}", bytes(u.used), bytes(u.total));
        row![
            ring("Процессор", self.load, "нагрузка сейчас".into()),
            ring("Память", self.state.memory.share(), of(self.state.memory)),
            ring("Флешка", self.state.disk.share(), of(self.state.disk)),
        ]
        .spacing(16)
        .into()
    }

    fn computer(&self) -> Element<'_, Message> {
        let m = &self.machine;
        card(
            column![
                title("Компьютер"),
                fact("Модель", &m.model),
                fact("Процессор", &m.cpu),
                fact("Видео", &m.graphics),
                fact("Wi‑Fi", &m.wifi),
                fact("Звук", &m.sound),
                fact("Ядро", format!("Linux {}", m.kernel)),
            ]
            .spacing(9),
        )
        .into()
    }

    fn network(&self) -> Element<'_, Message> {
        let n = &self.net;
        let state = if !n.ready {
            if self.net_seen { "Служба сети не отвечает".into() } else { "Запускаю сеть".into() }
        } else if let Some(w) = n.active() {
            format!("Подключено к «{}»", w.ssid)
        } else if n.cable {
            "Подключено по кабелю".into()
        } else {
            "Нет подключения".to_string()
        };
        let mut c = column![title("Сеть"), text(state).size(BIG).font(LIGHT)].spacing(8);
        if !n.address.is_empty() {
            c = c.push(small(format!("Адрес {}", n.address)));
        }
        if n.ready && !n.has_wifi {
            c = c.push(small("Адаптер Wi‑Fi не найден. Подключите кабель или раздайте интернет с телефона по USB."));
        } else if n.has_wifi {
            c = c.push(Space::new().height(4)).push(divider());
            if n.wifi.is_empty() {
                c = c.push(small("Ищу сети Wi‑Fi"));
            }
            let list = column(n.wifi.iter().map(|w| self.wifi(w))).spacing(2);
            c = c.push(container(scrollable(list).direction(thin()).spacing(6)).max_height(460));
        }
        card(c).into()
    }

    fn wifi<'a>(&'a self, w: &'a Wifi) -> Element<'a, Message> {
        let selected = self.picked.as_ref() == Some(&w.ssid);
        let note = if w.active {
            "подключено"
        } else if selected && self.busy {
            "подключаюсь"
        } else if w.enterprise {
            "нужен логин, пока не поддержано"
        } else if w.known {
            "знакомая"
        } else {
            ""
        };
        let mut line = row![bars(w.signal), text(&w.ssid).size(BODY).font(ui::REGULAR).width(Length::Fill)].spacing(14).align_y(Alignment::Center);
        if !note.is_empty() {
            line = line.push(small(note));
        }
        if w.locked {
            line = line.push(lock());
        }
        let can = !(w.active || w.enterprise || self.busy);
        let head = press(line, Look::Row { selected }, can.then(|| Message::Pick(w.ssid.clone()))).width(Length::Fill);
        let mut c = column![head];
        // Поле пароля видно, пока он нужен: новая сеть или прежний не подошёл.
        if selected && w.locked && !w.active && (!w.known || self.error.is_some()) {
            let ready = self.password.chars().count() >= 8 && !self.busy;
            let field = text_input("Пароль сети", &self.password)
                .id(PASSWORD)
                .secure(!self.reveal)
                .on_input_maybe((!self.busy).then_some(Message::Password))
                .on_submit_maybe(ready.then_some(Message::Connect))
                .padding([12, 14])
                .size(BODY)
                .font(ui::REGULAR)
                .style(ui::input_style);
            c = c.push(
                column![
                    field,
                    row![
                        press(label("Подключить"), Look::Accent, ready.then_some(Message::Connect)),
                        press(label(if self.reveal { "Скрыть" } else { "Показать" }), Look::Glass, Some(Message::Reveal)),
                        press(label("Отмена"), Look::Glass, (!self.busy).then_some(Message::Cancel)),
                    ]
                    .spacing(8),
                    small(if self.busy { "Подключаюсь, это до 40 секунд" } else { "Не меньше 8 знаков. Раскладка: Alt+Shift" }),
                ]
                .spacing(10)
                .padding([8, 14]),
            );
        }
        if let (true, Some(e)) = (selected, &self.error) {
            c = c.push(container(text(e).size(ui::SMALL).font(ui::REGULAR).color(RED)).padding([4, 14]));
        }
        c.into()
    }

    fn power(&self) -> Element<'_, Message> {
        let inner: Element<_> = match self.ask {
            Some(p) => {
                let (q, yes) = if p == Power::Off { ("Выключить компьютер?", "Выключить") } else { ("Перезагрузить компьютер?", "Перезагрузить") };
                column![title(q), small("Чтобы вернуться в Windows, выньте флешку, когда экран погаснет."), row![press(label(yes), Look::Danger, Some(Message::Do(p))), press(label("Отмена"), Look::Glass, Some(Message::Cancel))].spacing(8)].spacing(14).into()
            }
            None => {
                let mut c = column![row![press(label("Выключить"), Look::Glass, Some(Message::Ask(Power::Off))), press(label("Перезагрузить"), Look::Glass, Some(Message::Ask(Power::Reboot)))].spacing(8)].spacing(12);
                if self.power_failed {
                    c = c.push(small("Не получилось. Удерживайте кнопку питания 5 секунд."));
                }
                c.into()
            }
        };
        card(inner).into()
    }
}

fn on_event(event: Event, _: event::Status, _: window::Id) -> Option<Message> {
    Some(match voice::hand(&event)? {
        Hand::Down(hold) => Message::Press(hold),
        Hand::Up(hold) => Message::Release(hold),
        Hand::Combo => Message::Combo,
    })
}

/// Высота постоянная: пока ответ растёт, остальной экран не сдвигается и не рисуется заново.
fn answer(chat: &ai::Talk, web: bool) -> Element<'_, Message> {
    let (said, sources) = ai::sources(&chat.answer);
    // Ответ по памяти можно перепроверить: модель маленькая и в фактах ошибается.
    let find = (web && !chat.running() && chat.error.is_none() && sources.is_empty()).then(|| press(label("Найти в интернете"), Look::Glass, Some(Message::Find)));
    let head = if chat.running() { press(label("Остановить"), Look::Glass, Some(Message::Stop)) } else { press(label("Закрыть"), Look::Glass, Some(Message::CloseAnswer)) };
    let said = if chat.answer.is_empty() && chat.running() { small("Думаю") } else { ui::body(said) };
    let mut c = column![said].spacing(8).width(Length::Fill);
    if let Some(e) = chat.error {
        c = c.push(text(e).size(ui::SMALL).font(ui::REGULAR).color(RED));
    }
    // Источники стоят под текстом отдельной строкой: внутри прокрутки они вытесняли бы ответ.
    let links = (!sources.is_empty()).then(|| {
        let links = sources.into_iter().map(|(title, url)| {
            let site = row![text(ai::site(url)).size(ui::SMALL).font(ui::BOLD).color(ACCENT), text(short(title)).size(ui::SMALL).font(ui::REGULAR).color(ui::MUTED)].spacing(8);
            press(site, Look::Row { selected: false }, Some(Message::Visit(url.to_string()))).padding([5, 10]).into()
        });
        row(links).spacing(4).wrap()
    });
    let question = container(small(chat.question.as_str())).width(Length::Fill).max_height(40).clip(true);
    let page = scrollable(container(c).padding(iced::Padding::ZERO.right(14))).direction(thin()).height(Length::Fill).anchor_bottom();
    card(column![row![question].push(find).push(head).spacing(12).align_y(Alignment::Center), page].push(links).spacing(12)).height(300).into()
}

fn short(title: &str) -> String {
    if title.chars().count() <= 32 { title.into() } else { title.chars().take(31).chain(['…']).collect() }
}

/// Настройка одной строкой: нажатие переключает.
fn choice<'a>(name: &'a str, now: &'a str, change: &'static str) -> Element<'a, Message> {
    press(row![small(name), text(now).size(ui::SMALL).font(ui::BOLD).color(ACCENT)].spacing(6), Look::Row { selected: false }, Some(Message::Set(change))).padding([5, 10]).into()
}

fn thin() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(6).scroller_width(6))
}

fn main() -> iced::Result {
    match std::env::args().nth(1).as_deref() {
        None => {}
        Some(part @ ("bar" | "assist" | "agents")) => {
            let end = match part {
                "bar" => bar::run(),
                "agents" => panel::run(),
                _ => assist::run(),
            };
            if let Err(e) = end {
                eprintln!("{part}: {e}");
                std::process::exit(1);
            }
            return Ok(());
        }
        // Клавишу уже обслужил домашний экран.
        Some("talk") if std::env::args().nth(2).as_deref() == Some("key") && voice::ours() => return Ok(()),
        Some("talk") => std::process::exit(if assist::call() { 0 } else { 1 }),
        Some(name @ ("home" | "close")) => std::process::exit(if windows::command(name) { 0 } else { 1 }),
        Some(name) => {
            eprintln!("agos-shell: не знаю «{name}»");
            std::process::exit(2);
        }
    }
    voice::forget();
    keep("bar");
    keep("assist");
    let app = iced::application(App::new, App::update, App::view)
        .subscription(App::subscription)
        .title("AgOS")
        .theme(|_: &App| ui::theme())
        .default_font(ui::REGULAR)
        .window(window::Settings { size: Size::new(1280.0, 800.0), maximized: true, decorations: false, platform_specific: platform(), ..window::Settings::default() });
    ui::FONTS.into_iter().fold(app, |app, font| app.font(font)).run()
}

fn platform() -> window::settings::PlatformSpecific {
    window::settings::PlatformSpecific { application_id: windows::HOME.into(), ..Default::default() }
}

/// Полоса и голосовая панель живут отдельными процессами. Упали: через секунду появятся снова.
fn keep(part: &'static str) {
    let Ok(me) = std::env::current_exe() else { return };
    std::thread::spawn(move || {
        loop {
            let _ = std::process::Command::new(&me).arg(part).status();
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}
