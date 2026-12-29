//! Экран доверия AgOS. Показывает вопрос службы прав и передаёт ей ответ человека.
//!
//! Отдельный процесс и отдельный пользователь `agos-trust`: брокер принимает ответ только
//! от него, поэтому ни ИИ, ни экран, ни приложения ответить за человека не могут. Вопрос
//! лежит в слое overlay, выше любых окон, и забирает клавиатуру себе.

mod link;
mod lock;
mod session;

use agos_control::service::{Answer, Card, Held, Say as Tell, Show};
use iced::widget::{button, column, container, row, scrollable, text};
use iced::{Background, Border, Color, Element, Event, Font, Length, Subscription, Task, Theme, border, event, font, keyboard, time, window};
use iced_layershell::daemon;
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};
use iced_layershell::to_layer_message;
use std::time::{Duration, Instant};

/// Первую секунду «да» не принимается: человек мог печатать, когда вопрос появился.
const PAUSE: Duration = Duration::from_secs(1);

// Числа из общего стиля AgOS: agos.css.
const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}
const SURFACE: Color = rgb(0x181A20);
const HOVER: Color = rgb(0x24262D);
const FIELD: Color = rgb(0x0B0C12);
const LINE: Color = rgb(0x2B2D34);
const TEXT: Color = rgb(0xF1F1F6);
const MUTED: Color = rgb(0xB4B7C6);
const ACCENT: Color = rgb(0xF5CB96);
const ACCENT_HOVER: Color = rgb(0xFFD9A8);
const ON_ACCENT: Color = rgb(0x1A1408);

const fn inter(weight: font::Weight) -> Font {
    Font { family: font::Family::Name("Inter"), weight, stretch: font::Stretch::Normal, style: font::Style::Normal }
}
const REGULAR: Font = inter(font::Weight::Normal);
const MEDIUM: Font = inter(font::Weight::Medium);
const BOLD: Font = inter(font::Weight::Semibold);

#[to_layer_message(multi)]
#[derive(Debug, Clone)]
enum Message {
    Card(Option<Card>),
    Say(bool),
    Ready,
    Held(Vec<Held>),
    Revoke(u64),
}

#[derive(Default)]
struct Trust {
    card: Option<Card>,
    window: Option<window::Id>,
    since: Option<Instant>,
    /// Ответ отправлен, ждём, пока брокер снимет вопрос.
    said: bool,
    /// Права, которые действуют без вопроса, и маленькое окно о них.
    held: Vec<Held>,
    badge: Option<window::Id>,
}

