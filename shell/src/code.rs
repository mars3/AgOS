//! Официальные программы сервисов, Claude Code и Codex (ADR 0031): аккаунты человека, пределы подписки
//! и запуск в своём окне. Ставит и запускает их `agos-code`.
//!
//! У каждого аккаунта своя домашняя папка, поэтому вход, настройки и история не смешиваются.
//! Вход человек делает в самой программе. AgOS его ключей не читает.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Read;
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::{SystemTime, UNIX_EPOCH};

/// Окно программы `foot` с агентом внутри.
pub const WINDOW: &str = "agos-code";
/// Сюда в папке аккаунта Claude Code записываются пределы.
pub const LIMITS: &str = ".agos-limits.json";
const MAX_NAME: usize = 30;

#[derive(Debug, PartialEq)]
pub struct Kind {
    pub id: &'static str,
    pub name: &'static str,
    pub company: &'static str,
    pub plans: &'static str,
    pub terms: &'static str,
}

pub const KINDS: [Kind; 2] = [
    Kind { id: "claude", name: "Claude Code", company: "Anthropic", plans: "Claude Pro или Max", terms: "https://code.claude.com/docs/en/legal-and-compliance" },
    Kind { id: "codex", name: "Codex", company: "OpenAI", plans: "ChatGPT Plus или Pro", terms: "https://openai.com/policies/" },
];

#[derive(Clone, Debug, PartialEq)]
pub struct Account {
    pub kind: &'static Kind,
    pub name: String,
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| "/home/agos".into(), PathBuf::from)
}

pub fn root() -> PathBuf {
    home().join(".local/share/agos/code")
}

/// Имя становится папкой, поэтому без косых черт и точек впереди.
pub fn good_name(name: &str) -> bool {
    let letters = |c: char| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.');
    (1..=MAX_NAME).contains(&name.chars().count()) && name.trim() == name && name.starts_with(char::is_alphanumeric) && name.chars().all(letters)
}

impl Account {
    pub fn id(&self) -> String {
        format!("{}:{}", self.kind.id, self.name)
    }

    pub fn from_id(id: &str) -> Option<Account> {
        let (kind, name) = id.split_once(':')?;
        let kind = KINDS.iter().find(|k| k.id == kind)?;
        good_name(name).then(|| Account { kind, name: name.into() })
    }

    pub fn title(&self) -> String {
        format!("{}, {}", self.kind.name, self.name)
    }

    /// Домашняя папка аккаунта. Внутри песочницы это `/home/agos`.
    pub fn dir(&self) -> PathBuf {
        root().join("accounts").join(self.kind.id).join(&self.name)
    }

    pub fn exists(&self) -> bool {
        fs::symlink_metadata(self.dir()).is_ok_and(|m| m.is_dir())
    }

    /// Общие правила и навыки попадают в папку ссылками, один раз. Дальше папка принадлежит программе
    /// из песочницы: она может оставить в ней любую ссылку, поэтому снаружи туда больше не пишем.
    pub fn create(&self) -> std::io::Result<()> {
        if self.exists() {
            return Ok(());
        }
        let claude = self.kind.id == "claude";
        let dir = self.dir().join(if claude { ".claude" } else { ".codex" });
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        symlink("../.agents/AGENTS.md", dir.join(if claude { "CLAUDE.md" } else { "AGENTS.md" }))?;
        // Codex читает `~/.agents/skills` сам.
        if claude { symlink("../.agents/skills", dir.join("skills")) } else { Ok(()) }
    }

    /// Вместе со входом и историей разговоров.
    pub fn remove(&self) -> std::io::Result<()> {
        let _ = fs::remove_file(self.outside_limits());
        fs::remove_dir_all(self.dir())
    }

    /// Пределы Codex узнаёт `agos-code` снаружи.
    pub fn outside_limits(&self) -> PathBuf {
        root().join("limits").join(format!("{}.json", self.id()))
    }

    /// Файл Claude Code пишет программа из песочницы, поэтому верить ему нельзя: только обычный и небольшой.
    pub fn limits(&self) -> Option<Limits> {
        let path = if self.kind.id == "codex" { self.outside_limits() } else { self.dir().join(LIMITS) };
        fs::symlink_metadata(&path).ok().filter(|m| m.is_file())?;
        let mut text = String::new();
        fs::File::open(path).ok()?.take(4096).read_to_string(&mut text).ok()?;
        serde_json::from_str(&text).ok()
    }

    /// Открывает агента в его окне. `task` человек увидит до отправки.
    pub fn open(&self, task: Task) {
        let mut c = crate::apps::command("foot");
        c.args(["--config=/usr/share/agos/foot.ini", &format!("--app-id={WINDOW}"), &format!("--title={}", self.title()), "agos-code", "run", &self.id()]);
        match task {
            Task::Talk => {}
            Task::New => drop(c.arg("new")),
            Task::Game => drop(c.arg("game")),
            Task::Crash(id) => drop(c.args(["crash", &id])),
        }
        match c.stdin(Stdio::null()).spawn() {
            Ok(mut c) => drop(std::thread::spawn(move || c.wait())),
            Err(e) => eprintln!("foot: {e}"),
        }
    }

