//! Первый экран AgOS: состояние компьютера, сеть, выключение.

mod net;
mod system;
mod ui;

use iced::widget::{Space, column, container, image, row, scrollable, stack, text, text_input};
use iced::{Alignment, ContentFit, Element, Length, Size, Subscription, Task, Theme, time, window};
use net::{Net, Wifi};
use std::time::Duration;
use system::{Machine, State, bytes, uptime};
use ui::{ACCENT, BIG, BODY, LIGHT, Look, RED, bars, card, divider, fact, label, lock, press, ring, small, title};

const PASSWORD: &str = "password";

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
    /// Меняется, когда экран нужно перерисовать целиком.
    redraw: bool,
}

/// Долгая работа идёт в отдельном потоке: экран не замирает.
fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) -> Message + Send + 'static) -> Task<Message> {
    Task::perform(async move { work() }, done)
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
            redraw: false,
        };
        let start = Task::batch([
            blocking(Machine::load, Message::Machine),
            blocking(State::load, |s| Message::System(Box::new(s))),
            load_net(),
            window::latest().and_then(|id| window::size(id)).map(Message::Resized),
        ]);
        (app, start)
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            time::every(Duration::from_secs(2)).map(|_| Message::Tick),
            time::every(Duration::from_secs(6)).map(|_| Message::NetTick),
            window::resize_events().map(|(_, s)| Message::Resized(s)),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        // iced перерисовывает только изменившиеся места и пропускает надписи,
        // добавленные в середину. Раз в секунду меняются лишь числа, остальное рисуем целиком.
        if !matches!(message, Message::Tick | Message::NetTick | Message::System(_) | Message::Password(_)) {
            self.redraw = !self.redraw;
        }
        match message {
            Message::Tick => return blocking(State::load, |s| Message::System(Box::new(s))),
            Message::NetTick if self.busy => {}
            Message::NetTick => return load_net(),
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
        let left = column![self.clock(), self.protection(), self.rings(), self.computer()].spacing(16).width(Length::FillPortion(3));
        let right = column![self.network(), self.power()].spacing(16).width(Length::FillPortion(2));
        let content: Element<_> = if wide { row![left, right].spacing(16).into() } else { column![left, right].spacing(16).into() };
        // На большом экране карточки стоят по центру, на маленьком прокручиваются.
        let top = if wide { ((self.size.height - 750.0) / 2.0).clamp(28.0, 160.0) } else { 28.0 };
        let page = container(container(content).max_width(1360)).padding([top, 36.0]).center_x(Length::Fill);
        let layers = stack![
            image(self.background.clone()).width(Length::Fill).height(Length::Fill).content_fit(ContentFit::Fill),
            scrollable(page).width(Length::Fill).height(Length::Fill),
        ];
        // Незаметная смена фона под всем экраном и есть просьба перерисовать его.
        let under = iced::Color { a: if self.redraw { 0.002 } else { 0.001 }, ..iced::Color::BLACK };
        container(layers).style(move |_| container::background(under)).into()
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

fn thin() -> scrollable::Direction {
    scrollable::Direction::Vertical(scrollable::Scrollbar::new().width(6).scroller_width(6))
}

fn main() -> iced::Result {
    iced::application(App::new, App::update, App::view)
        .subscription(App::subscription)
        .title("AgOS")
        .theme(|_: &App| Theme::custom("AgOS", iced::theme::Palette { background: iced::Color::from_rgb8(7, 8, 13), text: ui::TEXT, primary: ACCENT, success: ACCENT, warning: ACCENT, danger: RED }))
        .font(include_bytes!("../fonts/Inter-Light.ttf"))
        .font(include_bytes!("../fonts/Inter-Regular.ttf"))
        .font(include_bytes!("../fonts/Inter-Medium.ttf"))
        .font(include_bytes!("../fonts/Inter-SemiBold.ttf"))
        .default_font(ui::REGULAR)
        .window(window::Settings { size: Size::new(1280.0, 800.0), fullscreen: true, decorations: false, ..window::Settings::default() })
        .run()
}
