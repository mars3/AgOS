//! Вид экрана у самого экрана (ADR 0065): хранит `look.json`, рисует фон, отдаёт вид в QML.
//!
//! Что в виде бывает и что из этого можно, решает `look.rs`. Здесь только файл и то, что зависит от машины.
//! Экран подтверждения и экран блокировки отсюда не красятся: их вид не меняется ничем.

use crate::{backdrop, guard, link};
use agos_shell::{apps, look};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

/// Сколько прежних видов можно вернуть.
const KEPT: usize = 20;

#[derive(Default)]
struct Drawn {
    backdrop: String,
    windows: Option<[String; 3]>,
    fonts: Option<Vec<String>>,
}

static DRAWN: Mutex<Option<Drawn>> = Mutex::new(None);

fn drawn() -> MutexGuard<'static, Option<Drawn>> {
    let mut d = DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    d.get_or_insert_default();
    d
}

fn folder() -> PathBuf {
    let home = std::env::var_os("HOME").map_or_else(|| "/home/agos".into(), PathBuf::from);
    home.join(".config/agos")
}

fn read(path: &Path) -> Option<Value> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

fn write(path: &Path, value: &Value) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Вид не сохранён: {e}");
    std::fs::create_dir_all(folder()).map_err(fail)?;
    let new = path.with_extension("new");
    std::fs::write(&new, format!("{value:#}\n")).map_err(fail)?;
    std::fs::rename(&new, path).map_err(fail)
}

/// Сохранённый вид. Файл правил человек и ошибся: экран остаётся обычным.
pub fn current() -> Value {
    let saved = read(&folder().join("look.json")).unwrap_or_else(|| json!({}));
    if saved.as_object().is_none_or(|o| o.is_empty()) {
        return json!({});
    }
    // Тот же разбор, что и у заплатки: руками тоже нельзя получить нечитаемый экран.
    look::apply(&json!({}), &saved).unwrap_or_else(|e| {
        eprintln!("look.json: {e}");
        json!({})
    })
}

/// Семейства шрифтов в системе. `None`: спросить не у кого.
fn installed() -> Option<Vec<String>> {
    let out = std::process::Command::new("fc-list").args([":", "family"]).output().ok().filter(|o| o.status.success())?;
    let all: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().flat_map(|l| l.split(',')).map(|f| f.trim().to_string()).filter(|f| !f.is_empty()).collect();
    (!all.is_empty()).then_some(all)
}

fn fonts() -> Vec<String> {
    let mut d = drawn();
    let d = d.as_mut().expect("создан");
    if d.fonts.is_none() {
        let mut all = installed().unwrap_or_default();
        all.sort();
        all.dedup();
        d.fonts = Some(all);
    }
    d.fonts.clone().unwrap_or_default()
}

/// Один за раз: заплатки приходят из разных потоков.
static CHANGE: Mutex<()> = Mutex::new(());

/// Заплатка от службы инструментов или команды `agos-shell look`.
pub fn restyle(patch: &str) -> Result<String, String> {
    let _one = CHANGE.lock().unwrap_or_else(|e| e.into_inner());
    let patch: Value = serde_json::from_str(patch).map_err(|_| "Изменения должны быть объектом JSON")?;
    let old = current();
    let mut new = look::apply(&old, &patch)?;
    if let Some(wanted) = new["font"].as_str() {
        // Список шрифтов свежий: человек мог только что поставить новый.
        drawn().as_mut().expect("создан").fonts = None;
        let all = fonts();
        if !all.is_empty() {
            let found = all.iter().find(|f| f.eq_ignore_ascii_case(wanted)).ok_or_else(|| format!("Такого шрифта нет. Есть: {}", all.join(", ")))?;
            new["font"] = found.clone().into();
        }
    }
    let history = folder().join("look.history.json");
    let mut before = read(&history).and_then(|h| h.as_array().cloned()).unwrap_or_default();
    before.push(old);
    let extra = before.len().saturating_sub(KEPT);
    before.drain(..extra);
    write(&history, &before.into())?;
    write(&folder().join("look.json"), &new)?;
    publish();
    Ok("Вид экрана изменён".into())
}

