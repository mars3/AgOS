//! Вид экрана как данные (ADR 0065): цвета, фон, шрифт, раскладка и виджеты по готовым лекалам.
//!
//! ИИ не пишет код экрана. Он присылает заплатку JSON, здесь она проверяется и сливается с тем, что есть.
//! Хранится только отличие от обычного вида, поэтому «сбросить» значит взять пустой объект.
//! Файл общий: его берут служба инструментов (проверить до вопроса), ИИ (слова цветов) и экран (нарисовать).
//! Что можно менять, словами для любого ИИ: `shell/src/interface.md`.

use serde_json::{Map, Value, json};

/// Описание для ИИ, один текст на всех.
pub const GUIDE: &str = include_str!("interface.md");

/// Обычные цвета из `style/agos.css` (сверяет тест). Отсюда считаются недостающие.
pub const DEFAULTS: &[(&str, &str)] = &[
    ("background", "#07080d"),
    ("bar", "#0e0f15"),
    ("surface", "#181a20"),
    ("text", "#f1f1f6"),
    ("muted", "#b4b7c6"),
    ("accent", "#f5cb96"),
];

const DARK_TEXT: &str = "#15161c";
const DARK_MUTED: &str = "#44475a";
const GLOW: [&str; 2] = ["#9a8450", "#2e68a8"];

/// Готовые темы: фон, акцент и два пятна света. Остальное считается от фона.
pub const THEMES: &[(&str, &str, &str, &str, [&str; 2])] = &[
    ("agos", "обычная тёмная", "#07080d", "#f5cb96", GLOW),
    ("ocean", "океан", "#06121c", "#7fd1f0", ["#1f6f8b", "#2b4c9b"]),
    ("forest", "лес", "#08120c", "#a6dc8b", ["#4d7c3a", "#1f6f63"]),
    ("graphite", "графит", "#101113", "#d9dbe3", ["#3a3c45", "#2a2c33"]),
    ("sunset", "закат", "#160b10", "#ffb08a", ["#b0552f", "#7a3a8c"]),
    ("paper", "светлая", "#f4f1ea", "#8a4b12", ["#e8cfa0", "#b9d3ee"]),
];

/// Блоки домашнего экрана, которые есть всегда. Виджеты добавляются к ним своими id.
pub const BLOCKS: &[&str] = &["clock", "apps", "disks", "rings", "computer", "network", "power"];
/// Без них человек не подключит сеть и не выключит компьютер: убрать их нельзя.
const KEPT: &[&str] = &["network", "power"];
pub const KINDS: &[&str] = &["note", "list", "number", "progress", "countdown", "clock", "buttons", "picture"];

const MAX_WIDGETS: usize = 12;
const MAX_TEXT: usize = 600;

/// Цвета словами. Основа слова и оттенок.
const NAMES: &[(&str, &str)] = &[
    ("красн", "#f28b96"), ("алый", "#ff5c6c"), ("оранж", "#ffab5e"), ("желт", "#f5d76e"), ("золот", "#f5cb96"),
    ("зелен", "#8fd98a"), ("салатов", "#b8e86b"), ("бирюз", "#5fd6c4"), ("голуб", "#7fc8f5"), ("син", "#6ea2f5"),
    ("фиолет", "#b69cf5"), ("сиренев", "#c9a8f0"), ("розов", "#f5a0cb"), ("коричнев", "#c99a73"), ("бел", "#ffffff"),
    ("черн", "#000000"), ("сер", "#9a9ca8"), ("бежев", "#e8dcc4"),
    ("red", "#f28b96"), ("orange", "#ffab5e"), ("yellow", "#f5d76e"), ("gold", "#f5cb96"), ("green", "#8fd98a"),
    ("teal", "#5fd6c4"), ("cyan", "#7fc8f5"), ("blue", "#6ea2f5"), ("purple", "#b69cf5"), ("violet", "#b69cf5"),
    ("pink", "#f5a0cb"), ("brown", "#c99a73"), ("white", "#ffffff"), ("black", "#000000"), ("gray", "#9a9ca8"), ("grey", "#9a9ca8"),
];

type Res<T> = Result<T, String>;

pub fn rgb(hex: &str) -> Option<[u8; 3]> {
    let h = hex.strip_prefix('#')?;
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let at = |i| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([at(0)?, at(2)?, at(4)?])
}

fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

fn mix(a: &str, b: &str, share: f32) -> String {
    let (a, b) = (rgb(a).unwrap_or_default(), rgb(b).unwrap_or_default());
    hex([0, 1, 2].map(|i| (f32::from(a[i]) + (f32::from(b[i]) - f32::from(a[i])) * share).round() as u8))
}

fn light(c: &str) -> f32 {
    let one = |v: u8| {
        let v = f32::from(v) / 255.0;
        if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    };
    let c = rgb(c).unwrap_or_default();
    0.2126 * one(c[0]) + 0.7152 * one(c[1]) + 0.0722 * one(c[2])
}

