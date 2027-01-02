//! Настройки системы (ADR 0064, 0073): экран, клавиатура, тачпад, звук, блокировка, часовой пояс. Рисует их `shell/qml/Setup.qml`.
//!
//! Выбранное лежит в `~/.config/agos/system.conf` строками `ключ=значение` и накладывается при каждом запуске
//! экрана. То же меняется командой `agos-shell config ключ значение`.

use crate::task::{Part, Task, blocking};
use crate::{lang, link};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Сколько ждём «оставить» после смены вида экрана: картинки может не быть совсем.
const CONFIRM: u8 = 15;

/// Ключ, что это, какие значения бывают.
pub const KEYS: [(&str, &str, &str); 16] = [
    ("scale", "Масштаб экрана", "1, 1.25, 1.5, 2"),
    ("mode", "Разрешение и частота главного экрана", "preferred или вида 1920x1080@60.00"),
    ("second", "Второй экран", "right, left, mirror, off"),
    ("layouts", "Раскладки клавиатуры, английская всегда первая", "us, us,ru, us,kz или us,ru,kz"),
    ("switch", "Сочетание для смены раскладки", "alt_shift, ctrl_shift, caps"),
    ("natural", "Прокрутка тачпада как на телефоне", "0 или 1"),
    ("tap", "Касание тачпада как щелчок", "0 или 1"),
    ("speed", "Скорость указателя", "-0.8, -0.4, 0, 0.4, 0.8"),
    ("brightness", "Яркость в процентах", "5–100"),
    ("volume", "Громкость в процентах", "0–100"),
    ("mute", "Звук выключен", "0 или 1"),
    ("zone", "Часовой пояс", "имя вида Asia/Almaty"),
    ("rotate", "Поворот главного экрана", "0, 90, 180, 270"),
    ("output", "Куда идёт звук", "auto или имя карты из /proc/asound/cards"),
    ("lock", "Запирать экран после простоя, минут", "0 (никогда), 1, 5, 10, 30"),
    ("language", "Язык надписей AgOS", "ru, kk, en"),
];

/// Ключи, после смены которых может не быть картинки.
const SCREEN: [&str; 4] = ["scale", "mode", "second", "rotate"];
/// Градусы по порядку: место в списке это `transform` у Hyprland.
const TURNS: [&str; 4] = ["0", "90", "180", "270"];
const LOCKS: [(&str, &str); 5] = [("0", "Никогда"), ("1", "1 мин"), ("5", "5 мин"), ("10", "10 мин"), ("30", "30 мин")];
const SPEEDS: [&str; 5] = ["-0.8", "-0.4", "0", "0.4", "0.8"];
const SCALES: [(&str, &str); 4] = [("1", "100 %"), ("1.25", "125 %"), ("1.5", "150 %"), ("2", "200 %")];
const ZONES: [(&str, &str); 8] = [
    ("Asia/Almaty", "Астана, Алматы"),
    ("Europe/Moscow", "Москва"),
    ("Europe/Istanbul", "Стамбул"),
    ("Asia/Dubai", "Дубай"),
    ("Europe/Berlin", "Берлин"),
    ("Europe/London", "Лондон"),
    ("America/New_York", "Нью-Йорк"),
    ("Asia/Tokyo", "Токио"),
];

/// Можно ли принять такое значение. Всё остальное дальше не уходит: значения попадают в команды.
pub fn valid(key: &str, value: &str) -> bool {
    let percent = |least: u8| value.parse::<u8>().is_ok_and(|n| (least..=100).contains(&n));
    match key {
        "scale" => SCALES.iter().any(|s| s.0 == value),
        "mode" => value == "preferred" || mode(value),
        "second" => ["right", "left", "mirror", "off"].contains(&value),
        "layouts" => ["us", "us,ru", "us,kz", "us,ru,kz"].contains(&value),
        "switch" => ["alt_shift", "ctrl_shift", "caps"].contains(&value),
        "natural" | "tap" | "mute" => value == "0" || value == "1",
        "speed" => SPEEDS.contains(&value),
        "brightness" => percent(5),
        "volume" => percent(0),
        "zone" => zone(value),
        "rotate" => TURNS.contains(&value),
        "output" => value.len() < 16 && !value.is_empty() && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        "lock" => LOCKS.iter().any(|l| l.0 == value),
        "language" => lang::CODES.contains(&value),
        _ => false,
    }
}

