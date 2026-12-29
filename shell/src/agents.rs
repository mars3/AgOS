//! Агенты для всего экрана (ADR 0030): кто подключён, кто главный, сбои программ и просьбы к окну «Агенты».

#[path = "../../cloud/src/wire.rs"]
#[allow(dead_code)]
pub mod cloud;
#[path = "../../control/src/crash.rs"]
#[allow(dead_code)]
pub mod crash;
#[path = "../../agent/src/rules.rs"]
#[allow(dead_code)]
pub mod rules;

use crate::code::{self, Account};
use cloud::{Agent, Ask, Reply};
use crash::Crash;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

const MANAGE: &str = "/run/agos/cloud.sock";
/// Окно программы «Агенты».
pub const WINDOW: &str = "agos-agents";
/// Свой ИИ этого компьютера среди собеседников.
pub const OWN: &str = "own";

/// Просьба к службе подключений. Проверка ключа идёт через интернет, поэтому ждём долго.
pub fn manage(ask: &Ask) -> Result<Reply, String> {
    let talk = || -> std::io::Result<Reply> {
        let mut s = UnixStream::connect(MANAGE)?;
        s.set_read_timeout(Some(Duration::from_secs(90)))?;
        writeln!(s, "{}", serde_json::to_string(ask)?)?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    match talk() {
        Ok(Reply::Error(why)) => Err(why),
        Ok(reply) => Ok(reply),
        Err(_) => Err("Служба внешних ИИ не отвечает".into()),
    }
}

/// Главный агент. Не выбран или уже отключён: первый подключённый, затем первый аккаунт
/// Claude Code или Codex, а без них ИИ компьютера.
pub fn main_agent(agents: &[Agent]) -> String {
    let chosen = rules::main_agent().filter(|id| id == OWN || agents.iter().any(|a| a.id == *id) || account(id).is_some());
    let first = || agents.first().map(|a| a.id.clone()).or_else(|| code::accounts().first().map(Account::id));
    chosen.or_else(first).unwrap_or_else(|| OWN.into())
}

/// Аккаунт Claude Code или Codex, если он ещё есть.
pub fn account(id: &str) -> Option<Account> {
    Account::from_id(id).filter(Account::exists)
}

/// 950, 12 тыс., 3,4 млн.
pub fn short(n: u64) -> String {
    match n {
        0..1000 => n.to_string(),
        1000..1_000_000 => format!("{} тыс.", n.div_ceil(1000)).replace("1000 тыс.", "1 млн"),
        _ => format!("{:.1} млн", n as f64 / 1e6).replace('.', ","),
    }
}

/// Что показать в окне «Агенты».
#[derive(Clone, Debug, PartialEq)]
pub enum Show {
    Window,
    /// Разговор с одним агентом. `main`: с главным.
    Ask(String),
    Connect,
    Rules,
    /// Локальная модель.
    Model,
    Crash(String),
    Game,
}

impl Show {
    pub fn from_words(words: &[String]) -> Option<Show> {
        let words: Vec<_> = words.iter().map(String::as_str).collect();
        Some(match words[..] {
            [] => Show::Window,
            ["ask"] => Show::Ask("main".into()),
            ["ask", id] => Show::Ask(id.into()),
            ["connect"] => Show::Connect,
            ["rules"] => Show::Rules,
            ["model"] => Show::Model,
            ["crash", id] => Show::Crash(id.into()),
            ["game"] => Show::Game,
            _ => return None,
        })
    }

    fn words(&self) -> Vec<&str> {
        match self {
            Show::Window => vec![],
            Show::Ask(id) => vec!["ask", id],
            Show::Connect => vec!["connect"],
            Show::Rules => vec!["rules"],
            Show::Model => vec!["model"],
            Show::Crash(id) => vec!["crash", id],
            Show::Game => vec!["game"],
        }
    }

    /// Открывает окно или передаёт просьбу уже открытому.
    pub fn open(&self) {
        let child = crate::apps::command("agos-agents").args(self.words()).stdin(Stdio::null()).spawn();
        match child {
            Ok(mut c) => drop(std::thread::spawn(move || c.wait())),
            Err(e) => eprintln!("agos-agents: {e}"),
        }
    }

    /// Просьба к Claude Code или Codex: они живут в своём окне, а не в «Агентах».
    pub fn elsewhere(&self) -> Option<(Account, code::Task)> {
        let id = match self {
            Show::Ask(id) if id != "main" => id.clone(),
            Show::Ask(_) | Show::Crash(_) | Show::Game => rules::main_agent()?,
            _ => return None,
        };
        Some((account(&id)?, self.task()))
    }

    pub fn task(&self) -> code::Task {
        match self {
            Show::Crash(id) => code::Task::Crash(id.clone()),
            Show::Game => code::Task::Game,
            _ => code::Task::Talk,
        }
    }

    /// `true`: окно уже открыто и просьбу приняло.
    pub fn send(&self) -> bool {
        let Some(mut s) = runtime("agos-agents.sock").and_then(|p| UnixStream::connect(p).ok()) else { return false };
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        let mut line = String::new();
        writeln!(s, "{}", self.words().join("\t")).is_ok() && BufReader::new(s).read_line(&mut line).is_ok() && line == "ok\n"
    }
}

fn runtime(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join(name))
}