/// Отношение яркостей по WCAG: от 1 (не видно) до 21 (чёрное на белом).
pub fn contrast(a: &str, b: &str) -> f32 {
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// «#336699», «синий», «тёмно-синим», «light green». Слово в любом падеже.
pub fn color(said: &str) -> Option<String> {
    let s = said.trim().to_lowercase().replace('ё', "е");
    if rgb(&s).is_some() {
        return Some(s);
    }
    let (shade, name) = ["темно", "светло", "dark", "light"].iter().find_map(|p| Some((*p, s.strip_prefix(p)?.trim_start_matches(['-', ' '])))).unwrap_or(("", &s));
    // «Сер» это и «сервер»: после основы только окончание прилагательного.
    let ending = |rest: &str| rest.chars().count() <= 3 && rest.chars().all(|c| "аеийоуыэюяхгмь".contains(c));
    let found = NAMES.iter().find(|n| name == n.0 || !n.0.is_ascii() && name.strip_prefix(n.0).is_some_and(ending))?.1;
    Some(match shade {
        "темно" | "dark" => mix(found, "#000000", 0.55),
        "светло" | "light" => mix(found, "#ffffff", 0.55),
        _ => found.into(),
    })
}

/// Цвет фона: названный без оттенка берётся глубоким, иначе на ярком ничего не прочитать.
fn backdrop_color(said: &str) -> Option<String> {
    let found = color(said)?;
    let s = said.to_lowercase();
    let exact = s.starts_with('#') || ["бел", "черн", "бежев", "темно", "тёмно", "светло", "white", "black", "dark", "light"].iter().any(|p| s.trim().starts_with(p));
    Some(if exact { found } else { mix(&found, "#000000", 0.82) })
}

/// Действующий цвет: заданный или обычный.
pub fn used(look: &Value, name: &str) -> String {
    look["colors"][name].as_str().map_or_else(|| DEFAULTS.iter().find(|d| d.0 == name).map_or("#000000", |d| d.1).into(), Into::into)
}

/// Цвета окон программ под выбранные: имена как в `style/agos.css`. Пусто: вид обычный.
pub fn window_colors(look: &Value) -> Vec<(&'static str, String)> {
    if look["colors"].as_object().is_none_or(|c| c.is_empty()) {
        return Vec::new();
    }
    let [bg, bar, surface, text, muted, accent] = ["background", "bar", "surface", "text", "muted", "accent"].map(|n| used(look, n));
    let pale = light(&bg) > light(&text);
    let on_accent = if contrast(&accent, "#14120c") >= contrast(&accent, "#ffffff") { "#14120c" } else { "#ffffff" };
    vec![
        ("surface-hover", mix(&surface, &text, 0.07)),
        ("surface-selected", mix(&surface, &text, 0.13)),
        ("field", mix(&bg, &text, 0.03)),
        ("line", mix(&bg, &text, 0.16)),
        ("accent-hover", mix(&accent, &text, 0.2)),
        ("on-accent", on_accent.into()),
        // Светлый фон: обычный красный на нём не читается.
        ("danger", if pale { "#a8323e" } else { "#f28b96" }.into()),
        ("bg", bg),
        ("bar", bar),
        ("surface", surface),
        ("text", text),
        ("muted", muted),
        ("accent", accent),
    ]
}

/// Цвета, шрифт и скругления, которые отличаются от `style/agos.css`.
fn window_values(look: &Value) -> Vec<(String, String)> {
    let mut all: Vec<(String, String)> = window_colors(look).into_iter().map(|(n, v)| (n.into(), v)).collect();
    if let Some(font) = look["font"].as_str() {
        all.push(("font".into(), format!("\"{font}\"")));
    }
    if let Some(corners) = look["corners"].as_f64() {
        for (name, usual) in [("field", 14.0), ("card", 24.0), ("button", 26.0)] {
            all.push((format!("radius-{name}"), format!("{}px", (usual * corners / 24.0).round())));
        }
    }
    if let Some(scale) = look["text_size"].as_f64() {
        for (name, usual) in [("big", 26.0), ("body", 16.0), ("small", 14.0)] {
            all.push((format!("size-{name}"), format!("{}px", (usual * scale).round())));
        }
    }
    all
}

/// Добавка к стилю окна браузера. Пустая строка: вид обычный.
pub fn browser_css(look: &Value) -> String {
    let values = window_values(look);
    if values.is_empty() {
        return String::new();
    }
    let mut css: String = values.iter().map(|(n, v)| format!("  --agos-{n}: {v} !important;\n")).collect();
    if values.iter().any(|(n, v)| n == "bg" && light(v) > 0.4) {
        css.push_str("  color-scheme: light !important;\n");
    }
    format!(":root {{\n{css}}}\n")
}

/// То же для тёмных по умолчанию страниц самого браузера. Чужих сайтов не касается.
pub fn pages_css(look: &Value) -> String {
    let css = browser_css(look);
    if css.is_empty() { css } else { format!("@-moz-document url-prefix(\"about:\"), url-prefix(\"chrome:\") {{\n{css}}}\n") }
}

/// Замены для темы «Файлов»: `files/theme/theme.toml` пишет имена в `@…@`.
pub fn files_sed(look: &Value) -> String {
    window_values(look).iter().map(|(n, v)| format!("s|@{n}@|{}|g\n", v.trim_matches('"').trim_end_matches("px"))).collect()
}

/// Пятна света на фоне.
pub fn glow(look: &Value) -> [String; 2] {
    let w = &look["wallpaper"];
    [w["warm"].as_str().unwrap_or(GLOW[0]).into(), w["cool"].as_str().unwrap_or(GLOW[1]).into()]
}

fn plain(text: &str, max: usize) -> Res<String> {
    let hidden = |c: char| c != '\n' && c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let t: String = text.replace("\r\n", "\n").chars().filter(|c| !hidden(*c)).collect();
    let t = t.trim();
    if t.chars().count() > max { Err(format!("Слишком длинно: можно до {max} знаков")) } else { Ok(t.into()) }
}

fn number(v: &Value, name: &str, from: f64, to: f64) -> Res<f64> {
    let n = v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().trim_end_matches('%').replace(',', ".").parse().ok()));
    n.filter(|n| *n >= from && *n <= to).ok_or_else(|| format!("«{name}»: нужно число от {from} до {to}"))
}