/// `1920x1080@60.00`
fn mode(value: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.len() <= 6 && s.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    value.split_once('@').and_then(|(size, rate)| Some((size.split_once('x')?, rate))).is_some_and(|((w, h), rate)| digits(w) && digits(h) && digits(rate))
}

/// Имя из `/usr/share/zoneinfo`, без выхода наружу.
fn zone(value: &str) -> bool {
    let part = |p: &str| p.starts_with(|c: char| c.is_ascii_uppercase()) && p.chars().all(|c| c.is_ascii_alphanumeric() || "_-+".contains(c));
    value.len() < 40 && value.contains('/') && value.split('/').all(part)
}

type Config = BTreeMap<String, String>;

fn path() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/home/agos".into())).join(".config/agos/system.conf")
}

fn parse(text: &str) -> Config {
    text.lines().filter_map(|l| l.split_once('=')).filter(|(k, v)| valid(k, v)).map(|(k, v)| (k.into(), v.into())).collect()
}

fn load(path: &Path) -> Config {
    parse(&std::fs::read_to_string(path).unwrap_or_default())
}

fn save(path: &Path, config: &Config) -> std::io::Result<()> {
    std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    let part = path.with_extension("new");
    std::fs::write(&part, config.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>())?;
    std::fs::rename(part, path)
}

/// Что умеют настройки и что выбрано: для терминала и подключённых ИИ.
pub fn listing() -> String {
    let now = load(&path());
    let all: Vec<Value> = KEYS.iter().map(|(key, about, values)| json!({ "key": key, "about": about, "values": values, "chosen": now.get(*key) })).collect();
    serde_json::to_string_pretty(&json!({ "set": "agos-shell config КЛЮЧ ЗНАЧЕНИЕ", "settings": all })).unwrap_or_default()
}

