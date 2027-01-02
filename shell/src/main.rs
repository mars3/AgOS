//! Экран AgOS без рисования: что открыто, что с компьютером, что ответил ИИ. Рисует Quickshell (`shell/qml`).
//!
//! `agos-shell` без слов запускает экран, остальное передаёт просьбу уже запущенному.

mod ai;
mod assist;
mod backdrop;
mod bar;
mod control;
mod desk;
mod first;
mod guard;
mod hands;
mod home;
mod link;
mod looks;
mod net;
mod panel;
mod pilot;
mod say;
mod setup;
mod sound;
mod system;
mod task;
mod voice;

use agos_shell::windows;
use std::collections::HashMap;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};
use task::Part;

const QML: &str = "/usr/share/agos/shell";

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let ok = match words.first().map(String::as_str) {
        None => return screen(),
        Some("say") => say::aloud(&words[1..].join(" ")),
        Some("config") if words.len() == 1 => {
            println!("{}", setup::listing());
            true
        }
        Some("config") if words.len() != 3 || !setup::valid(&words[1], &words[2]) => {
            eprintln!("agos-shell config: такой настройки или значения нет. Список: agos-shell config");
            false
        }
        Some("config" | "settings" | "look" | "lock" | "talk" | "home" | "close" | "next" | "agents" | "main" | "raise" | "open" | "new" | "window") => control::tell(&words.join(" ")),
        Some(name) => {
            eprintln!("agos-shell: не знаю «{name}»");
            std::process::exit(2);
        }
    };
    std::process::exit(if ok { 0 } else { 1 });
}

fn screen() {
    let private = guard::private().unwrap_or_else(|| "/tmp".into());
    // Без root каталог готовить некому: так бывает только у разработчика.
    let _ = std::fs::create_dir_all(&private);
    // Лучше экран без новых программ, чем программа, которая нажимает кнопки за человека.
    let _door = match guard::close() {
        Ok(door) => Some(door),
        Err(e) => {
            eprintln!("agos-shell: {e}. Программы не откроются");
            None
        }
    };

    let (strip, panel, home, bar) = (task::post(), task::post(), task::post(), task::post());
    let (to_strip, to_panel, to_home, to_bar) = (strip.0.clone(), panel.0.clone(), home.0.clone(), bar.0.clone());
    windows::watch({
        let to_strip = to_strip.clone();
        move |list| {
            let _ = to_home.send(home::Message::Windows(list.clone()));
            let _ = to_bar.send(bar::Message::Windows(list));
            let _ = to_strip.send(assist::Message::Windows);
        }
    });
    let setup = task::post();
    let to_setup = setup.0.clone();
    control::serve({
        let (to_strip, to_panel, to_bar, to_home) = (to_strip.clone(), to_panel.clone(), bar.0.clone(), home.0.clone());
        move |word, arg| match word {
            "talk" => {
                // `key`: правый Ctrl в запасном labwc. Hyprland отдаёт его прямо экрану.
                if arg == "key" {
                    let _ = to_home.send(home::Message::Show);
                }
                to_strip.send(assist::Message::Call).is_ok()
            }
            "lock" => {
                desk::lock();
                true
            }
            // Клавиша открывает и закрывает, просьба и плитка только открывают.
            "settings" => to_setup.send(if arg == "toggle" { setup::Message::Toggle } else { setup::Message::Open }).is_ok(),
            "config" => arg.split_once(' ').is_some_and(|(key, value)| setup::valid(key, value) && to_setup.send(setup::Message::Set(key.into(), value.into())).is_ok()),
            "agents" => to_panel.send(panel::Message::Toggle).is_ok(),
            "main" => to_bar.send(bar::Message::AskMain).is_ok(),
            // `look back` или `look {заплатка}`: вид экрана из окна настроек и терминала (ADR 0065).
            "look" if arg == "back" => looks::back().is_ok(),
            "look" => looks::restyle(arg).map_err(|e| eprintln!("agos-shell look: {e}")).is_ok(),
            "open" => desk::launch(arg, None).is_ok(),
            "new" => desk::another(arg),
            "window" if arg == "menu" => to_bar.send(bar::Message::Menu(None)).is_ok(),
            "window" => windows::Act::parse(arg).is_some_and(|what| windows::manage(None, what)),
            _ => false,
        }
    });

    let mut doors = HashMap::new();
    let (part, start) = assist::Assist::new(to_strip.clone());
    doors.insert(assist::Assist::NAME, task::run(part, start, strip));
    doors.insert(panel::Panel::NAME, task::run(panel::Panel::new(to_strip.clone()), task::Task::none(), panel));
    let (part, start) = home::Home::new(to_strip.clone());
    doors.insert(home::Home::NAME, task::run(part, start, home));
    let (part, start) = bar::Bar::new(to_strip, to_panel);
    doors.insert(bar::Bar::NAME, task::run(part, start, bar));

    let (part, start) = setup::Setup::new();
    doors.insert(setup::Setup::NAME, task::run(part, start, setup));

    let (part, start) = first::First::new();
    doors.insert(first::First::NAME, task::run(part, start, task::post()));

    // Композитор упал, пока экран был заблокирован: новый не должен открыться без пароля.
    if guard::runtime().is_some_and(|run| run.join("locked").exists()) {
        desk::lock();
    }

    let socket = private.join("agos-ui.sock");
    if let Err(e) = link::serve(&socket, doors) {
        eprintln!("{}: {e}", socket.display());
        std::process::exit(1);
    }
    looks::publish();
    draw(&socket);
}

/// Держит Quickshell. Упал: через секунду появится снова и получит весь вид заново.
/// Падает раз за разом: экрана нет, пусть решает `agos-desktop`.
fn draw(socket: &Path) {
    let qml = std::env::var_os("AGOS_QML").map_or_else(|| QML.into(), PathBuf::from);
    let mut falls = 0;
    while falls < 5 {
        let began = Instant::now();
        let mut quickshell = Command::new("quickshell");
        quickshell.arg("-p").arg(&qml).env("AGOS_UI", socket);
        // Без agos-shell рисовать нечего, а новый agos-shell запустит свой Quickshell: полос стало бы две.
        // SAFETY: между fork и exec только один системный вызов.
        unsafe {
            quickshell.pre_exec(|| match libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) {
                0 => Ok(()),
                _ => Err(std::io::Error::last_os_error()),
            });
        }
        let end = quickshell.status();
        eprintln!("quickshell: {end:?}");
        falls = if began.elapsed() > Duration::from_secs(30) { 0 } else { falls + 1 };
        std::thread::sleep(Duration::from_secs(1));
    }
    std::process::exit(1);
}