fn integer(v: &Value, name: &str, from: u32, to: u32) -> Res<Value> {
    Ok(json!(number(v, name, f64::from(from), f64::from(to))?.round() as i64))
}

fn text_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

/// Дата `2027-01-31`.
pub fn date(s: &str) -> Option<(i64, u32, u32)> {
    let mut parts = s.split('-');
    let (y, m, d) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    let leap = y % 4 == 0 && y % 100 != 0 || y % 400 == 0;
    let long = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    (parts.next().is_none() && (1970..=2200).contains(&y) && (1..=12).contains(&m) && d >= 1 && d <= long[m as usize - 1]).then_some((y, m, d))
}

/// Дата словами и цифрами: «2027-06-01», «01.06», «06-01», «1 июня», «первое июня 2027».
/// Без года, а также когда `keep_year` ложно, берётся ближайшая такая дата не раньше `today`.
pub fn spoken_date(said: &str, today: i64, keep_year: bool) -> Option<String> {
    const MONTHS: [&str; 12] = ["янв", "фев", "мар", "апр", "ма", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];
    const DAYS: [&str; 10] = ["перв", "втор", "трет", "четверт", "пят", "шест", "седьм", "восьм", "девят", "десят"];
    let s = said.trim().to_lowercase().replace('ё', "е");
    let words: Vec<&str> = s.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let numbers: Vec<i64> = words.iter().filter_map(|w| w.trim_end_matches(|c: char| !c.is_ascii_digit()).parse().ok()).collect();
    // «Марта» начинается и с «ма», поэтому март ищется раньше мая.
    let named = words.iter().find_map(|w| MONTHS.iter().position(|m| if *m == "ма" { ["май", "мая", "мае"].contains(w) } else { w.starts_with(m) }));
    let year = numbers.iter().copied().find(|n| *n >= 1970);
    let short: Vec<i64> = numbers.iter().copied().filter(|n| *n < 1970).collect();
    let (month, dom) = if let Some(m) = named {
        let spoken = words.iter().find_map(|w| DAYS.iter().position(|d| w.starts_with(d))).map(|i| i as i64 + 1);
        (m as i64 + 1, short.first().copied().or(spoken)?)
    } else if let [a, b] = short[..] {
        // С годом впереди идёт месяц и день, точками пишут день и месяц.
        if s.contains('.') { (b, a) } else { (a, b) }
    } else {
        return None;
    };
    let build = |y: i64| {
        let text = format!("{y:04}-{month:02}-{dom:02}");
        date(&text).map(|(y, m, d)| (day(y, m, d), text))
    };
    if let Some(y) = year.filter(|_| keep_year) {
        return build(y).map(|d| d.1);
    }
    let from = 1970 + today / 366;
    (from..from + 12).filter_map(build).find(|d| d.0 >= today).map(|d| d.1)
}

/// Сегодняшний номер дня по UTC.
pub fn today() -> i64 {
    (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs()) / 86_400) as i64
}