/// `now`, но с видом экрана из `before`: остальное, выбранное за это время, остаётся.
fn with_screen_of(now: &Config, before: &Config) -> Config {
    let mut all = now.clone();
    for key in SCREEN {
        match before.get(key) {
            Some(v) => all.insert(key.into(), v.clone()),
            None => all.remove(key),
        };
    }
    all
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Monitor {
    name: String,
    width: u64,
    height: u64,
    rate: f64,
    scale: f64,
    modes: Vec<String>,
    disabled: bool,
    mirror: bool,
    transform: u64,
}

/// Ответ `hyprctl -j monitors all`. Встроенный экран ноутбука идёт первым.
fn monitors(text: &str) -> Vec<Monitor> {
    let Ok(Value::Array(all)) = serde_json::from_str(text) else { return vec![] };
    let mut found: Vec<Monitor> = all
        .iter()
        .filter_map(|m| {
            Some(Monitor {
                name: m["name"].as_str()?.into(),
                width: m["width"].as_u64().unwrap_or(0),
                height: m["height"].as_u64().unwrap_or(0),
                rate: m["refreshRate"].as_f64().unwrap_or(0.0),
                scale: m["scale"].as_f64().unwrap_or(1.0),
                modes: m["availableModes"].as_array().into_iter().flatten().filter_map(|v| Some(v.as_str()?.trim_end_matches("Hz").to_string())).filter(|v| mode(v)).collect(),
                disabled: m["disabled"].as_bool().unwrap_or(false),
                mirror: m["mirrorOf"].as_str().is_some_and(|v| v != "none"),
                transform: m["transform"].as_u64().unwrap_or(0),
            })
        })
        .collect();
    found.sort_by_key(|m| !(m.name.starts_with("eDP") || m.name.starts_with("LVDS")));
    found
}

/// Режим, который стоит сейчас: `1920x1080@60.00`. С `preferred` масштаб ложился бы на другой размер.
fn current(screen: &Monitor) -> String {
    let now = format!("{}x{}@{:.2}", screen.width, screen.height, screen.rate);
    if screen.width > 0 && screen.height > 0 && screen.rate > 0.0 { now } else { "preferred".into() }
}

/// Hyprland берёт только масштаб, при котором экран делится на целые точки.
fn fits(screen: &Monitor, scale: f64) -> bool {
    let whole = |side: u64| (side as f64 / scale - (side as f64 / scale).round()).abs() < 0.01;
    whole(screen.width) && whole(screen.height)
}

/// Команды композитору. Главный экран не выключается никогда.
fn commands(config: &Config, screens: &[Monitor]) -> Vec<[String; 3]> {
    let get = |key: &str| config.get(key).map(String::as_str);
    let keyword = |name: &str, value: String| ["keyword".to_string(), name.into(), value];
    let mut all = vec![];
    if let Some(main) = screens.first() {
        let scale = get("scale").unwrap_or("1");
        if get("scale").is_some() || get("mode").is_some() || get("rotate").is_some() {
            // Без transform Hyprland поставил бы экран прямо, поэтому выбранный поворот идёт каждый раз.
            let turn = get("rotate").and_then(|r| TURNS.iter().position(|t| *t == r)).map_or_else(String::new, |t| format!(",transform,{t}"));
            all.push(keyword("monitor", format!("{},{},auto,{scale}{turn}", main.name, get("mode").map_or_else(|| current(main), String::from))));
        }
        for other in &screens[1..] {
            let Some(second) = get("second") else { break };
            let name = &other.name;
            all.push(keyword("monitor", match second {
                "off" => format!("{name},disable"),
                "mirror" => format!("{name},preferred,auto,1,mirror,{}", main.name),
                side => format!("{name},preferred,auto-{side},1"),
            }));
        }
    }
    if let Some(layouts) = get("layouts") {
        all.push(keyword("input:kb_layout", layouts.into()));
    }
    if let Some(switch) = get("switch") {
        all.push(keyword("input:kb_options", format!("grp:{switch}_toggle")));
    }
    for (key, name) in [("natural", "input:touchpad:natural_scroll"), ("tap", "input:touchpad:tap-to-click"), ("speed", "input:sensitivity")] {
        if let Some(value) = get(key) {
            all.push(keyword(name, value.into()));
        }
    }
    all
}

/// Без Hyprland (запасной labwc, разработчик) спрашивать некого.
fn hyprland() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

fn output(command: &mut Command) -> Option<String> {
    let out = command.output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn screens() -> Vec<Monitor> {
    if !hyprland() {
        return vec![];
    }
    monitors(&output(Command::new("hyprctl").args(["-j", "monitors", "all"])).unwrap_or_default())
}

fn apply(config: &Config, screens: &[Monitor]) {
    if !hyprland() {
        return;
    }
    for command in commands(config, screens) {
        if output(Command::new("hyprctl").args(&command)).is_none() {
            eprintln!("hyprctl {}: не получилось", command.join(" "));
        }
    }
}

/// Подсветка экрана ноутбука: папка, сейчас и предел.
fn backlight(dir: &Path) -> Option<(PathBuf, u64, u64)> {
    let number = |p: PathBuf| std::fs::read_to_string(p).ok()?.trim().parse::<u64>().ok();
    let rank = |p: &Path| match std::fs::read_to_string(p.join("type")).unwrap_or_default().trim() {
        "firmware" => 0,
        "platform" => 1,
        _ => 2,
    };
    // Второй экран в тачпаде ASUS тоже числится подсветкой.
    let all = std::fs::read_dir(dir).ok()?.flatten().map(|d| d.path()).filter(|p| !p.to_string_lossy().contains("screenpad"));
    let dir = all.min_by_key(|p| (rank(p), p.clone()))?;
    let (now, max) = (number(dir.join("brightness"))?, number(dir.join("max_brightness"))?.max(1));
    Some((dir, now, max))
}

const LIGHTS: &str = "/sys/class/backlight";

fn set_brightness(percent: u64) -> bool {
    backlight(Path::new(LIGHTS)).is_some_and(|(dir, _, max)| std::fs::write(dir.join("brightness"), (max * percent).div_ceil(100).to_string()).is_ok())
}

/// Громкость в процентах и выключен ли звук: `[45%] [on]`.
fn level(sget: &str) -> Option<(u8, bool)> {
    let percent = sget.split('[').find_map(|p| p.split_once("%]")?.0.parse().ok())?;
    Some((percent, sget.contains("[off]")))
}

/// Карта, умеющая играть: номер, имя, которое не меняется между включениями, и подпись для человека.
#[derive(Clone, Debug, PartialEq)]
pub struct Card {
    number: u8,
    id: String,
    name: String,
}

const ASOUND: &str = "/proc/asound";

fn cards(dir: &Path) -> Vec<Card> {
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).unwrap_or_default();
    // `00-03: HDMI 0 : HDMI 0 : playback 1`
    let pcm = read("pcm");
    let plays: Vec<u8> = pcm.lines().filter(|l| l.contains(": playback ")).filter_map(|l| l.split_once('-')?.0.parse().ok()).collect();
    // ` 1 [PCH            ]: HDA-Intel - HDA Intel PCH`
    read("cards")
        .lines()
        .filter_map(|l| {
            let (number, rest) = l.trim_start().split_once(" [")?;
            let (id, rest) = rest.split_once("]:")?;
            let number = number.parse().ok()?;
            let name = rest.split_once(" - ").map_or(rest, |n| n.1).trim();
            plays.contains(&number).then(|| Card { number, id: id.trim().into(), name: name.into() })
        })
        .collect()
}

/// Карта и регулятор. Первой картой часто бывает HDMI без регулятора.
/// Если человек выбрал, куда идёт звук, смотрим только эту карту: чужая громкость тут обманула бы.
fn mixer() -> Option<(String, &'static str)> {
    let chosen = load(&path()).remove("output");
    let picked = cards(Path::new(ASOUND)).into_iter().find(|c| chosen.as_ref() == Some(&c.id)).map(|c| c.number);
    (0..8).filter(|n| picked.is_none_or(|p| p == *n)).map(|n: u8| n.to_string()).find_map(|card| {
        let all = output(Command::new("amixer").args(["-c", &card, "scontrols"]))?;
        let name = ["Master", "PCM", "Speaker", "Headphone"].into_iter().find(|n| all.contains(&format!("'{n}',")))?;
        Some((card, name))
    })
}

fn volume() -> Option<(u8, bool)> {
    let (card, name) = mixer()?;
    level(&output(Command::new("amixer").args(["-M", "-c", &card, "sget", name]))?)
}

fn set_sound(words: &[&str]) -> bool {
    let Some((card, name)) = mixer() else { return false };
    output(Command::new("amixer").args(["-M", "-c", &card, "sset", name]).args(words)).is_some()
}

fn chosen_zone() -> String {
    std::fs::read_to_string("/etc/timezone").unwrap_or_default().trim().to_string()
}

/// Что сейчас на самом деле. Читается, пока панель открыта.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    screens: Vec<Monitor>,
    brightness: Option<u8>,
    sound: Option<(u8, bool)>,
    zone: String,
    cards: Vec<Card>,
}

