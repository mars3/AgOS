//! Команды внешних агентов (ADR 0027). Каждую человек видит целиком и разрешает отдельно.
//!
//! Команда работает в закрытом месте: система только для чтения, на запись одна папка «Агенты»,
//! нет сети, служб AgOS, файлов человека и чужих процессов. Вывод уходит агенту, поэтому и видно
//! оттуда только то, что не жалко показать.

use std::fs::File;
use std::io::Read;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use std::thread;

const MAX_COMMAND: usize = 8000;
const MAX_OUTPUT: usize = 16 * 1024;

pub struct Shell {
    pub bwrap: PathBuf,
    /// Единственная папка на запись.
    pub work: PathBuf,
    pub patience: Duration,
}

impl Default for Shell {
    fn default() -> Shell {
        Shell { bwrap: "/usr/bin/bwrap".into(), work: "/home/agos/Агенты".into(), patience: Duration::from_secs(60) }
    }
}

/// Знаки, которых не видно или которые меняют порядок букв. Команду с ними показать честно нельзя.
pub fn hidden(c: char) -> bool {
    !matches!(c, '\n' | '\t') && c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

/// Имя программы для журнала. Сама команда туда не идёт: в ней бывают слова человека.
pub fn program(command: &str) -> String {
    let first = command.split_whitespace().next().unwrap_or("");
    let name = first.rsplit('/').next().unwrap_or("");
    let plain = !name.is_empty() && name.len() <= 40 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if plain { name.into() } else { "sh".into() }
}

pub(crate) fn limit(what: i32, to: u64) {
    let l = libc::rlimit { rlim_cur: to, rlim_max: to };
    // SAFETY: структура живёт до конца вызова.
    unsafe { libc::setrlimit(what as _, &l) };
}

impl Shell {
    /// Объект для журнала, текст для экрана и подробности.
    pub fn prepare(&self, command: &str) -> Result<(String, String, String), String> {
        let command = command.trim();
        if command.is_empty() {
            return Err("Команда пустая".into());
        }
        if command.chars().count() > MAX_COMMAND {
            return Err("Команда слишком длинная".into());
        }
        if command.chars().any(hidden) {
            return Err("В команде есть невидимые знаки".into());
        }
        Ok((program(command), command.into(), "Видит систему и папку «Агенты», без интернета и ваших файлов. Вывод уйдёт тому, кто просит".into()))
    }

    pub fn run(&self, command: &str) -> Result<String, String> {
        if !self.work.is_dir() {
            return Err("Папки «Агенты» нет".into());
        }
        let odd = |e: std::io::Error| format!("Команда не запустилась: {e}");
        let (out, into) = std::io::pipe().map_err(odd)?;
        let mut c = Command::new(&self.bwrap);
        c.args(["--unshare-all", "--die-with-parent", "--new-session", "--clearenv"]);
        for dir in ["/usr", "/bin", "/sbin", "/lib", "/lib64"] {
            if Path::new(dir).exists() {
                c.args(["--ro-bind", dir, dir]);
            }
        }
        c.args(["--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--bind"]).arg(&self.work).arg(&self.work).arg("--chdir").arg(&self.work);
        c.args(["--setenv", "PATH", "/usr/bin:/bin:/usr/sbin:/sbin", "--setenv", "LANG", "C.UTF-8", "--setenv", "HOME"]).arg(&self.work);
        c.args(["--", "/bin/sh", "-c", command]);
        c.stdin(Stdio::null()).stdout(into.try_clone().map_err(odd)?).stderr(into);
        // SAFETY: только системные вызовы без памяти.
        unsafe {
            c.pre_exec(|| {
                // Файлы агента человек может править сам.
                libc::umask(0o002);
                limit(libc::RLIMIT_AS as _, 2 << 30);
                limit(libc::RLIMIT_FSIZE as _, 256 << 20);
                limit(libc::RLIMIT_NPROC as _, 256);
                limit(libc::RLIMIT_CORE as _, 0);
                Ok(())
            });
        }
        finish(c, out, self.patience, &|| false)
    }
}

/// Ждёт команду и собирает её вывод. `gone`: просившему ответ больше не нужен.
/// Команда могла оставить после себя службу, которая держит трубу: её конца не ждём.
pub(crate) fn finish(mut c: Command, out: std::io::PipeReader, patience: Duration, gone: &dyn Fn() -> bool) -> Result<String, String> {
    let odd = |e: std::io::Error| format!("Команда не запустилась: {e}");
    c.process_group(0);
    let mut child = c.spawn().map_err(odd)?;
    // Наш конец трубы закрывается здесь: иначе чтение не увидит конца.
    drop(c);
    let kept = Arc::new(Mutex::new(Kept::default()));
    let into = kept.clone();
    thread::spawn(move || read(File::from(std::os::fd::OwnedFd::from(out)), &into));
    let until = Instant::now() + patience;
    let end = loop {
        match child.try_wait().map_err(odd)? {
            Some(status) => break Some(status),
            None if Instant::now() > until || gone() => {
                // Вместе с bwrap ядро убирает и всё, что внутри, а у команды без него своя группа.
                // SAFETY: группа наша, лидер ещё не забран через wait.
                unsafe { libc::kill(-(child.id() as i32), libc::SIGKILL) };
                let _ = child.wait();
                break None;
            }
            None => thread::sleep(Duration::from_millis(20)),
        }
    };
    let last = Instant::now() + Duration::from_secs(1);
    while !lock(&kept).over && Instant::now() < last {
        thread::sleep(Duration::from_millis(5));
    }
    let said = lock(&kept).text();
    Ok(match end {
        None => format!("Остановлено: дольше {} секунд\n{said}", patience.as_secs()),
        Some(s) if s.success() => said,
        Some(s) => format!("Код ошибки {}\n{said}", s.code().unwrap_or(-1)),
    })
}

#[derive(Default)]
struct Kept {
    bytes: Vec<u8>,
    more: bool,
    over: bool,
}

impl Kept {
    fn text(&self) -> String {
        let mut text: String = String::from_utf8_lossy(&self.bytes).chars().filter(|c| !hidden(*c)).collect();
        if self.more {
            text += "\n… дальше обрезано";
        }
        text
    }
}

fn lock(kept: &Mutex<Kept>) -> MutexGuard<'_, Kept> {
    kept.lock().unwrap_or_else(|e| e.into_inner())
}