/// Номер дня от 1970-01-01.
pub fn day(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let (era, m, d) = (y.div_euclid(400), i64::from(m), i64::from(d));
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// Адрес для кнопки: только https и обычный сайт.
fn site(said: &str) -> Res<String> {
    let s = said.trim();
    let s = s.strip_prefix("https://").unwrap_or(s);
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let fine = host.contains('.') && !s.contains(['@', ' ', '"', '\\', '<', '>']) && host.chars().all(|c| c.is_alphanumeric() || c == '.' || c == '-') && s.len() <= 500;
    if fine { Ok(format!("https://{s}")) } else { Err(format!("Это не похоже на адрес сайта: {said}")) }
}

/// Картинка только из папки человека.
fn picture(path: &str) -> Res<String> {
    let path = path.strip_prefix("~/").map_or_else(|| path.to_string(), |rest| format!("/home/agos/{rest}"));
    let kind = [".png", ".jpg", ".jpeg", ".ppm"].iter().any(|e| path.to_lowercase().ends_with(e));
    if kind && path.starts_with("/home/agos/") && !path.split('/').any(|p| p == "..") && path.len() <= 300 && !path.contains(['?', '#', '%', '\n']) {
        Ok(path)
    } else {
        Err("Картинка должна быть файлом png или jpg из папки человека".into())
    }
}

fn strings(v: &Value) -> Vec<String> {
    match v {
        Value::Array(all) => all.iter().map(text_of).filter(|s| !s.trim().is_empty()).collect(),
        Value::String(s) => s.split(['\n', ';', ',']).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect(),
        _ => vec![],
    }
}

/// Один виджет по лекалу. Лишнего не берём: что не из лекала, того на экране нет.
fn widget(v: &Value, old: Option<&Value>) -> Res<Value> {
    let Some(v) = v.as_object() else { return Err("Виджет это объект с полями kind и title".into()) };
    let mut all = old.and_then(Value::as_object).cloned().unwrap_or_default();
    all.extend(v.clone());
    let kind = all.get("kind").and_then(Value::as_str).unwrap_or("note").to_string();
    if !KINDS.contains(&kind.as_str()) {
        return Err(format!("Такого лекала нет: {kind}. Есть: {}", KINDS.join(", ")));
    }
    let get = |name: &str| all.get(name).map(text_of).unwrap_or_default();
    let title = plain(&get("title"), 60)?;
    let mut out = Map::from_iter([("kind".to_string(), json!(kind)), ("title".to_string(), json!(title))]);
    if let Some(column) = all.get("column").and_then(Value::as_str) {
        if !["left", "right"].contains(&column) {
            return Err("«column»: left или right".into());
        }
        out.insert("column".into(), column.into());
    }
    let mut put = |name: &str, value: Value| out.insert(name.into(), value);
    match kind.as_str() {
        "note" => {
            let text = plain(&get("text"), MAX_TEXT)?;
            if text.is_empty() && title.is_empty() {
                return Err("Пустую заметку показывать незачем: дайте title или text".into());
            }
            put("text", text.into());
        }
        "list" => {
            let items = strings(all.get("items").or_else(|| all.get("text")).unwrap_or(&Value::Null));
            if items.is_empty() || items.len() > 12 {
                return Err("В списке от 1 до 12 строк (items)".into());
            }
            put("items", items.iter().map(|i| plain(i, 120)).collect::<Res<Vec<_>>>()?.into());
        }
        "number" => {
            put("value", plain(&get("value"), 20)?.into());
            put("caption", plain(&get("caption"), 120)?.into());
        }
        "progress" => {
            put("share", integer(all.get("share").unwrap_or(&Value::Null), "share", 0, 100)?);
            put("caption", plain(&get("caption"), 120)?.into());
        }
        "countdown" => {
            let when = get("date");
            let found = spoken_date(&when, today(), true).ok_or_else(|| format!("«date»: дата вида 2027-01-31, а получено «{}»", when.chars().take(40).collect::<String>()))?;
            put("date", found.into());
        }
        "clock" => {
            let hours = number(all.get("utc").unwrap_or(&Value::Null), "utc", -12.0, 14.0)?;
            put("utc", json!(hours));
        }
        "buttons" => {
            let apps = strings(all.get("apps").unwrap_or(&Value::Null));
            let sites = strings(all.get("sites").unwrap_or(&Value::Null));
            if apps.len() + sites.len() == 0 || apps.len() + sites.len() > 8 {
                return Err("Кнопок от 1 до 8: apps (названия программ) и sites (адреса)".into());
            }
            put("apps", apps.iter().map(|a| plain(a, 60)).collect::<Res<Vec<_>>>()?.into());
            put("sites", sites.iter().map(|s| site(s)).collect::<Res<Vec<_>>>()?.into());
        }
        _ => {
            put("path", picture(&get("path"))?.into());
        }
    }
    Ok(out.into())
}

fn slug(look: &Value) -> String {
    let taken: Vec<&str> = widgets(look).iter().filter_map(|w| w["id"].as_str()).collect();
    (1..).map(|n| format!("w{n}")).find(|id| !taken.contains(&id.as_str())).unwrap_or_default()
}

pub fn widgets(look: &Value) -> &[Value] {
    look["widgets"].as_array().map_or(&[], Vec::as_slice)
}

/// Виджет по id или по заголовку, без оглядки на большие буквы.
fn find_widget(look: &Value, said: &str) -> Option<usize> {
    let said = said.trim().to_lowercase().replace('ё', "е");
    let same = |v: &Value| v.as_str().is_some_and(|s| s.to_lowercase().replace('ё', "е") == said);
    let exact = widgets(look).iter().position(|w| same(&w["id"])).or_else(|| widgets(look).iter().position(|w| same(&w["title"])));
    exact.or_else(|| {
        // «Убери виджет покупок» это «Покупки»: сравниваются начала слов, и подходить должен один.
        let stems = |s: &str| -> Vec<String> {
            s.to_lowercase().replace('ё', "е").split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() >= 4 && !["виджет", "виджета", "список", "списка", "списком"].contains(w)).map(|w| w.chars().take(5).collect()).collect()
        };
        let wanted = stems(&said);
        let mut found = widgets(look).iter().enumerate().filter(|(_, w)| {
            let title = stems(w["title"].as_str().unwrap_or(""));
            !wanted.is_empty() && wanted.iter().all(|s| title.iter().any(|t| t == s))
        });
        found.next().filter(|_| found.next().is_none()).map(|(i, _)| i)
    })
}

/// Блоки по колонкам: как задано, иначе как обычно. Виджеты без места встают в конец своей колонки.
pub fn columns(look: &Value) -> [Vec<String>; 2] {
    let given = |side: &str| look["layout"][side].as_array().map(|a| a.iter().map(text_of).collect::<Vec<_>>());
    let usual: [&[&str]; 2] = [&["clock", "apps", "disks", "rings", "computer"], &["network", "power"]];
    let mut out = [0, 1].map(|i| given(["left", "right"][i]).unwrap_or_else(|| usual[i].iter().map(|s| s.to_string()).collect()));
    let known: Vec<&str> = widgets(look).iter().filter_map(|w| w["id"].as_str()).collect();
    for column in &mut out {
        column.retain(|b| BLOCKS.contains(&b.as_str()) || known.contains(&b.as_str()));
    }
    let hidden = strings(&look["layout"]["hidden"]);
    for w in widgets(look) {
        let id = text_of(&w["id"]);
        if !out.iter().flatten().any(|b| *b == id) && !hidden.contains(&id) {
            out[usize::from(w["column"] == "right")].push(id);
        }
    }
    for kept in KEPT {
        if !out.iter().flatten().any(|b| b == kept) {
            out[1].push(kept.to_string());
        }
    }
    out
}