fn facts() -> Facts {
    Facts {
        screens: screens(),
        brightness: backlight(Path::new(LIGHTS)).map(|(_, now, max)| (now * 100 / max).min(100) as u8),
        sound: volume(),
        zone: chosen_zone(),
        cards: cards(Path::new(ASOUND)),
    }
}

/// Новый вид экрана ждёт «оставить».
struct Pending {
    /// Что было выбрано до него: это и лежит в файле.
    before: Config,
    /// Что стояло на самом деле: это возвращается на экран.
    shown: Config,
    /// Сколько секунд осталось.
    left: u8,
}

#[derive(Clone, Debug)]
pub enum Message {
    Tick,
    Toggle,
    Open,
    Close,
    Facts(Box<Facts>),
    Set(String, String),
    /// Часовой пояс или звук не поменялись.
    Failed(&'static str),
    Keep,
    Back,
    /// Человек не трогал компьютер выбранное время.
    Idle,
}

pub struct Setup {
    path: PathBuf,
    open: bool,
    config: Config,
    facts: Facts,
    pending: Option<Pending>,
    trouble: Option<&'static str>,
    applied: Vec<String>,
}

fn read() -> Task<Message> {
    blocking(facts, |f| Message::Facts(Box::new(f)))
}

fn on_screens(config: Config) -> Task<Message> {
    blocking(
        move || {
            apply(&config, &screens());
            facts()
        },
        |f| Message::Facts(Box::new(f)),
    )
}

impl Setup {
    pub fn new() -> (Setup, Task<Message>) {
        let path = path();
        let setup = Setup { config: load(&path), path, open: false, facts: Facts::default(), pending: None, trouble: None, applied: vec![] };
        setup.speak();
        (setup, read())
    }

    /// Накладывает выбранный язык надписей на всё, что уже на экране.
    fn speak(&self) {
        if lang::set(self.config.get("language").map_or("ru", String::as_str)) {
            link::retranslate();
        }
        link::show("lang", json!({ "words": lang::words() }));
    }

    fn store(&mut self) {
        // Пока вид экрана не подтверждён, в файл идёт прежний: выключение не должно запомнить чёрный экран.
        let saved = match &self.pending {
            Some(p) => with_screen_of(&self.config, &p.before),
            None => self.config.clone(),
        };
        if save(&self.path, &saved).is_err() {
            self.trouble = Some("Настройку не удалось записать на диск");
        }
    }