/// Слова службы инструментов (`control/src/desk.rs`).
pub fn words(parts: &[&str]) -> Option<Result<String, String>> {
    Some(match parts {
        ["look_now"] => Ok(current().to_string()),
        ["restyle", patch] => restyle(patch),
        ["unstyle"] => back(),
        _ => return None,
    })
}

/// Отмена последней заплатки.
pub fn back() -> Result<String, String> {
    let _one = CHANGE.lock().unwrap_or_else(|e| e.into_inner());
    let history = folder().join("look.history.json");
    let mut before = read(&history).and_then(|h| h.as_array().cloned()).unwrap_or_default();
    let old = before.pop().ok_or("Возвращать нечего")?;
    write(&folder().join("look.json"), &old)?;
    write(&history, &before.into())?;
    publish();
    Ok("Вид экрана возвращён".into())
}

/// Виджет так, как его рисует QML: всё, что зависит от даты и от программ, уже посчитано.
fn shown(widget: &Value, now: u64, offset: i64, all: &[apps::App]) -> Value {
    let mut out = widget.clone();
    match widget["kind"].as_str() {
        Some("countdown") => {
            if let Some((y, m, d)) = widget["date"].as_str().and_then(look::date) {
                let left = look::day(y, m, d) - (now as i64 + offset).div_euclid(86_400);
                out["value"] = left.abs().to_string().into();
                out["caption"] = match left {
                    0 => "сегодня".to_string(),
                    n => format!("{} {}", days(n.unsigned_abs()), if n > 0 { "осталось" } else { "прошло" }),
                }
                .into();
            }
        }
        Some("clock") => {
            let hours = widget["utc"].as_f64().unwrap_or(0.0);
            let there = (now as i64 + (hours * 3600.0) as i64).rem_euclid(86_400);
            out["value"] = format!("{:02}:{:02}", there / 3600, there % 3600 / 60).into();
            out["caption"] = format!("UTC{}{hours}", if hours < 0.0 { "" } else { "+" }).into();
        }
        Some("buttons") => {
            let list = |name: &str| widget[name].as_array().cloned().unwrap_or_default();
            let mut buttons: Vec<Value> = list("apps").iter().filter_map(Value::as_str).filter_map(|said| apps::named(all, said)).map(|a| json!({"label": a.name, "app": a.id})).collect();
            buttons.extend(list("sites").iter().filter_map(Value::as_str).map(|url| {
                let host = url.trim_start_matches("https://").split(['/', '?', '#']).next().unwrap_or("").trim_start_matches("www.");
                json!({"label": host, "url": url})
            }));
            out["buttons"] = buttons.into();
        }
        _ => {}
    }
    out
}

fn days(n: u64) -> &'static str {
    match (n % 10, n % 100) {
        (1, r) if r != 11 => "день",
        (2..=4, r) if !(12..=14).contains(&r) => "дня",
        _ => "дней",
    }
}

/// Смещение местного времени от UTC в секундах.
fn offset(now: u64) -> i64 {
    // SAFETY: `localtime_r` пишет только в переданную структуру.
    unsafe {
        let (t, mut tm) = (now as libc::time_t, std::mem::zeroed::<libc::tm>());
        if libc::localtime_r(&t, &mut tm).is_null() { 0 } else { tm.tm_gmtoff as i64 }
    }
}

fn number(look: &Value, name: &str, usual: f64) -> f64 {
    look[name].as_f64().unwrap_or(usual)
}

/// Фон картинкой. Перерисовывается, только когда меняется то, из чего он сделан.
fn picture(look: &Value) -> String {
    let wallpaper = &look["wallpaper"];
    if let Some(path) = wallpaper["path"].as_str().filter(|p| Path::new(p).is_file()) {
        return path.into();
    }
    let paint = backdrop::Paint::of(look);
    let dir = guard::private().unwrap_or_else(|| "/tmp".into());
    let file = dir.join(format!("backdrop-{:08x}.ppm", paint.key()));
    let name = file.to_string_lossy().into_owned();
    let old = std::mem::replace(&mut drawn().as_mut().expect("создан").backdrop, name.clone());
    if old != name || !file.exists() {
        if let Err(e) = backdrop::write(&file, &paint) {
            eprintln!("{name}: {e}");
        }
        if old != name && !old.is_empty() {
            let _ = std::fs::remove_file(old);
        }
    }
    name
}

