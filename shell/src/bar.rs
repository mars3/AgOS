//! Полоса сверху: домой, открытые приложения, сеть, батарея, часы. Обычные окна её не закрывают.

use crate::blocking;
use crate::net;
use crate::system::{self, Battery, Clock};
use agos_shell::agents::{self, Show};
use agos_shell::apps::{self, App};
use agos_shell::ui::{self, ACCENT, ICON, MUTED, SMALL, TEXT, TOUCH};
use agos_shell::windows::{self, Window};
use iced::widget::{Space, button, column, container, mouse_area, row, text};
use iced::{Alignment, Color, Element, Length, Padding, Subscription, Task, border, time};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer};
use iced_layershell::settings::LayerShellSettings;
use iced_layershell::to_layer_message;
use std::time::Duration;

#[to_layer_message]
#[derive(Clone, Debug)]
enum Message {
    Tick,
    NetTick,
    Now((Option<Clock>, Option<Battery>)),
    Link(Option<&'static str>),
    Windows(Vec<Window>),
    Home,
    Talk,
    Agents,
    AskMain,
    /// Упавшая программа и надо ли ещё звать в панель агентов.
    Trouble(Option<String>, bool),
    Show(Window),
    Close(Window),
}

#[derive(Default)]
struct Bar {
    apps: Vec<App>,
    listed: Option<std::time::SystemTime>,
    windows: Vec<Window>,
    now: (Option<Clock>, Option<Battery>),
    link: Option<&'static str>,
    /// Программа, о сбое которой человек ещё не знает.
    crashed: Option<String>,
    /// Панель агентов ещё ни разу не открывали.
    invite: bool,
}

fn now() -> Task<Message> {
    blocking(system::clock_and_battery, Message::Now)
}

impl Bar {
    fn new() -> (Bar, Task<Message>) {
        (Bar { listed: apps::changed(), apps: apps::load(), ..Bar::default() }, Task::batch([now(), blocking(net::link, Message::Link)]))
    }

    fn subscription(&self) -> Subscription<Message> {
        Subscription::batch([
            time::every(Duration::from_secs(2)).map(|_| Message::Tick),
            time::every(Duration::from_secs(6)).map(|_| Message::NetTick),
            Subscription::run(windows::watch).map(Message::Windows),
        ])
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                // Поставили или удалили программу.
                let changed = apps::changed();
                if changed != self.listed {
                    (self.listed, self.apps) = (changed, apps::load());
                }
                return Task::batch([now(), blocking(|| (agents::crashes().into_iter().next().map(|c| c.program), !agents::invited()), |(c, i)| Message::Trouble(c, i))]);
            }
            Message::NetTick => return blocking(net::link, Message::Link),
            Message::Now(n) => self.now = n,
            Message::Link(l) => self.link = l,
            Message::Windows(w) => self.windows = w,
            Message::Home => {
                windows::show(|w| w.app == windows::HOME);
            }
            Message::Talk => {
                crate::assist::call();
            }
            Message::Agents => panel(),
            Message::AskMain => Show::Ask("main".into()).open(),
            Message::Trouble(crashed, invite) => (self.crashed, self.invite) = (crashed, invite),
            Message::Show(w) => {
                windows::show(|o| o.id == w.id);
            }
            Message::Close(w) => {
                windows::close(|o| o.id == w.id);
            }
            _ => {}
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let at_home = self.windows.iter().any(|w| w.app == windows::HOME && w.active);
        let home = tab(at_home, row![ui::icon("home", ICON, if at_home { ACCENT } else { TEXT })], 14.0, Message::Home);
        let open = self.windows.iter().filter(|w| w.app != windows::HOME);
        let tabs = row(open.map(|w| self.tab(w))).spacing(4);
        let mut state = row![].spacing(14).align_y(Alignment::Center);
        state = state.push(match self.link {
            Some(icon) => ui::icon(icon, ICON, TEXT),
            None => ui::small("Нет сети"),
        });
        if let Some(b) = self.now.1 {
            let color = if b.percent <= 15 && !b.charging { ui::RED } else { TEXT };
            state = state.push(text(format!("{}%{}", b.percent, if b.charging { " от сети" } else { "" })).size(SMALL).font(ui::REGULAR).color(color));
        }
        state = state.push(text(self.now.0.map_or("--:--".into(), Clock::time)).size(ui::BODY).font(ui::MEDIUM).color(TEXT));
        let talk = tab(false, row![ui::icon("mic", ICON, ACCENT)], 14.0, Message::Talk);
        let mut agents = row![ui::icon("agents", ICON, if self.crashed.is_some() { ui::RED } else { ACCENT })].spacing(8);
        if let Some(name) = &self.crashed {
            agents = agents.push(text(format!("Сбой: {}", shorten(name))).size(SMALL).font(ui::MEDIUM).color(ui::RED));
        } else if self.invite {
            agents = agents.push(text("Настройте ИИ").size(SMALL).font(ui::MEDIUM).color(ACCENT));
        }
        // Щелчок открывает панель, правая кнопка сразу зовёт главного агента.
        let agents = mouse_area(tab(false, agents, 14.0, Message::Agents)).on_right_press(Message::AskMain);
        let line = row![home, container(tabs).width(Length::Fill).clip(true), agents, talk, state].spacing(4).align_y(Alignment::Center).height(Length::Fill).padding(Padding::ZERO.right(18));
        column![line, container(Space::new()).width(Length::Fill).height(1).style(|_| container::background(ui::EDGE))].into()
    }

