//! Ядро для ИИ (ADR 0073): что видно, что можно поменять и сборка своего ядра.
//!
//! Выполняет `agos-root`. Кому и после какого «да», решает брокер. Здесь только проверка слов:
//! имя настройки или модуля не должно превратиться в путь или ключ программы.

use std::path::{Path, PathBuf};
use std::process::Command;

type Res<T> = Result<T, String>;

/// Где искать ядро: `/`, в тестах временная папка.
pub struct Kernel {
    pub system: PathBuf,
}

/// Что попросили изменить.
#[derive(Debug, PartialEq, Eq)]
pub enum Change {
    Set(String, String),
    Load(String),
    Unload(String),
}

/// Что попросили показать.
#[derive(Debug, PartialEq, Eq)]
pub enum Look {
    Info,
    Log(String),
    Param(String),
    Module(String),
    Build,
}

const LINES: usize = 80;

fn word(s: &str, extra: &str) -> bool {
    !s.is_empty() && s.len() <= 80 && s.starts_with(|c: char| c.is_ascii_alphanumeric()) && !s.contains("..") && s.chars().all(|c| c.is_ascii_alphanumeric() || extra.contains(c))
}

fn param(name: &str) -> Res<&str> {
    if word(name, "._-") && !name.ends_with('.') { Ok(name) } else { Err("Имя настройки ядра пишется так: vm.swappiness".into()) }
}

fn module(name: &str) -> Res<&str> {
    if word(name, "_-") { Ok(name) } else { Err("Нужно имя модуля латиницей, например btusb".into()) }
}

/// Первое слово и всё после него.
fn split(said: &str) -> (&str, &str) {
    let said = said.trim();
    said.split_once(char::is_whitespace).map_or((said, ""), |(a, b)| (a, b.trim()))
}

pub fn look(said: &str) -> Res<Look> {
    let (what, rest) = split(said);
    match what {
        "" | "info" | "сведения" => Ok(Look::Info),
        "log" | "dmesg" | "журнал" if rest.chars().count() <= 60 && !rest.chars().any(char::is_control) => Ok(Look::Log(rest.into())),
        "param" | "sysctl" | "настройка" => Ok(Look::Param(param(rest)?.into())),
        "module" | "модуль" => Ok(Look::Module(module(rest)?.into())),
        "build" | "сборка" => Ok(Look::Build),
        _ => Err("Можно: info, log [слово], param ИМЯ, module ИМЯ, build".into()),
    }
}

pub fn change(said: &str) -> Res<Change> {
    let (what, rest) = split(said);
    match what {
        "set" => {
            let (name, value) = rest.split_once('=').ok_or("Пишется так: set vm.swappiness=10")?;
            let value = value.trim();
            if value.is_empty() || value.len() > 200 || !value.chars().all(|c| c.is_ascii_graphic() || c == ' ') {
                return Err("Значение настройки это короткая строка латиницей".into());
            }
            Ok(Change::Set(param(name.trim())?.into(), value.into()))
        }
        "load" => Ok(Change::Load(module(rest)?.into())),
        "unload" => Ok(Change::Unload(module(rest)?.into())),
        _ => Err("Можно: set имя=значение, load модуль, unload модуль".into()),
    }
}

impl Change {
    /// Что увидит человек до «да».
    pub fn details(&self) -> String {
        match self {
            Change::Set(n, v) => format!("Настройка ядра {n} станет «{v}» до выключения"),
            Change::Load(m) => format!("Загрузить в ядро модуль {m}"),
            Change::Unload(m) => format!("Выгрузить из ядра модуль {m}"),
        }
    }
}

impl Default for Kernel {
    fn default() -> Kernel {
        Kernel { system: "/".into() }
    }
}