/// Просьбы к открытому окну. `take` возвращает `false`, если слушать больше некому.
pub fn listen(take: impl Fn(Show) -> bool) {
    let Some(path) = runtime("agos-agents.sock") else { return };
    let _ = fs::remove_file(&path);
    let Ok(l) = UnixListener::bind(path) else { return };
    for mut s in l.incoming().flatten() {
        let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
        let mut line = String::new();
        if BufReader::new(&s).read_line(&mut line).is_err() {
            continue;
        }
        let words: Vec<String> = line.trim_end().split('\t').filter(|w| !w.is_empty()).map(Into::into).collect();
        if let Some(show) = Show::from_words(&words) {
            if !take(show) {
                return;
            }
            let _ = s.write_all(b"ok\n");
        }
    }
}

/// Приглашение настроить ИИ висит на полосе, пока панель агентов не открыли хотя бы раз.
pub fn invited() -> bool {
    config("agents-opened").is_none_or(|p| p.exists())
}

pub fn set_invited() {
    if !invited() {
        append(config("agents-opened"), "1");
    }
}

/// Первый запуск пройден. Нет домашней папки: спрашивать негде и незачем.
pub fn first_run_done() -> bool {
    config("first-run").is_none_or(|p| p.exists())
}

pub fn set_first_run_done() {
    if !first_run_done() {
        append(config("first-run"), "1");
    }
}

fn config(name: &str) -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("HOME")?).join(".config/agos").join(name))
}

fn crash_dir() -> PathBuf {
    std::env::var_os("AGOS_CRASHES").map_or_else(|| crash::DIR.into(), PathBuf::from)
}

fn lines(path: Option<PathBuf>) -> Vec<String> {
    path.and_then(|p| fs::read_to_string(p).ok()).unwrap_or_default().lines().map(Into::into).collect()
}

fn append(path: Option<PathBuf>, line: &str) {
    let Some(path) = path else { return };
    let _ = fs::create_dir_all(path.parent().unwrap_or(Path::new("/")));
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{}", line.replace('\n', " "));
    }
}

/// Сбои, о которых человек ещё не знает.
pub fn crashes() -> Vec<Crash> {
    let (seen, muted) = (lines(runtime("agos-crash-seen")), muted());
    // О браузере уже говорит карточка с готовым советом.
    let told = offer().is_some_and(|o| o.browser());
    crash::load(&crash_dir()).into_iter().filter(|c| !seen.contains(&c.id) && !muted.contains(&c.program) && !(told && is_browser(c))).collect()
}

fn is_browser(c: &Crash) -> bool {
    c.program.contains("firefox")
}

/// Готовое предложение, когда упал браузер или отпал Wi-Fi (ADR 0042). Пишет его agos-root.
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct Offer {
    pub id: String,
    pub title: String,
    pub text: String,
    /// Просьбы своему ИИ. Второй может не быть.
    pub ask: String,
    pub fix: String,
}

impl Offer {
    fn browser(&self) -> bool {
        self.id.starts_with("browser")
    }
}

fn offer() -> Option<Offer> {
    let path = std::env::var_os("AGOS_TROUBLE").map_or_else(|| "/run/agos/trouble.json".into(), PathBuf::from);
    serde_json::from_str::<Offer>(&fs::read_to_string(path).ok()?).ok().filter(|o| !o.id.is_empty() && !o.title.is_empty())
}

/// Предложение, которое человек ещё не скрыл.
pub fn fresh_offer() -> Option<Offer> {
    offer().filter(|o| !lines(runtime("agos-crash-seen")).contains(&o.id))
}

/// Человек скрыл предложение. Запись о том же сбое браузера следом не показывается.
pub fn hide_offer(o: &Offer) {
    if o.browser() {
        crash::load(&crash_dir()).iter().filter(|c| is_browser(c)).for_each(|c| seen(&c.id));
    }
    seen(&o.id);
}

pub fn crash(id: &str) -> Option<Crash> {
    crash::load(&crash_dir()).into_iter().find(|c| c.id == id)
}

pub fn seen(id: &str) {
    append(runtime("agos-crash-seen"), id);
}

/// О каких программах не сообщать.
pub fn muted() -> Vec<String> {
    lines(config("crash-mute"))
}

pub fn mute(program: &str) {
    append(config("crash-mute"), program);
}

pub fn unmute_all() {
    if let Some(path) = config("crash-mute") {
        let _ = fs::remove_file(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_numbers_are_short() {
        assert_eq!([0, 950, 1000, 11_400, 999_999, 3_400_000].map(short), ["0", "950", "1 тыс.", "12 тыс.", "1 млн", "3,4 млн"]);
    }

    #[test]
    fn request_survives_the_way() {
        for show in [Show::Window, Show::Ask("main".into()), Show::Connect, Show::Rules, Show::Crash("5-1".into()), Show::Game] {
            let words: Vec<String> = show.words().into_iter().map(Into::into).collect();
            assert_eq!(Show::from_words(&words), Some(show));
        }
        assert_eq!(Show::from_words(&["чушь".into()]), None);
    }
}