    fn set(&mut self, key: String, value: String) -> Task<Message> {
        if !valid(&key, &value) {
            return Task::none();
        }
        self.trouble = None;
        match key.as_str() {
            "brightness" => {
                let percent = value.parse().unwrap_or(100);
                Task::batch([blocking(move || set_brightness(percent), |ok| if ok { Message::Tick } else { Message::Failed("Яркостью этого экрана управлять нельзя") }), read()])
            }
            "volume" | "mute" => {
                let words: Vec<String> = if key == "volume" { vec!["playback".into(), format!("{value}%")] } else { vec![if value == "1" { "mute" } else { "unmute" }.into()] };
                blocking(move || set_sound(&words.iter().map(String::as_str).collect::<Vec<_>>()), |ok| if ok { Message::Tick } else { Message::Failed("Регулятор громкости не найден") })
            }
            "language" => {
                self.config.insert(key, value);
                self.store();
                self.speak();
                read()
            }
            // Играют программы через `agos-speaker`, он читает файл настроек сам.
            "output" | "lock" => {
                self.config.insert(key, value);
                self.store();
                read()
            }
            "zone" => blocking(move || Command::new("doas").args(["-n", "/usr/libexec/agos-set-zone", &value]).status().is_ok_and(|s| s.success()), |ok| if ok { Message::Tick } else { Message::Failed("Часовой пояс не поменялся") }),
            _ => {
                let screen = SCREEN.contains(&key.as_str());
                if screen {
                    let (before, shown) = self.pending.take().map_or_else(|| (self.config.clone(), self.on_screen()), |p| (p.before, p.shown));
                    self.pending = Some(Pending { before, shown, left: CONFIRM });
                    // Без открытой панели подтвердить было бы нечем.
                    self.open = true;
                }
                self.config.insert(key, value);
                self.store();
                on_screens(self.config.clone())
            }
        }
    }

    /// Что стоит на экране сейчас, словами настроек.
    fn on_screen(&self) -> Config {
        let mut all = self.config.clone();
        if let Some(main) = self.facts.screens.first() {
            all.insert("scale".into(), main.scale.to_string());
            all.insert("mode".into(), current(main));
        }
        all.entry("second".into()).or_insert_with(|| "right".into());
        let turn = self.facts.screens.first().and_then(|m| TURNS.get(m.transform as usize)).unwrap_or(&"0");
        all.insert("rotate".into(), (*turn).into());
        all
    }

    fn back(&mut self) -> Task<Message> {
        let Some(pending) = self.pending.take() else { return Task::none() };
        self.config = with_screen_of(&self.config, &pending.before);
        self.store();
        on_screens(with_screen_of(&self.config, &pending.shown))
    }