/// Читает до конца, но помнит только начало: иначе команда ждала бы места в трубе.
fn read(mut out: File, kept: &Mutex<Kept>) {
    let mut buf = [0; 8192];
    while let Ok(n @ 1..) = out.read(&mut buf) {
        let mut k = lock(kept);
        let free = MAX_OUTPUT - k.bytes.len();
        k.bytes.extend_from_slice(&buf[..n.min(free)]);
        k.more |= n > free;
    }
    lock(kept).over = true;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(name: &str) -> Shell {
        let work = std::env::temp_dir().join(format!("agos-shell-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&work).unwrap();
        Shell { work, patience: Duration::from_secs(1), ..Shell::default() }
    }

    #[test]
    fn journal_gets_the_program_not_the_words() {
        let s = Shell::default();
        assert_eq!(s.prepare(" /bin/echo тайна ").unwrap().0, "echo");
        assert_eq!(s.prepare("ПАРОЛЬ=1 x").unwrap().0, "sh");
        assert_eq!(s.prepare(" ls -la\n").unwrap().1, "ls -la");
        for bad in ["", " \n", "ls \u{202e}x", "ls \u{1b}[2J", &"x".repeat(MAX_COMMAND + 1)] {
            assert!(s.prepare(bad).is_err(), "{bad:?}");
        }
    }

    // Песочница без root работает не на каждой машине сборки. Под Alpine её проверяет `make cloud-check`.
    fn sandbox() -> bool {
        Command::new("/usr/bin/bwrap").args(["--unshare-all", "--ro-bind", "/", "/", "--proc", "/proc", "true"]).status().is_ok_and(|s| s.success())
    }

    #[test]
    fn command_sees_only_its_folder() {
        if !sandbox() {
            return eprintln!("пропущено: bwrap здесь не работает");
        }
        let s = shell("inside");
        assert_eq!(s.run("echo привет > a.txt; cat a.txt; echo ой >&2").unwrap(), "привет\nой\n");
        assert_eq!(s.run("exit 3").unwrap(), "Код ошибки 3\n");
        assert_eq!(s.run("ls /home /run /var /etc 2>/dev/null | grep -v -e '^$' -e :").unwrap_or_default().contains("passwd"), false);
        assert!(s.run("touch /usr/x").unwrap().starts_with("Код ошибки"));
        assert_eq!(s.run("ls /sys/class/net 2>/dev/null; tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d ' '").unwrap(), "lo\n");
        assert!(s.run("echo раз; sleep 9").unwrap().starts_with("Остановлено: дольше 1 секунд\nраз"));
        let long = s.run("yes | head -c 100000").unwrap();
        assert!(long.len() < MAX_OUTPUT + 100 && long.ends_with("обрезано"));
    }
}
