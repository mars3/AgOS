//! Настройки ответов. Хранит их служба, а не экран: они одни для экрана, голоса и консоли.

use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::{fs, io};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    /// Короткие ответы: правила навыка caveman, см. `caveman.txt`.
    pub short: bool,
    /// Можно ли искать в интернете.
    pub web: bool,
    /// Читать ли ответы вслух. Читает экран, здесь только сама настройка.
    pub voice: bool,
    /// Помнить ли человека и разговоры, учиться ли на них (`memory.rs`).
    pub memory: bool,
    /// Может ли своя модель спросить подключённый ИИ, когда затрудняется (ADR 0065).
    pub consult: bool,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings { short: true, web: true, voice: true, memory: true, consult: false }
    }
}

impl Settings {
    /// `short=1 web=0`. Незнакомое слово пропускается: файл мог остаться от другой версии.
    pub fn parse(text: &str) -> Settings {
        let mut s = Settings::default();
        for word in text.split_whitespace() {
            if let Some((name, value)) = word.split_once('=') {
                s.set(name, value);
            }
        }
        s
    }

    fn set(&mut self, name: &str, value: &str) -> bool {
        let on = match value {
            "1" => true,
            "0" => false,
            _ => return false,
        };
        match name {
            "short" => self.short = on,
            "web" => self.web = on,
            "voice" => self.voice = on,
            "memory" => self.memory = on,
            "consult" => self.consult = on,
            _ => return false,
        }
        true
    }

    pub fn line(self) -> String {
        format!("short={} web={} voice={} memory={} consult={}", u8::from(self.short), u8::from(self.web), u8::from(self.voice), u8::from(self.memory), u8::from(self.consult))
    }
}

pub struct Store {
    path: PathBuf,
    now: Mutex<Settings>,
}

impl Store {
    pub fn open(path: PathBuf) -> Store {
        let now = Settings::parse(&fs::read_to_string(&path).unwrap_or_default());
        Store { path, now: Mutex::new(now) }
    }

    fn lock(&self) -> MutexGuard<'_, Settings> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn get(&self) -> Settings {
        *self.lock()
    }

    /// Просьба вида `web=0`. Меняется, только если новое значение записано на диск.
    pub fn change(&self, word: &str) -> io::Result<Settings> {
        let mut now = self.lock();
        let mut new = *now;
        if !word.split_once('=').is_some_and(|(name, value)| new.set(name, value)) {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "неизвестная настройка"));
        }
        write(&self.path, &new.line())?;
        *now = new;
        Ok(new)
    }
}

/// Старое содержимое пропадает, только когда новое целиком на диске.
fn write(path: &Path, text: &str) -> io::Result<()> {
    let part = path.with_extension("new");
    fs::write(&part, format!("{text}\n"))?;
    fs::File::open(&part)?.sync_all()?;
    fs::rename(&part, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn survive_restart_and_reject_nonsense() {
        let path = std::env::temp_dir().join(format!("agos-settings-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        let s = Store::open(path.clone());
        assert_eq!(s.get(), Settings::default());
        assert_eq!(s.change("web=0").unwrap().line(), "short=1 web=0 voice=1 memory=1 consult=0");
        for bad in ["web", "web=2", "root=1", ""] {
            assert!(s.change(bad).is_err(), "{bad}");
        }
        assert_eq!(Store::open(path).get(), Settings { web: false, ..Settings::default() });
        assert_eq!(Settings::parse("жж short=0 x=1 web="), Settings { short: false, ..Settings::default() });
    }
}