impl Trust {
    fn ready(&self) -> bool {
        !self.said && self.since.is_some_and(|t| t.elapsed() >= PAUSE)
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Card(None) => {
                *self = Trust { window: self.window.take(), held: std::mem::take(&mut self.held), badge: self.badge, ..Trust::default() };
                if let Some(id) = self.window.take() {
                    return Task::done(Message::RemoveWindow(id));
                }
            }
            Message::Card(Some(card)) => {
                self.card = Some(card);
                self.since = Some(Instant::now());
                self.said = false;
                if self.window.is_none() {
                    let id = window::Id::unique();
                    self.window = Some(id);
                    return Task::done(Message::NewLayerShell { settings: surface(), id });
                }
            }
            // Отказать можно сразу, разрешить только после паузы.
            Message::Say(yes) if !self.said && (!yes || self.ready()) => {
                if let Some(card) = &self.card {
                    self.said = link::say(Tell::Answer(Answer { id: card.id, yes }));
                }
            }
            // Отзыв только отнимает, поэтому паузы перед ним нет.
            Message::Revoke(id) => {
                link::say(Tell::Revoke { revoke: id });
            }
            Message::Held(held) if held != self.held => {
                self.held = held;
                let old = self.badge.take().map(|id| Task::done(Message::RemoveWindow(id)));
                let new = (!self.held.is_empty()).then(|| {
                    let id = window::Id::unique();
                    self.badge = Some(id);
                    Task::done(Message::NewLayerShell { settings: corner(self.held.len()), id })
                });
                return Task::batch(old.into_iter().chain(new));
            }
            _ => {}
        }
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![Subscription::run(link::shown).map(|s| match s {
            Show::Card(card) => Message::Card(card),
            Show::Held { held } => Message::Held(held),
        })];
        if self.card.is_some() {
            all.push(event::listen_with(key));
            if !self.said && !self.ready() {
                all.push(time::every(Duration::from_millis(100)).map(|_| Message::Ready));
            }
        }
        Subscription::batch(all)
    }

    /// Знак о действующих правах: строка и кнопка на каждое.
    fn marks(&self) -> Element<'_, Message> {
        let rows = self.held.iter().map(|h| {
            let what = text(h.what.as_str()).size(13).font(REGULAR).color(TEXT).width(Length::Fill);
            let dot = container("").width(10).height(10).style(|_| boxed(ACCENT, Color::TRANSPARENT, 0.0, 5.0));
            row![dot, what, press("Отозвать", false, Some(Message::Revoke(h.id)))].spacing(10).align_y(iced::Alignment::Center).into()
        });
        let all = scrollable(iced::widget::Column::with_children(rows).spacing(8));
        container(all).padding(10).width(Length::Fill).height(Length::Fill).style(|_| boxed(SURFACE, ACCENT, 1.0, 0.0)).into()
    }

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if Some(id) == self.badge {
            return self.marks();
        }
        let Some(card) = &self.card else { return container("").into() };
        let line = |s: String, color| text(s).size(14).font(REGULAR).color(color);
        let mut c = column![
            text("AgOS спрашивает разрешения").size(14).font(MEDIUM).color(ACCENT),
            text(card.what.as_str()).size(26).font(BOLD).color(TEXT),
        ]
        .spacing(10);
        if !card.details.is_empty() {
            c = c.push(text(card.details.as_str()).size(16).font(REGULAR).color(TEXT));
        }
        if !card.text.is_empty() {
            let inner = container(text(card.text.as_str()).size(16).font(REGULAR).color(TEXT)).padding(14).width(Length::Fill);
            c = c.push(container(scrollable(inner)).max_height(240).style(|_| boxed(FIELD, LINE, 1.0, 14.0)));
        }
        let who = if card.by.is_empty() { "ИИ".into() } else { format!("{}, внешний ИИ", card.by) };
        let asks = if card.reason.is_empty() { format!("Просит {who}") } else { format!("Просит {who}. Ваши слова: «{}»", card.reason) };
        c = c.push(line(asks, MUTED));
        c = c.push(line(if card.reversible { "Это можно отменить" } else { "Отменить это будет нельзя" }.into(), MUTED));
        let yes = press("Разрешить", true, self.ready().then_some(Message::Say(true)));
        let no = press("Отказать", false, (!self.said).then_some(Message::Say(false)));
        c = c.push(container(row![yes, no].spacing(8)).padding(iced::Padding::ZERO.top(8)));
        c = c.push(line("Клавиши: Ctrl+Enter разрешить, Esc отказать".into(), MUTED));
        let card = container(c).padding(28).max_width(560).style(|_| boxed(SURFACE, ACCENT, 2.0, 24.0));
        container(card)
            .center(Length::Fill)
            .padding(24)
            .style(|_| container::Style { background: Some(Color { a: 0.6, ..Color::BLACK }.into()), ..container::Style::default() })
            .into()
    }
}

fn surface() -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: None,
        layer: Layer::Overlay,
        anchor: Anchor::Top | Anchor::Bottom | Anchor::Left | Anchor::Right,
        // Поверх всего экрана, вместе с полосой сверху.
        exclusive_zone: Some(-1),
        margin: None,
        keyboard_interactivity: KeyboardInteractivity::Exclusive,
        output_option: OutputOption::Active,
        events_transparent: false,
        namespace: Some("agos-trust".into()),
    }
}

/// Угол снизу справа: не берёт клавиатуру и не мешает окнам, но виден поверх них.
fn corner(rows: usize) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some((460, 20 + 56 * rows.min(5) as u32)),
        anchor: Anchor::Bottom | Anchor::Right,
        exclusive_zone: None,
        margin: Some((0, 16, 16, 0)),
        keyboard_interactivity: KeyboardInteractivity::None,
        namespace: Some("agos-trust-held".into()),
        ..surface()
    }
}

/// Просто Enter не годится: им отправляют вопросы, и нажать его можно по привычке.
fn key(event: Event, _: event::Status, _: window::Id) -> Option<Message> {
    let Event::Keyboard(keyboard::Event::KeyPressed { key: keyboard::Key::Named(named), modifiers, repeat: false, .. }) = event else { return None };
    match named {
        keyboard::key::Named::Enter if modifiers.control() => Some(Message::Say(true)),
        keyboard::key::Named::Escape => Some(Message::Say(false)),
        _ => None,
    }
}

fn boxed(background: Color, line: Color, width: f32, radius: f32) -> container::Style {
    container::Style { background: Some(background.into()), border: border::rounded(radius).width(width).color(line), ..container::Style::default() }
}

fn press(label: &str, main: bool, message: Option<Message>) -> Element<'_, Message> {
    button(text(label).size(16).font(MEDIUM))
        .padding([13, 24])
        .on_press_maybe(message)
        .style(move |_: &Theme, status| {
            let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let fade = if status == button::Status::Disabled { 0.45 } else { 1.0 };
            let (background, color, line) = match (main, hover) {
                (true, false) => (ACCENT, ON_ACCENT, Color::TRANSPARENT),
                (true, true) => (ACCENT_HOVER, ON_ACCENT, Color::TRANSPARENT),
                (false, false) => (SURFACE, TEXT, LINE),
                (false, true) => (HOVER, TEXT, LINE),
            };
            button::Style {
                background: Some(Background::Color(Color { a: fade, ..background })),
                text_color: Color { a: if main { 1.0 } else { fade }, ..color },
                border: Border { color: line, width: 1.0, radius: 26.0.into() },
                ..button::Style::default()
            }
        })
        .into()
}

