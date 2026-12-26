//! Клавиши композитора и команды терминала: `agos-shell home` передаёт слово уже запущенному экрану.
//!
//! Сокет доступен всем программам человека, поэтому слова здесь только безобидные: показать окно,
//! начать разговор. Права ИИ всё равно спрашивает служба прав.

use crate::guard;
use agos_shell::windows;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::Duration;

fn socket() -> Option<PathBuf> {
    Some(guard::runtime()?.join("agos-shell.sock"))
}

/// Передаёт слово экрану. `false`: экран не запущен или не смог.
pub fn tell(words: &str) -> bool {
    let Some(mut s) = socket().and_then(|p| UnixStream::connect(p).ok()) else { return false };
    let mut answer = String::new();
    let _ = s.set_read_timeout(Some(Duration::from_secs(10)));
    writeln!(s, "{words}").is_ok() && s.read_to_string(&mut answer).is_ok() && answer == "ok\n"
}

/// `other`: слова, которые относятся к частям экрана. `None`: такого слова нет.
pub fn serve(other: impl Fn(&str, &str) -> bool + Send + Sync + Clone + 'static) {
    let Some(path) = socket() else { return };
    let _ = std::fs::remove_file(&path);
    let door = match UnixListener::bind(&path) {
        Ok(door) => door,
        Err(e) => return eprintln!("{}: {e}", path.display()),
    };
    std::thread::spawn(move || {
        for mut s in door.incoming().flatten() {
            let other = other.clone();
            std::thread::spawn(move || {
                let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
                let mut line = String::new();
                if BufReader::new((&s).take(4096)).read_line(&mut line).is_err() {
                    return;
                }
                let (word, arg) = line.trim_end().split_once(' ').unwrap_or((line.trim_end(), ""));
                let done = match word {
                    "home" => windows::home(),
                    // Клавиша закрывает то окно, которое видно. Домашний экран закрыть нельзя.
                    "close" => windows::front().is_some_and(|front| windows::close(|w| w.id == front.id)),
                    "next" => windows::next(arg == "back").is_some(),
                    "raise" => windows::show(|w| w.app == arg),
                    _ => other(word, arg),
                };
                let _ = s.write_all(if done { b"ok\n" } else { b"no\n" });
            });
        }
    });
}