/// Рамки, отступы и углы окон у Hyprland берутся из того же вида.
fn windows(look: &Value) {
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        return;
    }
    let accent = look::used(look, "accent");
    let gaps = number(look, "gaps", 16.0) * 10.0 / 16.0;
    let corners = number(look, "corners", 24.0) * 14.0 / 24.0;
    let new = [format!("rgba({}cc)", accent.trim_start_matches('#')), format!("{}", gaps.round()), format!("{}", corners.round())];
    let mut d = drawn();
    let d = d.as_mut().expect("создан");
    // Обычный вид уже записан в настройках композитора, при запуске его не повторяем.
    if d.windows.as_ref() == Some(&new) || d.windows.is_none() && look.as_object().is_none_or(|o| o.is_empty()) {
        return;
    }
    let inner = (gaps / 2.0).round();
    let orders = format!("keyword general:col.active_border {} ; keyword general:gaps_out {} ; keyword general:gaps_in {inner} ; keyword decoration:rounding {}", new[0], new[1], new[2]);
    if std::process::Command::new("hyprctl").args(["--batch", &orders]).output().is_ok() {
        d.windows = Some(new);
    }
}

/// Тот же вид для окон, которые рисует не QML: браузер и «Файлы» читают эти файлы при открытии.
fn for_programs(look: &Value) {
    let dir = folder().join("theme");
    for (name, body) in [("browser.css", look::browser_css(look)), ("browser-pages.css", look::pages_css(look)), ("files.sed", look::files_sed(look))] {
        let path = dir.join(name);
        if std::fs::read_to_string(&path).unwrap_or_default() == body {
            continue;
        }
        let done = if body.is_empty() {
            std::fs::remove_file(&path)
        } else {
            std::fs::create_dir_all(&dir).and_then(|()| std::fs::write(&path, body))
        };
        if let Err(e) = done {
            eprintln!("{}: {e}", path.display());
        }
    }
}

/// Отдаёт вид в QML. Уходит только изменившееся, поэтому звать можно часто.
pub fn publish() {
    let look = current();
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let all = apps::load();
    let shift = offset(now);
    let widgets: Vec<Value> = look::widgets(&look).iter().map(|w| shown(w, now, shift, &all)).collect();
    let colors = look["colors"].as_object().cloned().unwrap_or_default();
    windows(&look);
    for_programs(&look);
    link::show(
        "look",
        json!({
            "colors": colors,
            "font": look["font"].as_str().unwrap_or(""),
            "textSize": number(&look, "text_size", 1.0),
            "corners": number(&look, "corners", -1.0),
            "gaps": number(&look, "gaps", -1.0),
            "glass": number(&look, "glass", -1.0),
            "animations": look["animations"].as_bool().unwrap_or(true),
            "bar": look["bar"].as_str().unwrap_or("top"),
            "tiles": look["layout"]["tiles"].as_u64().unwrap_or(3),
            "columns": look::columns(&look),
            "widgets": widgets,
            "backdrop": picture(&look),
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_and_buttons_are_ready_to_draw() {
        let now = look::day(2026, 12, 29) as u64 * 86_400 + 3600;
        let left = shown(&json!({"kind": "countdown", "date": "2027-01-01"}), now, 0, &[]);
        assert_eq!((left["value"].as_str(), left["caption"].as_str()), (Some("3"), Some("дня осталось")));
        assert_eq!(shown(&json!({"kind": "clock", "utc": 5.0}), now, 0, &[])["value"], "06:00");
        let buttons = shown(&json!({"kind": "buttons", "apps": ["нет такой"], "sites": ["https://www.wikipedia.org/x"]}), now, 0, &[]);
        assert_eq!(buttons["buttons"], json!([{"label": "wikipedia.org", "url": "https://www.wikipedia.org/x"}]));
    }
}
