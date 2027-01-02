//! Связь с рисованием: Quickshell подключается к сокету, получает вид частей и присылает нажатия.
//!
//! Сюда:  {"part":"home","do":"open","arg":"agos-files"}
//! Отсюда: {"part":"home","set":{"clock":"12:45"}} и {"part":"home","event":{"insert":"слова"}}
//!
//! Вид переводится на язык надписей (`lang.rs`) только здесь, перед отправкой.
//!
//! Сокет лежит в закрытом каталоге сеанса (`guard.rs`): программы человека его не видят.

use crate::lang;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::Sender;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

#[derive(Default)]
struct Hub {
    shown: HashMap<&'static str, Map<String, Value>>,
    screen: Option<UnixStream>,
}

static HUB: Mutex<Option<Hub>> = Mutex::new(None);

fn hub() -> MutexGuard<'static, Option<Hub>> {
    let mut hub = HUB.lock().unwrap_or_else(|e| e.into_inner());
    hub.get_or_insert_default();
    hub
}

impl Hub {
    fn send(&mut self, line: Value) {
        // Зависшее рисование не должно останавливать экран: оно подключится заново.
        if self.screen.as_mut().is_some_and(|s| writeln!(s, "{line}").is_err()) {
            self.screen = None;
        }
    }
}

/// Только то, что отличается от показанного.
fn changes(shown: &mut Map<String, Value>, view: Value) -> Map<String, Value> {
    let Value::Object(view) = view else { return Map::new() };
    view.into_iter().filter(|(name, value)| if shown.get(name) == Some(value) { false } else { shown.insert(name.clone(), value.clone()); true }).collect()
}

pub fn show(part: &'static str, view: Value) {
    let mut hub = hub();
    let hub = hub.as_mut().expect("создан");
    let new = changes(hub.shown.entry(part).or_default(), view);
    if !new.is_empty() {
        hub.send(json!({ "part": part, "set": lang::view(&Value::Object(new)) }));
    }
}

/// Язык надписей поменялся: всё показанное уходит заново, уже на нём.
pub fn retranslate() {
    let mut hub = hub();
    let hub = hub.as_mut().expect("создан");
    let all: Vec<Value> = hub.shown.iter().map(|(part, view)| line(part, view)).collect();
    all.into_iter().for_each(|line| hub.send(line));
}

fn line(part: &str, view: &Map<String, Value>) -> Value {
    json!({ "part": part, "set": lang::view(&Value::Object(view.clone())) })
}

/// Одноразовое событие: в отличие от вида не повторяется при новом подключении.
pub fn event(part: &'static str, what: Value) {
    hub().as_mut().expect("создан").send(json!({ "part": part, "event": what }));
}

/// Ждёт рисование. `doors`: куда передавать нажатия.
pub fn serve(path: &Path, doors: HashMap<&'static str, Sender<(String, Value)>>) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let door = UnixListener::bind(path)?;
    std::thread::spawn(move || {
        for screen in door.incoming().flatten() {
            let Ok(mut out) = screen.try_clone() else { continue };
            let _ = out.set_write_timeout(Some(Duration::from_secs(2)));
            {
                let mut hub = hub();
                let hub = hub.as_mut().expect("создан");
                let all: Vec<Value> = hub.shown.iter().map(|(part, view)| line(part, view)).collect();
                if all.iter().any(|line| writeln!(out, "{line}").is_err()) {
                    continue;
                }
                hub.screen = Some(out);
            }
            let doors = doors.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(screen).lines().map_while(Result::ok) {
                    let Ok(said) = serde_json::from_str::<Value>(&line) else { continue };
                    let (Some(part), Some(what)) = (said["part"].as_str(), said["do"].as_str()) else { continue };
                    if let Some(door) = doors.get(part) {
                        let _ = door.send((what.into(), said["arg"].clone()));
                    }
                }
            });
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_changes_are_sent() {
        let mut shown = Map::new();
        assert_eq!(changes(&mut shown, json!({ "a": 1, "b": [1] })).len(), 2);
        assert_eq!(changes(&mut shown, json!({ "a": 1, "b": [1] })).len(), 0);
        assert_eq!(Value::Object(changes(&mut shown, json!({ "a": 1, "b": [2] }))), json!({ "b": [2] }));
    }

    #[test]
    fn a_new_screen_gets_everything_and_its_presses_arrive() {
        let path = std::env::temp_dir().join(format!("agos-link-{}.sock", std::process::id()));
        let (tx, rx) = std::sync::mpsc::channel();
        show("test", json!({ "a": 1 }));
        serve(&path, HashMap::from([("test", tx)])).unwrap();
        for _ in 0..2 {
            let mut screen = UnixStream::connect(&path).unwrap();
            let mut line = String::new();
            BufReader::new(&screen).read_line(&mut line).unwrap();
            assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), json!({ "part": "test", "set": { "a": 1 } }));
            writeln!(screen, "мусор\n{}", json!({ "part": "test", "do": "open", "arg": "x" })).unwrap();
            assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), ("open".to_string(), json!("x")));
        }
        let _ = std::fs::remove_file(path);
    }
}