    fn rows(&self) -> Value {
        let chip = |key: &str, value: &str, name: &str, picked: bool| json!({ "set": [key, value], "name": name, "picked": picked });
        let chips = |name: &str, all: Vec<Value>| json!({ "name": name, "chips": all });
        let stepper = |key: &str, name: &str, now: u8, least: u8| {
            let less = now.saturating_sub(10).max(least).to_string();
            let more = now.saturating_add(10).min(100).to_string();
            chips(name, vec![chip(key, &less, "−", false), json!({ "name": format!("{now} %") }), chip(key, &more, "+", false)])
        };
        let chosen = |key: &str, else_: &'static str| self.config.get(key).map_or(else_, String::as_str);
        let toggle = |key: &str, name: &str, yes: &str, no: &str| {
            let now = chosen(key, "1");
            chips(name, vec![chip(key, "1", yes, now == "1"), chip(key, "0", no, now == "0")])
        };
        let language = chosen("language", "ru");
        let names = [("ru", "Русский"), ("kk", "Қазақша"), ("en", "English")];
        let mut groups = vec![json!({ "title": "Язык", "note": "Окна агентов и программ, ответы ИИ и голосовые команды пока на русском.", "rows": [
            chips("Язык надписей", names.iter().map(|(id, name)| chip("language", id, name, language == *id)).collect()),
        ] })];
        let mut screen = vec![];
        if let Some(now) = self.facts.brightness {
            screen.push(stepper("brightness", "Яркость", now, 5));
        }
        if let Some(main) = self.facts.screens.first() {
            let scale = SCALES.iter().filter(|(id, _)| id.parse().is_ok_and(|s| fits(main, s))).map(|(id, name)| chip("scale", id, name, id.parse() == Ok(main.scale))).collect();
            screen.push(chips("Масштаб", scale));
            let size = format!("{}x{}@", main.width, main.height);
            let stands = |m: &str| m.starts_with(&size) && m[size.len()..].parse::<f64>().is_ok_and(|r| (r - main.rate).abs() < 0.5);
            // Мониторы называют десятки режимов: хватит первых восьми и того, что стоит.
            let mut modes: Vec<&String> = main.modes.iter().take(8).collect();
            if !modes.iter().any(|m| stands(m)) {
                modes.extend(main.modes.iter().find(|m| stands(m)));
            }
            // 59,94 и 60 Гц для человека одно и то же.
            modes.dedup_by_key(|m| pretty(m));
            let now = modes.iter().position(|m| stands(m));
            let all = modes.iter().enumerate().map(|(i, m)| chip("mode", m, &pretty(m), now == Some(i))).collect();
            screen.push(chips("Разрешение", all));
            let turns = TURNS.iter().enumerate().map(|(i, t)| chip("rotate", t, &format!("{t}°"), main.transform == i as u64)).collect();
            screen.push(chips("Поворот", turns));
        }
        if let [_, other, ..] = &self.facts.screens[..] {
            let now = if other.disabled { "off" } else if other.mirror { "mirror" } else { chosen("second", "right") };
            let all = [("right", "Справа"), ("left", "Слева"), ("mirror", "То же самое"), ("off", "Выключен")];
            screen.push(chips("Второй экран", all.iter().map(|(id, name)| chip("second", id, name, now == *id)).collect()));
        }
        if !screen.is_empty() {
            groups.push(json!({ "title": "Экран", "rows": screen }));
        }
        if !self.facts.screens.is_empty() {
            let layouts = chosen("layouts", "us,ru");
            let language = |code: &str, name: &str| {
                let on = |c: &str| layouts.split(',').any(|l| l == c) != (c == code);
                let next: Vec<&str> = ["us", "ru", "kz"].into_iter().filter(|c| *c == "us" || on(c)).collect();
                chip("layouts", &next.join(","), name, layouts.contains(code))
            };
            let switch = [("alt_shift", "Alt+Shift"), ("ctrl_shift", "Ctrl+Shift"), ("caps", "Caps Lock")];
            groups.push(json!({ "title": "Клавиатура", "note": "Английская есть всегда.", "rows": [
                chips("Раскладки", vec![language("ru", "Русская"), language("kz", "Қазақша")]),
                chips("Переключать", switch.iter().map(|(id, name)| chip("switch", id, name, chosen("switch", "alt_shift") == *id)).collect()),
            ] }));
            let speed = chosen("speed", "0");
            let speeds = SPEEDS.iter().zip(["1", "2", "3", "4", "5"]).map(|(id, name)| chip("speed", id, name, speed == *id)).collect();
            groups.push(json!({ "title": "Мышь и тачпад", "rows": [
                toggle("natural", "Прокрутка", "Как на телефоне", "Как в Windows"),
                toggle("tap", "Касание — щелчок", "Да", "Нет"),
                chips("Скорость указателя", speeds),
            ] }));
        }
        let mut sound = vec![];
        if let Some((now, muted)) = self.facts.sound {
            sound.push(stepper("volume", "Громкость", now, 0));
            sound.push(chips("Звук", vec![chip("mute", "0", "Включён", !muted), chip("mute", "1", "Выключен", muted)]));
        }
        // Выбирать есть из чего только с двумя картами.
        if self.facts.cards.len() > 1 {
            let now = self.facts.cards.iter().find(|c| chosen("output", "auto") == c.id).map_or("auto", |c| &c.id);
            let mut all = vec![chip("output", "auto", "Сам", now == "auto")];
            all.extend(self.facts.cards.iter().map(|c| chip("output", &c.id, &c.name, now == c.id)));
            sound.push(chips("Куда идёт звук", all));
        }
        if !sound.is_empty() {
            groups.push(json!({ "title": "Звук", "note": "Уже открытая программа переключится после перезапуска.", "rows": sound }));
        }
        let after = chosen("lock", "0");
        groups.push(json!({ "title": "Блокировка", "note": "Пока идёт видео, экран не запирается.", "rows": [
            chips("Запирать после простоя", LOCKS.iter().map(|(id, name)| chip("lock", id, name, after == *id)).collect()),
        ] }));
        let zones = ZONES.iter().map(|(id, name)| chip("zone", id, name, self.facts.zone == *id)).collect();
        groups.push(json!({ "title": "Время", "note": "Выберите пояс, по которому идут часы в Windows. Другой пояс покажет верное время только с интернетом.", "rows": [chips("Часовой пояс", zones)] }));
        Value::Array(groups)
    }
}

/// `1920x1080@144.00` → `1920×1080, 144 Гц`.
fn pretty(mode: &str) -> String {
    match mode.split_once('@') {
        Some((size, rate)) => format!("{}, {} Гц", size.replace('x', "×"), rate.parse::<f64>().map_or_else(|_| rate.into(), |r| format!("{r:.0}"))),
        None => mode.into(),
    }
}

impl Part for Setup {
    type Message = Message;
    const NAME: &'static str = "setup";

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(if self.pending.is_some() { 1 } else { 5 }))
    }

    fn tick() -> Message {
        Message::Tick
    }

    fn press(&self, what: &str, arg: &Value) -> Option<Message> {
        Some(match what {
            "toggle" => Message::Toggle,
            "close" => Message::Close,
            "keep" => Message::Keep,
            "back" => Message::Back,
            "idle" => Message::Idle,
            "set" => Message::Set(arg[0].as_str()?.into(), arg[1].as_str()?.into()),
            _ => return None,
        })
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                if let Some(p) = &mut self.pending {
                    p.left -= 1;
                    return if p.left == 0 { self.back() } else { Task::none() };
                }
                return read();
            }
            Message::Toggle => {
                self.open = !self.open;
                return read();
            }
            Message::Open => {
                self.open = true;
                return read();
            }
            Message::Close => {
                self.open = false;
                self.trouble = None;
            }
            Message::Facts(facts) => {
                // Экран только что запущен или в него воткнули второй: выбранное накладывается.
                let names: Vec<String> = facts.screens.iter().map(|s| s.name.clone()).collect();
                self.facts = *facts;
                if names != self.applied {
                    self.applied = names;
                    let (config, screens) = (self.config.clone(), self.facts.screens.clone());
                    return Task::new(move |_| apply(&config, &screens));
                }
            }
            Message::Set(key, value) => return self.set(key, value),
            Message::Failed(why) => self.trouble = Some(why),
            Message::Keep => {
                self.pending = None;
                self.store();
            }
            Message::Back => return self.back(),
            Message::Idle => return Task::new(|_| crate::desk::lock()),
        }
        Task::none()
    }

    fn view(&self) -> Value {
        json!({
            "open": self.open,
            "groups": if self.open { self.rows() } else { json!([]) },
            "confirm": self.pending.as_ref().map(|p| format!("Оставить такой экран? Вернётся прежний через {} с", p.left)),
            "trouble": self.trouble,
            // Секунды простоя до блокировки, 0 — не запирать. Простой замечает Quickshell.
            "idle": self.config.get("lock").and_then(|m| m.parse::<u32>().ok()).unwrap_or(0) * 60,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HYPR: &str = r#"[{"name":"HDMI-A-1","width":1920,"height":1080,"refreshRate":60.0,"scale":1.0,"availableModes":["1920x1080@60.00Hz"],"disabled":false,"mirrorOf":"none"},
        {"name":"eDP-1","width":1920,"height":1080,"refreshRate":144.0,"scale":1.25,"availableModes":["1920x1080@144.00Hz","1920x1080@60.00Hz"],"disabled":false,"mirrorOf":"none"}]"#;

    fn config(text: &str) -> Config {
        parse(text)
    }

    #[test]
    fn only_known_values_reach_commands() {
        for (key, value) in [("scale", "1.5"), ("mode", "2560x1440@59.95"), ("layouts", "us,ru,kz"), ("zone", "America/Argentina/Salta"), ("volume", "0"), ("speed", "-0.4"), ("language", "kk"), ("rotate", "270"), ("output", "NVidia"), ("lock", "10")] {
            assert!(valid(key, value), "{key}={value}");
        }
        for (key, value) in [("scale", "0"), ("mode", "1x1@1,disable"), ("layouts", "ru"), ("zone", "../etc/shadow"), ("zone", "Asia/../.."), ("zone", "-x/Y"), ("rotate", "45"), ("language", "de"), ("lock", "2"), ("output", "a b"), ("output", "$(x)"), ("brightness", "0"), ("второе", "1"), ("second", "off;reboot")] {
            assert!(!valid(key, value), "{key}={value}");
        }
        assert_eq!(config("scale=2\nroot=1\nмусор\nmode=плохой\n"), Config::from([("scale".into(), "2".into())]));
    }

    #[test]
    fn main_screen_comes_first_and_is_never_switched_off() {
        let screens = monitors(HYPR);
        assert_eq!(screens[0].name, "eDP-1");
        assert_eq!(screens[0].modes[0], "1920x1080@144.00");
        let said = |text| commands(&config(text), &screens).into_iter().map(|c| format!("{} {}", c[1], c[2])).collect::<Vec<_>>();
        assert_eq!(said("second=off\nlayouts=us,kz\nswitch=caps"), ["monitor HDMI-A-1,disable", "input:kb_layout us,kz", "input:kb_options grp:caps_toggle"]);
        assert_eq!(said("scale=1.5\nsecond=mirror"), ["monitor eDP-1,1920x1080@144.00,auto,1.5", "monitor HDMI-A-1,preferred,auto,1,mirror,eDP-1"]);
        assert_eq!(said("rotate=90"), ["monitor eDP-1,1920x1080@144.00,auto,1,transform,1"]);
        assert_eq!(said("rotate=0\nscale=1.5"), ["monitor eDP-1,1920x1080@144.00,auto,1.5,transform,0"]);
        assert!(commands(&Config::new(), &screens).is_empty(), "без выбора настройки из hyprland.conf не трогаем");
        assert!(fits(&screens[0], 1.25) && fits(&screens[0], 1.5));
        assert!(!fits(&Monitor { width: 1024, height: 768, ..Monitor::default() }, 1.5));
    }

    #[test]
    fn unconfirmed_screen_goes_back_and_is_not_saved() {
        let dir = std::env::temp_dir().join(format!("agos-setup-{}", std::process::id()));
        let path = dir.join("system.conf");
        let mut setup = Setup { path: path.clone(), open: false, config: Config::new(), facts: Facts::default(), pending: None, trouble: None, applied: vec![] };
        let _ = setup.update(Message::Set("scale".into(), "2".into()));
        assert!(setup.open && setup.pending.is_some());
        assert_eq!(load(&path).get("scale"), None, "не подтверждено");
        let _ = setup.update(Message::Set("natural".into(), "0".into()));
        for _ in 0..CONFIRM {
            let _ = setup.update(Message::Tick);
        }
        assert!(setup.pending.is_none());
        assert_eq!(load(&path), config("natural=0"));
        let _ = setup.update(Message::Set("scale".into(), "1.25".into()));
        let _ = setup.update(Message::Keep);
        assert_eq!(load(&path), config("natural=0\nscale=1.25"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_cards_that_play_are_offered() {
        let dir = std::env::temp_dir().join(format!("agos-cards-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("cards"), " 0 [NVidia         ]: HDA-Intel - HDA NVidia\n      irq 17\n 1 [PCH            ]: HDA-Intel - HDA Intel PCH\n 2 [Webcam         ]: USB-Audio - Webcam\n").unwrap();
        std::fs::write(dir.join("pcm"), "00-03: HDMI 0 : HDMI 0 : playback 1\n01-00: ALC : ALC : playback 1 : capture 1\n02-00: USB : USB : capture 1\n").unwrap();
        let found: Vec<_> = cards(&dir).into_iter().map(|c| (c.number, c.id, c.name)).collect();
        assert_eq!(found, [(0, "NVidia".into(), "HDA NVidia".into()), (1, "PCH".into(), "HDA Intel PCH".into())]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reads_the_mixer_and_the_backlight() {
        assert_eq!(level("  Mono: Playback 40 [46%] [-33.00dB] [off]\n"), Some((46, true)));
        assert_eq!(level("Simple mixer control 'Master',0\n"), None);
        assert_eq!(pretty("1920x1080@59.95"), "1920×1080, 60 Гц");
        let dir = std::env::temp_dir().join(format!("agos-light-{}", std::process::id()));
        for (name, kind, now) in [("asus_screenpad", "firmware", "1"), ("intel_backlight", "raw", "300")] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            for (file, text) in [("type", kind), ("brightness", now), ("max_brightness", "1000")] {
                std::fs::write(dir.join(name).join(file), text).unwrap();
            }
        }
        let (found, now, max) = backlight(&dir).unwrap();
        assert!(found.ends_with("intel_backlight") && now == 300 && max == 1000);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