fn layout(look: &Value, patch: &Value) -> Res<Value> {
    let Some(patch) = patch.as_object() else { return Err("«layout»: объект с полями left, right, hidden, tiles".into()) };
    let mut out = look["layout"].as_object().cloned().unwrap_or_default();
    for (name, value) in patch {
        if value.is_null() {
            out.remove(name);
            continue;
        }
        let clean = match name.as_str() {
            "tiles" => integer(value, "tiles", 2, 6)?,
            "left" | "right" | "hidden" => {
                let mut list = strings(value);
                list.dedup();
                if let Some(odd) = list.iter().find(|b| !BLOCKS.contains(&b.as_str()) && find_widget(look, b).is_none()) {
                    return Err(format!("Такого блока нет: {odd}. Есть: {} и id виджетов", BLOCKS.join(", ")));
                }
                if name == "hidden" && list.iter().any(|b| KEPT.contains(&b.as_str())) {
                    return Err("«network» и «power» убрать нельзя: без них не подключить сеть и не выключить компьютер".into());
                }
                list.into()
            }
            _ => return Err(format!("В «layout» нет поля «{name}»")),
        };
        out.insert(name.clone(), clean);
    }
    // Спрятанное уходит из колонок, а названное в колонках перестаёт быть спрятанным.
    let hidden = strings(out.get("hidden").unwrap_or(&Value::Null));
    let listed: Vec<String> = ["left", "right"].iter().filter(|s| patch.contains_key(**s)).flat_map(|s| strings(out.get(*s).unwrap_or(&Value::Null))).collect();
    let now = columns(look);
    for (i, side) in ["left", "right"].iter().enumerate() {
        let other = ["left", "right"][1 - i];
        let mut list = out.get(*side).map_or_else(|| now[i].clone(), strings);
        if patch.contains_key("hidden") {
            list.retain(|b| !hidden.contains(b));
        }
        // Блок, переставленный в другую колонку, из этой уходит.
        if patch.contains_key(other) && !patch.contains_key(*side) {
            list.retain(|b| !listed.contains(b));
        }
        out.insert((*side).into(), list.into());
    }
    if patch.contains_key("left") || patch.contains_key("right") {
        let rest: Vec<String> = hidden.into_iter().filter(|b| !listed.contains(b)).collect();
        out.insert("hidden".into(), rest.into());
    }
    Ok(out.into())
}

fn colors(out: &mut Map<String, Value>, patch: &Value) -> Res<()> {
    let Some(patch) = patch.as_object() else { return Err("«colors»: объект, например {\"accent\": \"синий\"}".into()) };
    let mut colors = out.get("colors").and_then(Value::as_object).cloned().unwrap_or_default();
    // Новый фон тянет за собой всё, что должно на нём читаться.
    if patch.get("background").is_some_and(|v| !v.is_null()) {
        for name in ["bar", "surface", "text", "muted"] {
            colors.remove(name);
        }
    }
    for (name, value) in patch {
        if !DEFAULTS.iter().any(|d| d.0 == name) {
            return Err(format!("Такого цвета нет: {name}. Есть: background, surface, bar, text, muted, accent"));
        }
        if value.is_null() {
            colors.remove(name);
            continue;
        }
        let said = text_of(value);
        let found = if name == "background" { backdrop_color(&said) } else { color(&said) };
        colors.insert(name.clone(), found.ok_or_else(|| format!("Не знаю такого цвета: {said}"))?.into());
    }
    if let Some(mut bg) = colors.get("background").and_then(Value::as_str).map(String::from) {
        let pale = contrast(&bg, DARK_TEXT) > contrast(&bg, "#f1f1f6");
        let text = if pale { DARK_TEXT } else { "#f1f1f6" };
        let text = colors.entry("text").or_insert_with(|| text.into()).as_str().unwrap_or(text).to_string();
        // Цвет, названный словом, можно чуть сдвинуть, чтобы на нём читалось. Точный `#rrggbb` не трогаем.
        if patch.get("background").and_then(Value::as_str).is_some_and(|said| !said.trim_start().starts_with('#')) {
            let away = if pale { "#ffffff" } else { "#000000" };
            bg = (0..=10).map(|n| mix(&bg, away, n as f32 / 10.0)).find(|c| contrast(c, &text) >= 8.0).unwrap_or(bg);
            colors.insert("background".into(), bg.clone().into());
        }
        let muted = if pale { DARK_MUTED.to_string() } else { mix(&text, &bg, 0.2) };
        colors.entry("muted").or_insert_with(|| muted.into());
        colors.entry("surface").or_insert_with(|| mix(&bg, &text, 0.08).into());
        colors.entry("bar").or_insert_with(|| mix(&bg, &text, 0.04).into());
        // Акцент, который на новом фоне не виден, сдвигается к цвету текста.
        if !patch.contains_key("accent") {
            let old = colors.get("accent").and_then(Value::as_str).unwrap_or("#f5cb96").to_string();
            let seen = (0..=10).map(|n| mix(&old, &text, n as f32 / 10.0)).find(|c| contrast(c, &bg) >= 3.0);
            colors.insert("accent".into(), seen.unwrap_or(text).into());
        }
    }
    out.insert("colors".into(), colors.into());
    Ok(())
}

