//! Выбранный вид (ADR 0065) для окон на iced: «Агенты» и «Программы».
//!
//! Обычный вид задают числа в `ui.rs`, они же сверяются с `style/agos.css`.
//! Здесь то, что выбрал человек или ИИ: читается из `look.json` тем же разбором, что и у экрана.

use crate::look;
use iced::{Color, Font};
use serde_json::{Value, json};
use std::sync::{LazyLock, RwLock};

#[derive(Clone, Copy, PartialEq)]
struct Set {
    colors: [Color; 12],
    family: &'static str,
    corners: f32,
    scale: f32,
}

/// Имена из `look::window_colors` и обычные цвета в том же порядке.
const NAMES: [(&str, Color); 12] = [
    ("bg", super::BG), ("bar", super::BAR), ("surface", super::SURFACE), ("surface-hover", super::SURFACE_HOVER),
    ("surface-selected", super::SURFACE_SELECTED), ("line", super::EDGE), ("text", super::TEXT), ("muted", super::MUTED),
    ("accent", super::ACCENT), ("on-accent", super::INK), ("danger", super::RED), ("field", super::BG),
];
const USUAL: Set = Set { colors: [Color::BLACK; 12], family: "Exo 2", corners: 1.0, scale: 1.0 };

static NOW: LazyLock<RwLock<Set>> = LazyLock::new(|| RwLock::new(read(&saved())));

fn saved() -> Value {
    let home = std::env::var_os("HOME").map_or_else(|| "/home/agos".into(), std::path::PathBuf::from);
    let text = std::fs::read(home.join(".config/agos/look.json")).unwrap_or_default();
    let saved: Value = serde_json::from_slice(&text).unwrap_or_else(|_| json!({}));
    if saved.as_object().is_none_or(|o| o.is_empty()) {
        return json!({});
    }
    look::apply(&json!({}), &saved).unwrap_or_else(|_| json!({}))
}

fn read(look: &Value) -> Set {
    let chosen = look::window_colors(look);
    let colors = NAMES.map(|(name, usual)| {
        chosen.iter().find(|c| c.0 == name).and_then(|c| look::rgb(&c.1)).map_or(usual, |c| Color::from_rgb8(c[0], c[1], c[2]))
    });
    // `Font` хочет вечную строку. Повторно то же имя не выделяется.
    static SEEN: RwLock<Vec<&'static str>> = RwLock::new(Vec::new());
    let family = look["font"].as_str().map_or(USUAL.family, |name| {
        let mut seen = SEEN.write().unwrap_or_else(|e| e.into_inner());
        seen.iter().find(|s| **s == name).copied().unwrap_or_else(|| {
            let kept: &'static str = String::from(name).leak();
            seen.push(kept);
            kept
        })
    });
    Set { colors, family, corners: look["corners"].as_f64().map_or(1.0, |c| c as f32 / 24.0), scale: look["text_size"].as_f64().unwrap_or(1.0) as f32 }
}

/// Перечитать вид. Окно зовёт это по таймеру.
pub fn refresh() {
    let new = read(&saved());
    let mut now = NOW.write().unwrap_or_else(|e| e.into_inner());
    if *now != new {
        *now = new;
    }
}

fn now() -> Set {
    *NOW.read().unwrap_or_else(|e| e.into_inner())
}

macro_rules! colors {
    ($($name:ident $at:literal)*) => { $(pub fn $name() -> Color { now().colors[$at] })* };
}
colors!(bg 0 bar 1 surface 2 surface_hover 3 surface_selected 4 edge 5 text 6 muted 7 accent 8 ink 9 red 10);

/// Наложение поверх фона: белое на тёмном, тёмное на светлом.
pub fn veil(alpha: f32) -> Color {
    Color { a: alpha, ..text() }
}

pub fn line() -> Color {
    veil(0.13)
}

/// Углубление под поле ввода.
pub fn shade() -> Color {
    let bg = bg();
    let pale = bg.r * 0.3 + bg.g * 0.6 + bg.b * 0.1 > 0.45;
    Color { a: if pale { 0.05 } else { 0.28 }, ..Color::BLACK }
}

pub fn field() -> f32 {
    super::FIELD * now().corners
}

pub fn card() -> f32 {
    super::CARD * now().corners
}

pub fn button() -> f32 {
    super::BUTTON * now().corners
}

/// Крупность всего окна.
pub fn scale() -> f32 {
    now().scale
}

macro_rules! fonts {
    ($($name:ident $weight:ident)*) => { $(pub fn $name() -> Font { Font { family: iced::font::Family::Name(now().family), ..super::$weight } })* };
}
fonts!(light LIGHT regular REGULAR medium MEDIUM bold BOLD);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn usual_look_stays_and_a_theme_changes_it() {
        let usual = read(&json!({}));
        assert_eq!((usual.colors[0], usual.colors[8], usual.corners, usual.scale), (super::super::BG, super::super::ACCENT, 1.0, 1.0));
        let paper = read(&look::apply(&json!({}), &json!({"theme": "paper", "corners": 12, "font": "DejaVu Sans"})).unwrap());
        assert!(paper.colors[0].r > 0.9 && paper.colors[6].r < 0.2);
        assert_eq!((paper.corners, paper.family), (0.5, "DejaVu Sans"));
    }
}