    fn tab<'a>(&'a self, w: &'a Window) -> Element<'a, Message> {
        let app = self.apps.iter().find(|a| a.owns(&w.app));
        // Два окна одной программы различаются только заголовком.
        let alone = self.windows.iter().filter(|o| o.app == w.app).count() == 1;
        let name = match app {
            Some(a) if alone => a.name.as_str(),
            _ if w.title.is_empty() => w.app.as_str(),
            _ => w.title.as_str(),
        };
        let color = if w.active { ACCENT } else { MUTED };
        let close = mouse_area(container(ui::icon("close", 16.0, MUTED)).center_y(Length::Fill).padding([0, 10]))
            .interaction(iced::mouse::Interaction::Pointer)
            .on_press(Message::Close(w.clone()));
        let label = container(text(shorten(name)).size(SMALL).font(ui::MEDIUM).color(if w.active { TEXT } else { MUTED }).wrapping(text::Wrapping::None)).padding(Padding::ZERO.left(10));
        let inner = row![app.map_or_else(|| ui::icon("grid", ICON, color), |a| ui::app_icon(a, ICON, color)), label, close].align_y(Alignment::Center);
        tab(w.active, inner, 4.0, Message::Show(w.clone())).into()
    }
}

fn panel() {
    let Ok(me) = std::env::current_exe() else { return };
    if let Ok(mut c) = std::process::Command::new(me).arg("agents").spawn() {
        std::thread::spawn(move || c.wait());
    }
}

fn shorten(name: &str) -> String {
    if name.chars().count() <= 24 { name.into() } else { name.chars().take(23).chain(['…']).collect() }
}

/// Нажимается вся высота полосы, подсветка чуть меньше.
fn tab<'a>(on: bool, inner: iced::widget::Row<'a, Message>, right: f32, message: Message) -> button::Button<'a, Message> {
    button(inner.height(Length::Fill).align_y(Alignment::Center)).height(Length::Fill).padding(Padding::ZERO.left(14).right(right)).on_press(message).style(move |_, status| {
        let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let background = if on { ui::SURFACE_SELECTED } else if hover { ui::SURFACE_HOVER } else { Color::TRANSPARENT };
        button::Style { background: Some(background.into()), text_color: TEXT, border: border::rounded(0), ..button::Style::default() }
    })
}

pub fn run() -> Result<(), iced_layershell::Error> {
    let place = LayerShellSettings {
        anchor: Anchor::Top | Anchor::Left | Anchor::Right,
        layer: Layer::Top,
        size: Some((0, TOUCH as u32)),
        exclusive_zone: TOUCH as i32,
        // Набор текста в приложении полоса не перехватывает.
        keyboard_interactivity: KeyboardInteractivity::None,
        ..LayerShellSettings::default()
    };
    let bar = iced_layershell::application(Bar::new, "agos-bar", Bar::update, Bar::view)
        .subscription(Bar::subscription)
        .theme(|_: &Bar| ui::theme())
        .style(|_, _| iced::theme::Style { background_color: ui::BAR, text_color: TEXT })
        .default_font(ui::REGULAR)
        .layer_settings(place);
    ui::FONTS.into_iter().fold(bar, |bar, font| bar.font(font)).run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_titles_are_cut_by_letters() {
        assert_eq!(shorten("Файлы"), "Файлы");
        assert_eq!(shorten("Очень длинное название страницы").chars().count(), 24);
    }
}