fn main() {
    if let Err(e) = session::enter() {
        eprintln!("agos-trust: {e}");
        std::process::exit(1);
    }
    let end = daemon(Trust::default, || "agos-trust".to_string(), Trust::update, Trust::view)
        .subscription(Trust::subscription)
        .style(|_, _| iced::theme::Style { background_color: Color::TRANSPARENT, text_color: TEXT })
        .settings(Settings {
            id: Some("agos-trust".into()),
            fonts: vec![
                include_bytes!("../../shell/fonts/Inter-Regular.ttf").as_slice().into(),
                include_bytes!("../../shell/fonts/Inter-Medium.ttf").as_slice().into(),
                include_bytes!("../../shell/fonts/Inter-SemiBold.ttf").as_slice().into(),
            ],
            default_font: REGULAR,
            layer_settings: LayerShellSettings { start_mode: StartMode::Background, ..LayerShellSettings::default() },
            ..Settings::default()
        })
        .run();
    // Экран закрылся вместе с сеансом. Служба запустит нас снова.
    if let Err(e) = end {
        eprintln!("agos-trust: {e}");
    }
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(id: u64) -> Card {
        Card { id, what: "Изменить громкость".into(), details: String::new(), text: String::new(), reason: String::new(), by: String::new(), reversible: true }
    }

    #[test]
    fn yes_waits_for_the_pause() {
        let mut t = Trust::default();
        assert!(!t.ready());
        let _ = t.update(Message::Card(Some(card(1))));
        assert!(!t.ready());
        t.since = Instant::now().checked_sub(PAUSE);
        assert!(t.ready());
        // Новый вопрос начинает паузу заново.
        let _ = t.update(Message::Card(Some(card(2))));
        assert!(!t.ready());
        let _ = t.update(Message::Card(None));
        assert!(t.card.is_none() && t.window.is_none());
    }

    #[test]
    fn only_deliberate_keys_answer() {
        let press = |named, modifiers, repeat| {
            let key = keyboard::Key::Named(named);
            let e = Event::Keyboard(keyboard::Event::KeyPressed { modified_key: key.clone(), key, physical_key: keyboard::key::Physical::Code(keyboard::key::Code::Enter), location: keyboard::Location::Standard, modifiers, text: None, repeat });
            super::key(e, event::Status::Ignored, window::Id::unique())
        };
        use keyboard::{Modifiers, key::Named};
        assert!(matches!(press(Named::Enter, Modifiers::CTRL, false), Some(Message::Say(true))));
        assert!(press(Named::Enter, Modifiers::CTRL, true).is_none());
        assert!(press(Named::Enter, Modifiers::empty(), false).is_none());
        assert!(press(Named::Space, Modifiers::empty(), false).is_none());
        assert!(matches!(press(Named::Escape, Modifiers::empty(), false), Some(Message::Say(false))));
    }

    #[test]
    fn standing_rights_have_their_own_small_window_and_one_touch_revokes() {
        let mut t = Trust::default();
        let held = vec![Held { id: 0, what: "Системные шаги без вопросов".into() }];
        let _ = t.update(Message::Held(held.clone()));
        let badge = t.badge.expect("знак на экране");
        assert!(t.window.is_none(), "вопроса нет");
        // Тот же список окно не пересоздаёт.
        let _ = t.update(Message::Held(held));
        assert_eq!(t.badge, Some(badge));
        // Вопрос и ответ на него знак не убирают.
        let _ = t.update(Message::Card(Some(card(1))));
        let _ = t.update(Message::Card(None));
        assert_eq!(t.badge, Some(badge));
        let _ = t.update(Message::Held(vec![]));
        assert!(t.badge.is_none() && t.held.is_empty());
    }

    #[test]
    fn locked_screen_is_seen_by_the_locker_process() {
        let proc = std::env::temp_dir().join(format!("agos-trust-proc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&proc);
        let run = |pid: &str, comm: &str| {
            std::fs::create_dir_all(proc.join(pid)).unwrap();
            std::fs::write(proc.join(pid).join("comm"), format!("{comm}\n")).unwrap();
        };
        run("1", "init");
        run("20", "Hyprland");
        assert!(!lock::locked(&proc));
        run("300", "hyprlock");
        assert!(lock::locked(&proc));
        // Блокировка AgOS (ADR 0051): пока экран закрыт, живёт сам сценарий, и hyprlock может перезапускаться.
        std::fs::remove_dir_all(proc.join("300")).unwrap();
        run("301", "agos-lock");
        assert!(lock::locked(&proc));
    }
}