/// Нечитаемый экран не принимается: иначе ИИ одной ошибкой оставил бы человека без кнопок.
fn readable(look: &Value) -> Res<()> {
    let c = |name| used(look, name);
    let grounds = ["background", "surface", "bar"].map(c);
    let mut checks: Vec<(String, &str, f32, &str)> = grounds.iter().flat_map(|g| [(g.clone(), "text", 4.5, "Текст"), (g.clone(), "muted", 3.0, "Второстепенный текст"), (g.clone(), "accent", 2.5, "Акцент")]).collect();
    let w = &look["wallpaper"];
    for name in ["color", "from", "to"] {
        if let Some(under) = w[name].as_str() {
            checks.push((under.into(), "text", 3.0, "Текст на таком фоне"));
        }
    }
    match checks.iter().find(|(under, over, at_least, _)| contrast(under, &c(over)) < *at_least) {
        Some((under, over, _, what)) => Err(format!("{what} было бы не прочитать: {} на {under}. Возьмите цвета контрастнее", c(over))),
        None => Ok(()),
    }
}

fn wallpaper(patch: &Value) -> Res<Value> {
    let kind = patch["kind"].as_str().unwrap_or_else(|| if patch["path"].is_string() { "image" } else if patch["from"].is_string() { "gradient" } else if patch["color"].is_string() { "solid" } else { "glow" });
    let one = |name: &str, or: Option<&str>| -> Res<String> {
        match patch[name].as_str() {
            Some(said) => backdrop_color(said).ok_or_else(|| format!("Не знаю такого цвета: {said}")),
            None => or.map(String::from).ok_or_else(|| format!("Не хватает поля «{name}»")),
        }
    };
    // Пятна света не подложка под текст: им названный цвет берётся как есть.
    let spot = |name: &str, or: &str| match patch[name].as_str() {
        Some(said) => color(said).ok_or_else(|| format!("Не знаю такого цвета: {said}")),
        None => Ok(or.into()),
    };
    Ok(match kind {
        "glow" => json!({"kind": "glow", "warm": spot("warm", GLOW[0])?, "cool": spot("cool", GLOW[1])?}),
        "solid" => json!({"kind": "solid", "color": one("color", None)?}),
        "gradient" => {
            let from = one("from", None)?;
            json!({"kind": "gradient", "to": one("to", Some(&from))?, "from": from})
        }
        "image" => json!({"kind": "image", "path": picture(patch["path"].as_str().unwrap_or(""))?}),
        _ => return Err("«wallpaper.kind»: glow, solid, gradient или image".into()),
    })
}

