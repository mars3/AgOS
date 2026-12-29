//! Свой рабочий стол агента (ADR 0054).
//!
//! Отдельный композитор labwc без экрана: у него свои курсор, клавиатура, окна и буфер обмена, а ввод
//! человека туда не попадает. Всё на нём идёт от пользователя `agos-pilot`, который не видит ни
//! файлов человека, ни его сеанса. Окна читаются и нажимаются по названиям кнопок тем же кодом,
//! что и на экране человека (`hands.rs`), поля паролей не заполняются никогда.
//!
//! Просьбы приходят только от `agos-tools` (протокол `control/src/desk.rs`). Пока просьб нет,
//! композитор не запущен. Человек видит состояние и останавливает стол через полосу.

#[path = "../desk.rs"]
#[allow(dead_code)]
mod desk;
#[path = "../hands.rs"]
mod hands;
#[path = "../../../voice/src/peer.rs"]
#[allow(dead_code)]
mod peer;

use agos_shell::{apps, windows};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const USER: &str = "agos-pilot";
/// Что агенту можно открыть у себя. Терминала и окон настройки здесь нет.
const APPS: &[&str] = &["agos-browser", "agos-editor"];
/// Без просьб так долго стол закрывается и освобождает память.
const IDLE: u64 = 600;

fn var(name: &str, or: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| or.into())
}

/// Куда смотрит человек: состояние, снимок и сокет для «Стоп».
fn shared() -> PathBuf {
    var("AGOS_PILOT_SHARE", "/run/agos/pilot").into()
}

static LAST: AtomicU64 = AtomicU64::new(0);
static STARTED: OnceLock<Instant> = OnceLock::new();
static DESK: Mutex<Option<Child>> = Mutex::new(None);

fn now() -> u64 {
    STARTED.get_or_init(Instant::now).elapsed().as_secs()
}

fn main() {
    if let Err(e) = run() {
        eprintln!("agos-pilot: {e}");
        std::process::exit(1);
    }
}