    /// Codex отвечает о пределах сам, без вопроса модели. Claude Code сообщает их только во время разговора.
    pub fn refresh(&self) {
        let fresh = self.limits().is_some_and(|l| now().saturating_sub(l.at) < 300);
        if self.kind.id == "codex" && !fresh && self.dir().join(".codex/auth.json").exists() {
            let _ = crate::apps::command("agos-code").args(["limits", &self.id()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
    }
}

/// Программа уже скачана.
pub fn installed(kind: &Kind) -> bool {
    root().join("programs").join(kind.id).join("current").exists()
}

pub enum Task {
    Talk,
    /// Только что подключён: человек уже согласился поставить программу, остался вход.
    New,
    Game,
    Crash(String),
}

pub fn accounts() -> Vec<Account> {
    let mut all: Vec<Account> = vec![];
    for kind in &KINDS {
        let names = fs::read_dir(root().join("accounts").join(kind.id)).into_iter().flatten().flatten();
        let mut names: Vec<String> = names.filter_map(|f| f.file_name().into_string().ok()).filter(|n| good_name(n)).collect();
        names.sort();
        all.extend(names.into_iter().map(|name| Account { kind, name }).filter(Account::exists));
    }
    all
}

/// Имя, которого ещё нет: «Основной», потом «Основной 2».
pub fn free_name(kind: &Kind, all: &[Account]) -> String {
    let taken = |n: &str| all.iter().any(|a| a.kind == kind && a.name == n);
    std::iter::once("Основной".to_string()).chain((2..).map(|i| format!("Основной {i}"))).find(|n| !taken(n)).expect("чисел хватит")
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Сколько процентов потрачено.
    pub used: f64,
    /// Когда начнётся заново, секунды Unix.
    pub resets: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub hours: Option<Window>,
    pub week: Option<Window>,
    /// Когда узнали.
    pub at: u64,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

impl Window {
    /// После сброса счёт идёт с нуля, даже если программа ещё об этом не сказала.
    pub fn percent(&self, now: u64) -> u8 {
        if self.resets <= now { 0 } else { self.used.clamp(0.0, 100.0).round() as u8 }
    }

    /// «сброс через 2 ч 10 мин».
    pub fn left(&self, now: u64) -> String {
        let minutes = self.resets.saturating_sub(now).div_ceil(60);
        match (minutes / 1440, minutes / 60 % 24, minutes % 60) {
            (0, 0, 0) => "предел обновился".into(),
            (0, 0, m) => format!("сброс через {m} мин"),
            (0, h, m) => format!("сброс через {h} ч {m} мин"),
            (d, h, _) => format!("сброс через {d} д {h} ч"),
        }
    }
}

impl Limits {
    pub fn windows(&self) -> impl Iterator<Item = (&'static str, Window)> {
        [("5 часов", self.hours), ("неделя", self.week)].into_iter().filter_map(|(n, w)| Some((n, w?)))
    }

    /// Claude Code называет пределы только во время разговора, поэтому цифры могут быть старыми.
    /// Свежие, моложе четверти часа, не помечаются.
    pub fn old(&self, now: u64) -> Option<String> {
        let minutes = now.saturating_sub(self.at) / 60;
        let ago = match minutes {
            0..15 => return None,
            15..60 => format!("{minutes} мин"),
            60..1440 => format!("{} ч", minutes / 60),
            _ => format!("{} д", minutes / 1440),
        };
        Some(format!("Узнано {ago} назад, обновится при следующем разговоре"))
    }

    pub fn words(&self, now: u64) -> String {
        self.windows().map(|(n, w)| format!("{n}: {} %", w.percent(now))).collect::<Vec<_>>().join(", ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_name_is_a_safe_folder() {
        for good in ["Основной", "Работа 2", "my-work_1", "a.b"] {
            assert!(good_name(good), "{good}");
        }
        for bad in ["", "..", ".x", "a/b", "../../x", "a:b", " a", "a ", "-rf", "a\nb", &"я".repeat(31)] {
            assert!(!good_name(bad), "{bad}");
        }
        assert_eq!(Account::from_id("claude:Работа").unwrap().id(), "claude:Работа");
        assert_eq!(Account::from_id("codex:../x"), None);
        assert_eq!(Account::from_id("other:x"), None);
        assert_eq!(Account::from_id("own"), None);
    }

    #[test]
    fn new_account_gets_a_free_name() {
        let a = |name: &str| Account { kind: &KINDS[0], name: name.into() };
        assert_eq!(free_name(&KINDS[0], &[]), "Основной");
        assert_eq!(free_name(&KINDS[0], &[a("Основной")]), "Основной 2");
        assert_eq!(free_name(&KINDS[1], &[a("Основной")]), "Основной");
    }

    #[test]
    fn old_limits_are_marked() {
        let l = Limits { at: 1000, ..Limits::default() };
        assert_eq!(l.old(1000 + 14 * 60), None);
        assert_eq!(l.old(1000 + 15 * 60).unwrap(), "Узнано 15 мин назад, обновится при следующем разговоре");
        assert!(l.old(1000 + 7200).unwrap().starts_with("Узнано 2 ч"));
        assert!(l.old(1000 + 200_000).unwrap().starts_with("Узнано 2 д"));
    }

    #[test]
    fn limits_in_words() {
        let l = Limits { hours: Some(Window { used: 23.6, resets: 1000 }), week: Some(Window { used: 141.0, resets: 90_000 }), at: 0 };
        assert_eq!(l.words(100), "5 часов: 24 %, неделя: 100 %");
        assert_eq!(l.words(2000), "5 часов: 0 %, неделя: 100 %");
        let left = |s| Window { used: 0.0, resets: s }.left(0);
        assert_eq!([0, 59, 7800, 183_600].map(left), ["предел обновился", "сброс через 1 мин", "сброс через 2 ч 10 мин", "сброс через 2 д 3 ч"]);
    }
}