/// Заплатка поверх текущего вида. Ошибка: ничего не меняется.
pub fn apply(look: &Value, patch: &Value) -> Res<Value> {
    let Some(patch) = patch.as_object() else { return Err("Изменения это объект JSON. Что в нём бывает, скажет read_interface".into()) };
    if patch.is_empty() {
        return Err("Изменения пустые".into());
    }
    let mut out = look.as_object().cloned().unwrap_or_default();
    if patch.get("reset").is_some_and(|v| v == &json!(true) || v == "true") {
        out.clear();
    }
    if let Some(theme) = patch.get("theme").and_then(Value::as_str) {
        let t = theme.trim().to_lowercase().replace('ё', "е");
        let found = THEMES.iter().find(|x| x.0 == t || x.1 == t).ok_or_else(|| format!("Такой темы нет. Есть: {}", THEMES.iter().map(|t| t.0).collect::<Vec<_>>().join(", ")))?;
        out.remove("colors");
        out.remove("wallpaper");
        if found.0 != "agos" {
            colors(&mut out, &json!({"background": found.2, "accent": found.3}))?;
            out.insert("wallpaper".into(), json!({"kind": "glow", "warm": found.4[0], "cool": found.4[1]}));
        }
    }
    // Сначала виджеты: раскладка может называть только что созданный.
    for (name, value) in patch.iter().filter(|p| matches!(p.0.as_str(), "widget" | "widgets" | "remove_widget")) {
        let mut all = out.get("widgets").and_then(Value::as_array).cloned().unwrap_or_default();
        if name == "remove_widget" {
            let said = text_of(value);
            if ["all", "все"].contains(&said.as_str()) {
                all.clear();
            } else {
                let now = Value::Object(out.clone());
                all.remove(find_widget(&now, &said).ok_or_else(|| format!("Такого виджета нет: {said}"))?);
            }
        } else {
            for new in value.as_array().cloned().unwrap_or_else(|| vec![value.clone()]) {
                let mut now = Value::Object(out.clone());
                now["widgets"] = all.clone().into();
                let named = new["id"].as_str().or(new["title"].as_str()).filter(|s| !s.trim().is_empty());
                let at = named.and_then(|n| find_widget(&now, n));
                let mut ready = widget(&new, at.map(|i| &all[i]))?;
                let asked = new["id"].as_str().filter(|id| !id.is_empty() && id.len() <= 30 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') && !BLOCKS.contains(id));
                ready["id"] = at.map(|i| all[i]["id"].clone()).unwrap_or_else(|| asked.map_or_else(|| slug(&now), Into::into).into());
                match at {
                    Some(i) => all[i] = ready,
                    None => all.push(ready),
                }
            }
        }
        if all.len() > MAX_WIDGETS {
            return Err(format!("Виджетов может быть не больше {MAX_WIDGETS}"));
        }
        out.insert("widgets".into(), all.into());
    }
    for (name, value) in patch {
        if value.is_null() {
            out.remove(name);
            continue;
        }
        let clean = match name.as_str() {
            "reset" | "theme" | "widget" | "widgets" | "remove_widget" => continue,
            "colors" => {
                colors(&mut out, value)?;
                continue;
            }
            "wallpaper" => wallpaper(value)?,
            "layout" => layout(&Value::Object(out.clone()), value)?,
            "font" => {
                let font = text_of(value);
                let fine = !font.trim().is_empty() && font.len() <= 40 && font.chars().all(|c| c.is_alphanumeric() || " -".contains(c));
                if !fine {
                    return Err("«font»: название шрифта".into());
                }
                font.trim().into()
            }
            "text_size" => json!((number(value, "text_size", 0.85, 1.35)? * 100.0).round() / 100.0),
            "corners" => integer(value, "corners", 0, 32)?,
            "gaps" => integer(value, "gaps", 4, 32)?,
            "glass" => json!((number(value, "glass", 0.0, 1.0)? * 100.0).round() / 100.0),
            "animations" => value.as_bool().ok_or("«animations»: true или false")?.into(),
            "bar" => match value.as_str() {
                Some(p @ ("top" | "bottom")) => p.into(),
                _ => return Err("«bar»: top или bottom".into()),
            },
            _ => return Err(format!("Такого в интерфейсе нет: «{name}». Что можно менять, скажет read_interface")),
        };
        out.insert(name.clone(), clean);
    }
    out.retain(|_, v| v.as_object().is_none_or(|o| !o.is_empty()) && v.as_array().is_none_or(|a| !a.is_empty()));
    let out = Value::Object(out);
    readable(&out)?;
    Ok(out)
}

/// Что меняется, словами для человека. Сами тексты виджетов сюда не идут.
pub fn summary(patch: &Value) -> String {
    let Some(patch) = patch.as_object() else { return String::new() };
    let said: Vec<&str> = patch
        .keys()
        .map(|k| match k.as_str() {
            "reset" => "вернуть обычный вид",
            "theme" => "тема",
            "colors" => "цвета",
            "wallpaper" => "фон",
            "font" => "шрифт",
            "text_size" => "размер букв",
            "corners" => "скругления",
            "gaps" => "отступы",
            "glass" => "прозрачность карточек",
            "animations" => "движение",
            "bar" => "полоса",
            "layout" => "раскладка главного экрана",
            "widget" | "widgets" => "виджет",
            "remove_widget" => "убрать виджет",
            _ => "вид экрана",
        })
        .collect();
    said.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_widget_is_found_by_the_word_a_person_says() {
        let look = patched(json!({"widget": [{"kind": "note", "title": "Список покупок", "text": "молоко"}, {"kind": "note", "title": "До отпуска", "text": "скоро"}]}));
        for said in ["покупок", "Покупки", "виджет покупок"] {
            assert_eq!(find_widget(&look, said), Some(0), "{said}");
        }
        assert_eq!((find_widget(&look, "отпуск"), find_widget(&look, "погода"), find_widget(&look, "список")), (Some(1), None, None));
    }

    #[test]
    fn a_date_is_understood_the_way_it_is_said() {
        let today = day(2027, 1, 2);
        for said in ["2027-06-01", "01.06.2027", "01.06", "06-01", "1 июня", "первое июня", "June 1: 1 июня 2027 года"] {
            assert_eq!(spoken_date(said, today, true).as_deref(), Some("2027-06-01"), "{said}");
        }
        assert_eq!(spoken_date("2025-06-01", today, true).as_deref(), Some("2025-06-01"));
        assert_eq!(spoken_date("2025-06-01", today, false).as_deref(), Some("2027-06-01"));
        assert_eq!(spoken_date("8 марта", today, true).as_deref(), Some("2027-03-08"));
        assert_eq!(spoken_date("9 мая", today, true).as_deref(), Some("2027-05-09"));
        assert_eq!(spoken_date("1 января", today, true).as_deref(), Some("2028-01-01"));
        assert_eq!((spoken_date("скоро", today, true), spoken_date("31.02.2027", today, true)), (None, None));
    }

    #[test]
    fn windows_follow_the_theme() {
        assert!(browser_css(&json!({})).is_empty() && pages_css(&json!({})).is_empty() && files_sed(&json!({})).is_empty());
        // Этот же файл проверка «Браузер» подкладывает настоящему Firefox.
        let ocean = apply(&json!({}), &json!({"theme": "ocean"})).unwrap();
        assert_eq!(browser_css(&ocean), include_str!("../../tests/data/look-ocean.css"));
        for (name, ..) in THEMES.iter().skip(1) {
            let look = apply(&json!({}), &json!({"theme": name})).unwrap();
            let colors = window_colors(&look);
            let get = |n: &str| colors.iter().find(|c| c.0 == n).unwrap().1.clone();
            for ground in ["bg", "bar", "surface", "surface-hover", "surface-selected", "field"] {
                assert!(contrast(&get("text"), &get(ground)) >= 4.5, "{name}: {ground}");
            }
            assert!(contrast(&get("on-accent"), &get("accent")) >= 4.5, "{name}");
            assert!(contrast(&get("danger"), &get("bg")) >= 3.0, "{name}");
        }
        assert!(browser_css(&apply(&json!({}), &json!({"theme": "paper"})).unwrap()).contains("color-scheme: light"));
        assert!(files_sed(&apply(&json!({}), &json!({"corners": 0})).unwrap()).contains("s|@radius-card@|0|g"));
    }

    fn patched(patch: Value) -> Value {
        apply(&json!({}), &patch).unwrap()
    }

    #[test]
    fn defaults_are_the_style_file() {
        let css = include_str!("../../style/agos.css");
        for (name, value) in DEFAULTS {
            let name = if *name == "background" { "bg" } else { name };
            assert!(css.contains(&format!("--agos-{name}: {value};")), "{name}");
        }
    }

    #[test]
    fn colors_by_word() {
        for said in ["синий", "синим", "Синюю", "blue"] {
            assert_eq!(color(said).as_deref(), Some("#6ea2f5"), "{said}");
        }
        assert_eq!(color("тёмно-зелёный"), Some(mix("#8fd98a", "#000000", 0.55)));
        assert_eq!(color("#ABCDEF").as_deref(), Some("#abcdef"));
        for said in ["сервер", "белка", "синхронизация", "", "#12"] {
            assert_eq!(color(said), None, "{said}");
        }
    }

    #[test]
    fn every_theme_and_named_background_stays_readable() {
        for t in THEMES {
            apply(&json!({}), &json!({"theme": t.0})).unwrap_or_else(|e| panic!("{}: {e}", t.0));
        }
        for (name, _) in NAMES {
            for shade in ["", "темно-", "светло-"] {
                let said = if name.is_ascii() { name.to_string() } else { format!("{shade}{name}ый") };
                if color(&said).is_some() {
                    apply(&json!({}), &json!({"colors": {"background": said}})).unwrap_or_else(|e| panic!("{said}: {e}"));
                }
            }
        }
    }

    #[test]
    fn a_new_background_brings_readable_text_with_it() {
        let look = patched(json!({"colors": {"background": "белый"}}));
        assert_eq!(used(&look, "text"), DARK_TEXT);
        assert!(contrast(&used(&look, "accent"), "#ffffff") >= 3.0);
        assert!(apply(&look, &json!({"colors": {"text": "белый"}})).is_err());
        assert!(apply(&json!({}), &json!({"colors": {"accent": "#08090e"}})).is_err());
        assert!(apply(&json!({}), &json!({"wallpaper": {"kind": "solid", "color": "#ffffff"}})).is_err());
    }

    #[test]
    fn only_known_things_change() {
        for bad in [json!({}), json!({"qml": "Text {}"}), json!({"colors": {"shadow": "красный"}}), json!({"text_size": 3}), json!({"bar": "left"}), json!({"font": "a;b"}), json!({"wallpaper": {"kind": "image", "path": "/etc/shadow.png"}}), json!({"wallpaper": {"path": "/home/agos/../x.png"}}), json!({"layout": {"hidden": ["power"]}}), json!({"widget": {"kind": "script"}}), json!({"widget": {"kind": "buttons", "sites": ["file:///etc"]}})] {
            assert!(apply(&json!({}), &bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn widgets_appear_change_and_leave() {
        let look = patched(json!({"widget": {"kind": "list", "title": "Покупки", "items": "молоко, хлеб"}}));
        assert_eq!(widgets(&look)[0]["items"], json!(["молоко", "хлеб"]));
        assert_eq!(columns(&look)[0].last().unwrap(), "w1");
        let look = apply(&look, &json!({"widget": {"title": "покупки", "items": ["чай"], "column": "right"}})).unwrap();
        assert_eq!((widgets(&look).len(), &widgets(&look)[0]["kind"]), (1, &json!("list")));
        assert!(columns(&look)[1].contains(&"w1".to_string()));
        let look = apply(&look, &json!({"widget": {"kind": "countdown", "title": "Отпуск", "date": "2027-06-01"}})).unwrap();
        assert_eq!(widgets(&look)[1]["id"], "w2");
        let look = apply(&look, &json!({"remove_widget": "Покупки"})).unwrap();
        assert_eq!(widgets(&look).len(), 1);
        assert!(apply(&look, &json!({"remove_widget": "Покупки"})).is_err());
        assert_eq!(apply(&look, &json!({"reset": true})).unwrap(), json!({}));
    }

    #[test]
    fn blocks_move_and_hide_but_network_and_power_stay() {
        let look = patched(json!({"layout": {"hidden": ["rings", "computer"]}}));
        assert!(!columns(&look).concat().iter().any(|b| b == "rings"));
        let look = apply(&look, &json!({"layout": {"right": ["clock", "rings"]}})).unwrap();
        let [left, right] = columns(&look);
        assert!(!left.contains(&"clock".to_string()) && !left.contains(&"rings".to_string()));
        assert_eq!(right, ["clock", "rings", "network", "power"]);
    }

    #[test]
    fn days_between_dates() {
        assert_eq!(day(1970, 1, 1), 0);
        assert_eq!(day(2027, 1, 1) - day(2026, 12, 29), 3);
        assert_eq!(date("2027-02-29"), None);
    }
}
