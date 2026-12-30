//! Руки ИИ в сеансе человека: открыть программу, показать или закрыть окно, позвонить.
//!
//! Просьбы приходят только от `agos-tools`, который уже получил разрешение службы прав.
//! Протокол описан в `control/src/desk.rs`.

use crate::hands;
use agos_shell::{apps, windows};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::sync::mpsc;
use std::time::{Duration, Instant};

const SOCKET: &str = "/run/agos/desk.sock";
/// Дольше окна не ждём: программа открывается, человек это увидит сам.
const PATIENCE: Duration = Duration::from_secs(7);

/// Пора звонить.
#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub time: String,
    /// Компьютер был выключен, время прошло.
    pub late: bool,
    pub text: String,
    /// Звуковая карта, на которой звонить.
    pub card: String,
}

/// Просьбы, которые исполняет только экран человека, а не стол агента. `None`: слово не его.
pub type Screen = fn(&[&str]) -> Option<Result<String, String>>;

/// Держит связь, пока живёт процесс. `ring` возвращает `false`, если звонить некому.
pub fn serve(screen: Screen, ring: impl Fn(Ring) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let path = std::env::var("AGOS_DESK_SOCKET").unwrap_or_else(|_| SOCKET.into());
        loop {
            if let Ok(s) = UnixStream::connect(&path) {
                let _ = answer(&s, screen, &ring);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
}

fn answer(mut s: &UnixStream, screen: Screen, ring: &impl Fn(Ring) -> bool) -> std::io::Result<()> {
    for line in BufReader::new(s).lines() {
        let line = line?;
        let parts: Vec<_> = line.split('\t').collect();
        let (word, text) = match screen(&parts).unwrap_or_else(|| act(&parts, ring)) {
            Ok(t) => ("ok", t),
            Err(t) => ("no", t),
        };
        writeln!(s, "{word}\t{text}")?;
    }
    Ok(())
}

pub fn act(parts: &[&str], ring: &impl Fn(Ring) -> bool) -> Result<String, String> {
    match parts {
        ["open", id] => launch(id, None),
        ["open", id, what] => launch(id, Some(what)),
        ["close", app] => {
            let known = apps::load().into_iter().find(|a| a.window == *app);
            let ours: Vec<_> = windows::list().into_iter().filter(|w| w.app == *app || known.as_ref().is_some_and(|a| a.owns(&w.app))).collect();
            // Окно только просят закрыться: спросить о несохранённом программа успеет.
            let closed = ours.iter().filter(|w| windows::close(|o| o.id == w.id)).count();
            if closed > 0 { Ok(String::new()) } else { Err("Это приложение и так закрыто".into()) }
        }
        ["show", "home"] if windows::home() => Ok("Домашний экран".into()),
        ["show", "next"] => {
            let next = windows::next(false).ok_or("Открытых приложений нет")?;
            Ok(format!("Окно «{}»", next.title.replace(['\t', '\n', '\r'], " ")))
        }
        ["active"] => Ok(windows::front().map_or(String::new(), |w| w.app)),
        ["find", said] => hands::find(said),
        ["press", id] => hands::press(id),
        ["focus", id] => hands::focus(id),
        ["look"] => hands::look(),
        ["site"] => Ok(hands::site().unwrap_or_default()),
        ["mark"] => hands::mark(),
        ["seek", text] => hands::seek(text),
        ["field", said] => hands::field(said),
        ["write", id, text] => hands::write(id, text),
        ["ring", time, late, card, text] => {
            let told = ring(Ring { time: (*time).into(), late: *late == "late", text: (*text).into(), card: (*card).into() });
            if told { Ok(String::new()) } else { Err(String::new()) }
        }
        _ => Err(String::new()),
    }
}

/// Ещё одно окно, даже если такое уже открыто: терминалов нужно несколько.
pub fn another(id: &str) -> bool {
    let Some(app) = apps::load().into_iter().find(|a| a.id == id) else { return false };
    std::thread::spawn(move || apps::run(&app, None));
    true
}

/// Блокировка экрана (ADR 0051). `agos-lock` живёт, пока экран не откроют паролем, и второй раз не запускается.
pub fn lock() {
    std::thread::spawn(|| {
        if let Err(e) = std::process::Command::new("/usr/libexec/agos-lock").status() {
            eprintln!("agos-lock: {e}");
        }
    });
}

pub fn launch(id: &str, what: Option<&str>) -> Result<String, String> {
    let app = apps::load().into_iter().find(|a| a.id == id).ok_or("Такого приложения нет")?;
    let show = || windows::show(|w| app.owns(&w.app));
    let already = show();
    if already && what.is_none() {
        return Ok(String::new());
    }
    let (tx, rx) = mpsc::channel();
    let (run, what) = (app.clone(), what.map(String::from));
    std::thread::spawn(move || tx.send(apps::run(&run, what.as_deref())));
    let mut until = Instant::now() + PATIENCE;
    while Instant::now() < until {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(false) => return Err(format!("«{}» не открывается", app.name)),
            // Вторая копия передала просьбу первой: её окно вот-вот покажется.
            Ok(true) => until = until.min(Instant::now() + Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected) => std::thread::sleep(Duration::from_millis(100)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if !already && show() {
            return Ok(String::new());
        }
    }
    show();
    Ok(String::new())
}
