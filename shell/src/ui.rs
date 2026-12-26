//! Вид экрана: цвета, карточки, кольца, фон.

use iced::widget::{Canvas, button, canvas, column, container, row, svg, text};
use iced::{Alignment, Background, Color, Element, Font, Length, Padding, Point, Rectangle, Renderer, Theme, Vector, border, font, gradient, mouse};

const fn rgb(hex: u32) -> Color {
    Color::from_rgb8((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const BG: Color = rgb(0x07080D);
pub const BAR: Color = rgb(0x0E0F15);
/// Панель поверх приложений.
pub const SURFACE: Color = rgb(0x181A20);
pub const SURFACE_HOVER: Color = rgb(0x24262D);
pub const SURFACE_SELECTED: Color = rgb(0x2D2F37);
/// Граница на непрозрачном фоне.
pub const EDGE: Color = rgb(0x2B2D34);
pub const TEXT: Color = rgb(0xF1F1F6);
pub const MUTED: Color = rgb(0xB4B7C6);
/// Единственный акцент: то, что можно нажать или что работает сейчас.
pub const ACCENT: Color = rgb(0xF5CB96);
pub const RED: Color = rgb(0xF28B96);
const INK: Color = rgb(0x1A1408);
const LINE: Color = Color { a: 0.13, ..Color::WHITE };

pub const LIGHT: Font = weight(font::Weight::Light);
pub const REGULAR: Font = weight(font::Weight::Normal);
pub const MEDIUM: Font = weight(font::Weight::Medium);
pub const BOLD: Font = weight(font::Weight::Semibold);

const fn weight(w: font::Weight) -> Font {
    Font { family: font::Family::Name("Inter"), weight: w, stretch: font::Stretch::Normal, style: font::Style::Normal }
}

// Три размера текста, часы отдельно.
pub const BIG: f32 = 26.0;
pub const BODY: f32 = 16.0;
pub const SMALL: f32 = 14.0;

const FIELD: f32 = 14.0;
const CARD: f32 = 24.0;
const BUTTON: f32 = 26.0;
/// Высота полосы и наименьшая высота всего, что нажимают.
pub const TOUCH: f32 = 44.0;
pub const ICON: f32 = 20.0;

macro_rules! icons {
    ($($name:literal)*) => {
        const ICONS: &[(&str, &[u8])] = &[$(($name, include_bytes!(concat!("../../style/icons/", $name, ".svg")))),*];
    };
}

icons!("agents" "archive" "back" "browser" "cable" "check" "chevron-down" "chevron-right" "close" "copy" "cut" "disk" "document" "download" "eye" "file" "files" "folder-open" "forward" "grid" "home" "image" "list" "lock" "menu" "mic" "more" "music" "package" "paste" "plus" "power" "reload" "rename" "search" "settings" "shield" "star" "terminal" "trash" "up" "video" "wifi");

/// Значок из `style/icons`. Незнакомое имя показывает сетку.
pub fn icon<'a, M: 'a>(name: &str, size: f32, color: Color) -> Element<'a, M> {
    let find = |n: &str| ICONS.iter().find(|(i, _)| *i == n).map(|(_, data)| *data);
    let data = find(name).or_else(|| find("grid")).expect("сетка есть всегда");
    svg(svg::Handle::from_memory(data)).width(size).height(size).style(move |_, _| svg::Style { color: Some(color) }).into()
}

/// Значок программы: у своих из общего стиля, у поставленных Linux их собственный, цветной.
pub fn app_icon<'a, M: 'a>(app: &crate::apps::App, size: f32, color: Color) -> Element<'a, M> {
    match &app.picture {
        Some(p) if p.extension().is_some_and(|e| e == "svg") => svg(svg::Handle::from_path(p)).width(size).height(size).into(),
        Some(p) => iced::widget::image(iced::widget::image::Handle::from_path(p)).width(size).height(size).into(),
        None => icon(&app.icon, size, color),
    }
}

pub fn title<'a, M: 'a>(s: impl text::IntoFragment<'a>) -> Element<'a, M> {
    text(s).size(BODY).font(BOLD).color(TEXT).into()
}

pub fn body<'a, M: 'a>(s: impl text::IntoFragment<'a>) -> Element<'a, M> {
    text(s).size(BODY).font(REGULAR).color(TEXT).into()
}

pub fn small<'a, M: 'a>(s: impl text::IntoFragment<'a>) -> Element<'a, M> {
    text(s).size(SMALL).font(REGULAR).color(MUTED).into()
}

pub fn card<'a, M: 'a>(content: impl Into<Element<'a, M>>) -> container::Container<'a, M> {
    container(content).padding(22).width(Length::Fill).style(|_| container::Style {
        background: Some(Background::Gradient(
            gradient::Linear::new(iced::Radians(2.6)).add_stop(0.0, Color { a: 0.13, ..Color::WHITE }).add_stop(1.0, Color { a: 0.06, ..Color::WHITE }).into(),
        )),
        border: border::rounded(CARD).width(1).color(LINE),
        ..container::Style::default()
    })
}

/// Строка «название — значение».
pub fn fact<'a, M: 'a>(name: &'a str, value: impl text::IntoFragment<'a>) -> Element<'a, M> {
    row![container(small(name)).width(110), container(body(value)).width(Length::Fill)].spacing(12).align_y(Alignment::Start).into()
}

pub fn divider<'a, M: 'a>() -> Element<'a, M> {
    container(text("")).width(Length::Fill).height(1).style(|_| container::Style { background: Some(LINE.into()), ..container::Style::default() }).into()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    /// Главное действие.
    Accent,
    Glass,
    Danger,
    /// Строка списка.
    Row { selected: bool },
    /// Большая кнопка-карточка: приложение.
    Tile,
}

pub fn press<'a, M: Clone + 'a>(content: impl Into<Element<'a, M>>, look: Look, msg: Option<M>) -> button::Button<'a, M> {
    let (padding, radius) = match look {
        Look::Row { .. } => (Padding::from([11, 14]), FIELD),
        Look::Tile => (Padding::from([18, 20]), CARD),
        _ => (Padding::from([13, 24]), BUTTON),
    };
    button(content).padding(padding).on_press_maybe(msg).style(move |_: &Theme, status| {
        let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
        let fade = if status == button::Status::Disabled { 0.45 } else { 1.0 };
        let white = |a: f32| Color { a, ..Color::WHITE };
        let (bg, fg, line) = match look {
            Look::Accent => (Color { a: if hover { 1.0 } else { 0.92 } * fade, ..ACCENT }, INK, Color::TRANSPARENT),
            Look::Danger => (Color { a: if hover { 1.0 } else { 0.92 } * fade, ..RED }, INK, Color::TRANSPARENT),
            Look::Glass | Look::Tile => (white(if hover { 0.16 } else { 0.08 } * fade), TEXT, LINE),
            Look::Row { selected } => (white(if selected { 0.12 } else if hover { 0.08 } else { 0.0 }), TEXT, Color::TRANSPARENT),
        };
        button::Style {
            background: Some(bg.into()),
            text_color: Color { a: if let Look::Row { .. } = look { 1.0 } else { fade }, ..fg },
            border: border::rounded(radius).width(1).color(line),
            ..button::Style::default()
        }
    })
}

/// Узкая прокрутка.
pub fn thin() -> iced::widget::scrollable::Direction {
    iced::widget::scrollable::Direction::Vertical(iced::widget::scrollable::Scrollbar::new().width(6).scroller_width(6))
}

/// Кнопка, которую держат. Обычная срабатывает только после отпускания.
pub fn hold<'a, M: 'a>(s: &'a str, on: bool) -> Element<'a, M> {
    container(text(s).size(BODY).font(MEDIUM).color(INK))
        .center_x(124)
        .padding([13, 0])
        .style(move |_| container::Style {
            background: Some(ACCENT.into()),
            border: border::rounded(BUTTON).width(if on { 4 } else { 0 }).color(TEXT),
            ..container::Style::default()
        })
        .into()
}

pub fn label<'a, M: 'a>(s: &'a str) -> Element<'a, M> {
    text(s).size(BODY).font(MEDIUM).into()
}

pub fn input_style(_: &Theme, status: iced::widget::text_input::Status) -> iced::widget::text_input::Style {
    let focused = matches!(status, iced::widget::text_input::Status::Focused { .. });
    iced::widget::text_input::Style {
        background: Color { a: 0.28, ..Color::BLACK }.into(),
        border: border::rounded(FIELD).width(1).color(if focused { ACCENT } else { LINE }),
        icon: MUTED,
        placeholder: MUTED,
        value: TEXT,
        selection: Color { a: 0.35, ..ACCENT },
    }
}

struct Ring {
    share: f32,
}

impl<M> canvas::Program<M> for Ring {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut f = canvas::Frame::new(renderer, bounds.size());
        let c = f.center();
        let r = bounds.width.min(bounds.height) / 2.0 - 4.0;
        f.stroke(&canvas::Path::circle(c, r), canvas::Stroke::default().with_width(5.0).with_color(Color { a: 0.12, ..Color::WHITE }));
        let share = self.share.clamp(0.0, 1.0);
        if share > 0.004 {
            let from = -std::f32::consts::FRAC_PI_2;
            let arc = canvas::Path::new(|p| {
                p.arc(canvas::path::Arc { center: c, radius: r, start_angle: iced::Radians(from), end_angle: iced::Radians(from + share * std::f32::consts::TAU) })
            });
            let color = if share > 0.9 { RED } else { ACCENT };
            f.stroke(&arc, canvas::Stroke::default().with_width(5.0).with_color(color).with_line_cap(canvas::LineCap::Round));
        }
        vec![f.into_geometry()]
    }
}

pub fn ring<'a, M: 'a>(name: &'a str, share: f32, note: String) -> Element<'a, M> {
    let percent = text(format!("{:.0}%", share.clamp(0.0, 1.0) * 100.0)).size(BIG).font(LIGHT).color(TEXT);
    let dial = iced::widget::stack![Canvas::new(Ring { share }).width(116).height(116), container(percent).center(116)];
    card(column![title(name), dial, small(note)].spacing(14).align_x(Alignment::Center).width(Length::Fill)).into()
}

/// Уровень Wi-Fi: четыре столбика.
struct Bars(u8);

impl<M> canvas::Program<M> for Bars {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut f = canvas::Frame::new(renderer, bounds.size());
        for i in 0..4u8 {
            let h = 5.0 + 3.5 * i as f32;
            let on = self.0 > [0, 30, 55, 75][i as usize];
            let bar = canvas::Path::rounded_rectangle(Point::new(i as f32 * 5.5, bounds.height - h), iced::Size::new(3.5, h), 1.5.into());
            f.fill(&bar, Color { a: if on { 1.0 } else { 0.25 }, ..TEXT });
        }
        vec![f.into_geometry()]
    }
}

pub fn bars<'a, M: 'a>(signal: u8) -> Element<'a, M> {
    Canvas::new(Bars(signal)).width(20).height(16).into()
}

struct Lock;

impl<M> canvas::Program<M> for Lock {
    type State = ();

    fn draw(&self, _: &(), renderer: &Renderer, _: &Theme, bounds: Rectangle, _: mouse::Cursor) -> Vec<canvas::Geometry> {
        let mut f = canvas::Frame::new(renderer, bounds.size());
        f.translate(Vector::new(1.0, 1.0));
        f.fill(&canvas::Path::rounded_rectangle(Point::new(0.0, 6.0), iced::Size::new(12.0, 8.5), 2.0.into()), MUTED);
        let bow = canvas::Path::new(|p| {
            p.move_to(Point::new(3.0, 6.5));
            p.line_to(Point::new(3.0, 4.0));
            p.bezier_curve_to(Point::new(3.0, 0.0), Point::new(9.0, 0.0), Point::new(9.0, 4.0));
            p.line_to(Point::new(9.0, 6.5));
        });
        f.stroke(&bow, canvas::Stroke::default().with_width(1.6).with_color(MUTED));
        vec![f.into_geometry()]
    }
}

pub fn lock<'a, M: 'a>() -> Element<'a, M> {
    Canvas::new(Lock).width(14).height(17).into()
}

/// Фон: тёплое и холодное пятна света на тёмном. Шум убирает полосы.
pub fn backdrop(w: u32, h: u32) -> iced::widget::image::Handle {
    let spots = [
        (0.10, 0.30, 0.55, [154.0, 132.0, 80.0], 0.42),
        (0.95, 0.42, 0.62, [46.0, 104.0, 168.0], 0.52),
        (0.05, 0.95, 0.42, [154.0, 132.0, 80.0], 0.18),
        (0.85, 1.00, 0.45, [46.0, 104.0, 168.0], 0.26),
    ];
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    let mut seed = 0x9E37_79B9u32;
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = [7.0, 8.0, 13.0];
            for (sx, sy, r, color, power) in spots {
                let d = ((u - sx).powi(2) + ((v - sy) * 0.7).powi(2)).sqrt() / r;
                let t = (1.0 - d).max(0.0);
                let a = t * t * (3.0 - 2.0 * t) * power;
                for i in 0..3 {
                    c[i] += (color[i] - c[i]) * a;
                }
            }
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let noise = (seed & 0xFF) as f32 / 255.0;
            px.extend(c.map(|v: f32| (v + noise) as u8));
            px.push(255);
        }
    }
    iced::widget::image::Handle::from_rgba(w, h, px)
}

pub fn theme() -> Theme {
    Theme::custom("AgOS", iced::theme::Palette { background: BG, text: TEXT, primary: ACCENT, success: ACCENT, warning: ACCENT, danger: RED })
}

pub const FONTS: [&[u8]; 4] = [
    include_bytes!("../fonts/Inter-Light.ttf"),
    include_bytes!("../fonts/Inter-Regular.ttf"),
    include_bytes!("../fonts/Inter-Medium.ttf"),
    include_bytes!("../fonts/Inter-SemiBold.ttf"),
];

#[cfg(test)]
mod tests {
    use super::*;

    const CSS: &str = include_str!("../../style/agos.css");

    fn css(name: &str) -> &'static str {
        let at = CSS.find(&format!("--agos-{name}:")).unwrap_or_else(|| panic!("нет --agos-{name}"));
        CSS[at..].split_once(':').unwrap().1.split_once(';').unwrap().0.trim()
    }

    #[test]
    fn colors_match_the_shared_style() {
        let all = [("bg", BG), ("bar", BAR), ("surface", SURFACE), ("surface-hover", SURFACE_HOVER), ("surface-selected", SURFACE_SELECTED), ("line", EDGE), ("text", TEXT), ("muted", MUTED), ("accent", ACCENT), ("on-accent", INK), ("danger", RED)];
        for (name, color) in all {
            let hex = u32::from_str_radix(css(name).trim_start_matches('#'), 16).unwrap();
            assert_eq!(rgb(hex), color, "{name}");
        }
        assert_eq!(css("glass-line"), format!("rgba(255, 255, 255, {})", LINE.a));
    }

    #[test]
    fn sizes_match_the_shared_style() {
        for (name, size) in [("size-big", BIG), ("size-body", BODY), ("size-small", SMALL), ("radius-field", FIELD), ("radius-card", CARD), ("radius-button", BUTTON), ("touch", TOUCH), ("icon", ICON)] {
            assert_eq!(css(name), format!("{size}px"), "{name}");
        }
    }

    #[test]
    fn every_icon_file_is_built_in() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../style/icons");
        let mut files: Vec<_> = std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().file_name().into_string().unwrap()).collect();
        files.sort();
        assert_eq!(files, ICONS.iter().map(|(n, _)| format!("{n}.svg")).collect::<Vec<_>>());
    }
}