impl Kernel {
    fn at(&self, path: &str) -> PathBuf {
        self.system.join(path)
    }

    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.at(path)).ok().map(|s| s.trim().to_string())
    }

    /// `/proc/sys/vm/swappiness` для `vm.swappiness`.
    pub fn param_path(&self, name: &str) -> PathBuf {
        self.at("proc/sys").join(name.replace('.', "/"))
    }

    /// Выпуск работающего ядра.
    pub fn release(&self) -> String {
        self.read("proc/sys/kernel/osrelease").unwrap_or_default()
    }

    pub fn info(&self) -> String {
        let loaded = self.read("proc/modules").unwrap_or_default();
        let names: Vec<&str> = loaded.lines().filter_map(|l| l.split(' ').next()).collect();
        let tainted = self.read("proc/sys/kernel/tainted").unwrap_or_default();
        // В квадратных скобках действующий режим: [none] integrity confidentiality.
        let lockdown = self.read("sys/kernel/security/lockdown").and_then(|s| s.split_once('[')?.1.split_once(']').map(|x| x.0.to_string()));
        let release = self.release();
        let whose = if release.ends_with("-agos") { "своё, собрано на этом компьютере" } else { "заводское" };
        format!(
            "Ядро {release} ({whose})\nСтрока запуска: {}\nПометки (tainted): {}\nЗащита lockdown: {}\nМодулей загружено: {}\n{}",
            self.read("proc/cmdline").unwrap_or_default(),
            if tainted == "0" { "нет".into() } else { tainted },
            lockdown.unwrap_or_else(|| "нет".into()),
            names.len(),
            names.join(" ")
        )
    }

    /// Последние строки журнала ядра, где есть `find`.
    pub fn log(all: &str, find: &str) -> String {
        let find = find.to_lowercase();
        let found: Vec<&str> = all.lines().filter(|l| l.to_lowercase().contains(&find)).collect();
        if found.is_empty() {
            return "В журнале ядра такого нет".into();
        }
        found[found.len().saturating_sub(LINES)..].join("\n")
    }

    pub fn param(&self, name: &str) -> Res<String> {
        let path = self.param_path(name);
        if path.is_dir() {
            let mut all: Vec<String> = std::fs::read_dir(&path).into_iter().flatten().flatten().map(|e| format!("{name}.{}", e.file_name().to_string_lossy())).collect();
            all.sort();
            return Ok(all.join("\n"));
        }
        std::fs::read_to_string(&path).map(|v| format!("{name} = {}", v.trim())).map_err(|_| format!("Настройки ядра {name} нет или она только для записи"))
    }

    pub fn set(&self, name: &str, value: &str) -> Res<String> {
        let path = self.param_path(name);
        let before = std::fs::read_to_string(&path).map_err(|_| format!("Настройки ядра {name} нет"))?;
        std::fs::write(&path, value).map_err(|e| format!("Ядро не приняло значение: {e}"))?;
        let after = std::fs::read_to_string(&path).unwrap_or_default();
        Ok(format!("{name}: было {}, стало {}. Держится до выключения", before.trim(), after.trim()))
    }

    /// Команда с полным путём и чистым окружением. Ответ и удалась ли.
    pub fn program(program: &Path, args: &[&str]) -> Res<String> {
        let out = Command::new(program).args(args).env_clear().env("PATH", "/usr/sbin:/usr/bin:/sbin:/bin").output().map_err(|e| format!("Не запустилось: {e}"))?;
        let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
        if out.status.success() {
            Ok(text(&out.stdout))
        } else {
            let why = text(&out.stderr);
            Err(if why.is_empty() { text(&out.stdout) } else { why })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_cannot_become_paths_or_switches() {
        assert_eq!(change("set vm.swappiness = 10"), Ok(Change::Set("vm.swappiness".into(), "10".into())));
        assert_eq!(change("load btusb"), Ok(Change::Load("btusb".into())));
        assert_eq!(look("param net.ipv4.ip_forward"), Ok(Look::Param("net.ipv4.ip_forward".into())));
        assert_eq!(look("log usb 1-1"), Ok(Look::Log("usb 1-1".into())));
        assert_eq!(look(""), Ok(Look::Info));
        for bad in ["set ../etc/x=1", "set vm/swappiness=1", "set vm.swappiness", "set vm.x=1\n2", "load -f", "load a b", "load ../x", "unload ", "rm -rf /"] {
            assert!(change(bad).is_err(), "{bad}");
        }
        for bad in ["param a..b", "param /etc/passwd", "module --show", "всё"] {
            assert!(look(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn settings_are_read_and_changed_where_the_kernel_keeps_them() {
        let system = std::env::temp_dir().join(format!("agos-kernel-{}", std::process::id()));
        let k = Kernel { system: system.clone() };
        std::fs::create_dir_all(system.join("proc/sys/vm")).unwrap();
        std::fs::write(system.join("proc/sys/vm/swappiness"), "60\n").unwrap();
        std::fs::write(system.join("proc/sys/kernel"), "").unwrap();
        assert_eq!(k.param("vm.swappiness").unwrap(), "vm.swappiness = 60");
        assert_eq!(k.param("vm").unwrap(), "vm.swappiness");
        assert_eq!(k.set("vm.swappiness", "10").unwrap(), "vm.swappiness: было 60, стало 10. Держится до выключения");
        assert!(k.set("vm.none", "1").is_err());
        assert!(k.info().contains("заводское"));
        assert_eq!(Kernel::log("a\nusb one\nb\nUSB two", "usb"), "usb one\nUSB two");
        std::fs::remove_dir_all(system).unwrap();
    }
}