fn run() -> std::io::Result<()> {
    let fail = std::io::Error::other;
    // От root: прячет от стола агента файлы и сеанс человека и становится своим пользователем.
    if peer::me().uid == 0 {
        confine()?;
        // SAFETY: потоков ещё нет.
        unsafe {
            for (name, value) in [("HOME", "/var/agos/pilot"), ("USER", USER), ("LOGNAME", USER), ("LANG", "ru_RU.UTF-8")] {
                std::env::set_var(name, value);
            }
        }
    }
    let run = var("XDG_RUNTIME_DIR", "/run/agos-pilot");
    // SAFETY: потоков ещё нет.
    unsafe {
        std::env::set_var("XDG_RUNTIME_DIR", &run);
        std::env::set_var("WAYLAND_DISPLAY", "wayland-0");
        std::env::remove_var("AGOS_RUN");
    }
    let human: u32 = match std::env::var("AGOS_HUMAN_UID") {
        Ok(uid) => uid.parse().map_err(|_| fail("AGOS_HUMAN_UID не число"))?,
        Err(_) => peer::find("agos").ok_or_else(|| fail("нет пользователя agos"))?.uid,
    };
    // Прошлый стол мог оставить программы: у этого пользователя чужих процессов нет.
    sweep();
    forget();
    stop_door(human)?;
    std::thread::spawn(|| {
        loop {
            std::thread::sleep(Duration::from_secs(5));
            if DESK.lock().is_ok_and(|d| d.is_some()) && now() - LAST.load(Ordering::Relaxed) > IDLE {
                close();
            }
        }
    });
    let socket = var("AGOS_PILOT_SOCKET", "/run/agos/pilot.sock");
    loop {
        if let Ok(s) = UnixStream::connect(&socket) {
            let _ = answer(&s);
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Своё пространство монтирования без домашних папок людей, их сеансов, дисков и системной шины.
fn confine() -> std::io::Result<()> {
    let me = peer::find(USER).ok_or_else(|| std::io::Error::other("нет пользователя agos-pilot"))?;
    let check = |code: libc::c_int| if code == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) };
    // SAFETY: строки кончаются нулём, потоков ещё нет.
    unsafe {
        check(libc::unshare(libc::CLONE_NEWNS))?;
        check(libc::mount(std::ptr::null(), c"/".as_ptr(), std::ptr::null(), libc::MS_REC | libc::MS_PRIVATE, std::ptr::null()))?;
        for place in [c"/home", c"/root", c"/media", c"/mnt", c"/run/user", c"/run/dbus"] {
            if std::path::Path::new(std::ffi::OsStr::new(place.to_str().unwrap_or_default())).is_dir() {
                check(libc::mount(c"none".as_ptr(), place.as_ptr(), c"tmpfs".as_ptr(), libc::MS_NOSUID | libc::MS_NODEV, c"mode=0755,size=1m".as_ptr().cast()))?;
            }
        }
    }
    peer::become_user(me)
}

/// Все процессы своего пользователя, кроме себя. Только под `agos-pilot`: чужие так не убить по ошибке.
fn sweep() {
    if peer::find(USER).is_some_and(|u| u.uid == peer::me().uid) {
        // SAFETY: -1 значит «все, кому мне можно», себя ядро пропускает.
        unsafe { libc::kill(-1, libc::SIGKILL) };
        // Иначе убитые остаются зомби.
        while unsafe { libc::waitpid(-1, std::ptr::null_mut(), libc::WNOHANG) } > 0 {}
    }
}

fn forget() {
    let _ = std::fs::remove_file(shared().join("state.json"));
    let _ = std::fs::remove_file(shared().join("view.png"));
}

/// Закрыть стол. Процесс выходит, и служба поднимает его чистым: список окон держит прежний композитор.
fn close() -> ! {
    if let Some(mut child) = DESK.lock().ok().and_then(|mut desk| desk.take()) {
        let _ = child.kill();
        let _ = child.wait();
    }
    sweep();
    forget();
    std::process::exit(0);
}

fn start() -> Result<(), String> {
    let mut desk = DESK.lock().map_err(|_| "Стол агента сломался")?;
    if desk.is_some() {
        return Ok(());
    }
    let socket = PathBuf::from(var("XDG_RUNTIME_DIR", "")).join("wayland-0");
    let _ = std::fs::remove_file(&socket);
    let mut labwc = Command::new("labwc");
    labwc.args(["-C", &var("AGOS_PILOT_CONFIG", "/etc/agos/pilot")]);
    // Рисует процессор в памяти: ни видеокарты, ни клавиатуры, ни мыши компьютера здесь нет.
    labwc.envs([("WLR_BACKENDS", "headless"), ("WLR_RENDERER", "pixman"), ("WLR_LIBINPUT_NO_DEVICES", "1"), ("LIBSEAT_BACKEND", "builtin")]);
    labwc.env_remove("WAYLAND_DISPLAY").stdin(Stdio::null()).process_group(0);
    let child = labwc.spawn().map_err(|e| format!("Стол агента не запустился: {e}"))?;
    let until = Instant::now() + Duration::from_secs(8);
    while UnixStream::connect(&socket).is_err() {
        if Instant::now() > until {
            let mut child = child;
            let _ = child.kill();
            let _ = child.wait();
            return Err("Стол агента не запустился".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    *desk = Some(child);
    // Своя клавиатура: без неё на столе нет фокуса ввода, и программы не принимают текст в поля.
    // wtype заводит виртуальную клавиатуру и держит её, пока спит. Нажатий он не делает.
    if let Err(e) = Command::new("wtype").args(["-s", "2147483647"]).stdin(Stdio::null()).spawn() {
        eprintln!("agos-pilot: клавиатуры стола нет: {e}");
    }
    windows::watch(|list| {
        // Название окна пишет сайт, поэтому человеку показываем только имя программы.
        let all = apps::load();
        let front = list.iter().find(|w| w.active).or(list.last());
        let app = front.map_or("", |w| all.iter().find(|a| a.owns(&w.app)).map_or("программа", |a| a.name.as_str()));
        tell(app);
    });
    tell("");
    Ok(())
}

fn tell(app: &str) {
    let dir = shared();
    let new = dir.join("state.new");
    let done = std::fs::write(&new, serde_json::json!({ "app": app }).to_string()).and_then(|()| std::fs::set_permissions(&new, PermissionsExt::from_mode(0o640))).and_then(|()| std::fs::rename(&new, dir.join("state.json")));
    if let Err(e) = done {
        eprintln!("agos-pilot: состояние не записано: {e}");
    }
}

fn answer(mut s: &UnixStream) -> std::io::Result<()> {
    for line in BufReader::new(s).lines() {
        let line = line?;
        LAST.store(now(), Ordering::Relaxed);
        let parts: Vec<&str> = line.split('\t').collect();
        let (word, text) = match act(&parts) {
            Ok(t) => ("ok", t),
            Err(t) => ("no", t),
        };
        writeln!(s, "{word}\t{text}")?;
        if parts == ["stop"] {
            close();
        }
    }
    Ok(())
}

fn act(parts: &[&str]) -> Result<String, String> {
    match parts {
        ["open", id, ..] if !APPS.contains(id) => Err("У себя агент открывает только браузер и редактор".into()),
        ["open", ..] => {
            start()?;
            desk::act(parts, &|_| false)
        }
        ["stop"] => Ok("Стол агента закрыт".into()),
        ["find" | "press" | "look" | "field" | "write" | "close" | "active", ..] => {
            if DESK.lock().is_ok_and(|d| d.is_none()) {
                return Err("Стол агента ещё не открыт. Сначала откройте у себя приложение".into());
            }
            desk::act(parts, &|_| false)
        }
        _ => Err("Этого стол агента не умеет".into()),
    }
}

/// Человек: `stop` закрывает стол, `shot` кладёт свежий снимок в `view.png`.
fn stop_door(human: u32) -> std::io::Result<()> {
    let at = shared().join("control.sock");
    let _ = std::fs::remove_file(&at);
    let door = UnixListener::bind(&at)?;
    // Группа сокета это группа человека (каталог с setgid), а кто пришёл, проверяется ниже.
    std::fs::set_permissions(&at, PermissionsExt::from_mode(0o660))?;
    std::thread::spawn(move || {
        for mut s in door.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(human) || s.set_read_timeout(Some(Duration::from_secs(2))).is_err() {
                continue;
            }
            let mut said = String::new();
            let _ = (&s).take(16).read_to_string(&mut said);
            match said.trim() {
                "stop" => close(),
                "shot" => {
                    let _ = writeln!(s, "{}", if shot() { "ok" } else { "no" });
                }
                _ => {}
            }
        }
    });
    Ok(())
}

fn shot() -> bool {
    if DESK.lock().is_ok_and(|d| d.is_none()) {
        return false;
    }
    let dir = shared();
    let new = dir.join("view.new");
    Command::new("grim").arg(&new).stdin(Stdio::null()).status().is_ok_and(|s| s.success())
        && std::fs::set_permissions(&new, PermissionsExt::from_mode(0o640)).is_ok()
        && std::fs::rename(&new, dir.join("view.png")).is_ok()
}
