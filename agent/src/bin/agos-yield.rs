//! `agos-yield <программа> [слова…]`: служба, которая читает большую модель и уступает диск человеку.
//!
//! Модели лежат на разделе данных, программы в копии системы. На флешке один длинный файл не пускает к ней
//! никого: пока читалась модель, браузер открывался больше минуты, и приоритеты ввода-вывода не помогали,
//! потому что расшифровка раздела идёт в потоках ядра. Поэтому, как только кто-то читает копию системы,
//! модель останавливается и продолжает, когда чтение затихло. Решения: docs/adr/0032-speed.md

use std::os::linux::fs::MetadataExt;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

const STEP: Duration = Duration::from_millis(50);
/// Меньше этого за шаг читают и сами службы, программа при запуске читает больше.
const NOTICE: u64 = 64;
/// Столько тишины значит, что программа открылась.
const QUIET: Duration = Duration::from_millis(700);
/// Модель, которая столько не читает диск, уже загружена.
const LOADED: Duration = Duration::from_secs(15);
/// Дольше модель подряд не стоит: ИИ тоже нужен.
const PATIENCE: Duration = Duration::from_secs(45);

static CHILD: AtomicI32 = AtomicI32::new(0);

/// Службу останавливают: ребёнок получает тот же сигнал, даже если он стоит.
extern "C" fn stop(signal: libc::c_int) {
    let child = CHILD.load(Ordering::SeqCst);
    if child > 0 {
        // SAFETY: kill разрешён внутри обработчика сигнала.
        unsafe {
            libc::kill(child, signal);
            libc::kill(child, libc::SIGCONT);
        }
    }
}

/// Что делать с моделью. Время приходит снаружи, чтобы правило проверялось без ожидания.
struct Turn {
    paused: Option<Instant>,
    busy: Instant,
    /// После долгой остановки модель столько же читает без уступок.
    until: Instant,
}

impl Turn {
    fn new(now: Instant) -> Turn {
        Turn { paused: None, busy: now, until: now }
    }

    /// `sectors`: сколько прочитано из копии системы за шаг. `Some(true)`: остановить, `Some(false)`: продолжить.
    fn step(&mut self, sectors: u64, now: Instant) -> Option<bool> {
        if sectors >= NOTICE {
            self.busy = now;
        }
        match self.paused {
            None if sectors >= NOTICE && now >= self.until => {
                self.paused = Some(now);
                Some(true)
            }
            Some(since) if now - since >= PATIENCE => {
                self.paused = None;
                self.until = now + PATIENCE;
                Some(false)
            }
            Some(_) if now - self.busy >= QUIET => {
                self.paused = None;
                Some(false)
            }
            _ => None,
        }
    }
}

fn field(path: &str, find: impl Fn(&str) -> Option<&str>) -> Option<u64> {
    find(&fs::read_to_string(path).ok()?)?.parse().ok()
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(program) = args.next() else {
        eprintln!("agos-yield: какую программу запустить?");
        return ExitCode::from(2);
    };
    // SAFETY: обработчик только передаёт сигнал дальше.
    unsafe {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, stop as *const () as libc::sighandler_t);
        }
    }
    let mut child = match Command::new(&program).args(args).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("agos-yield: {}: {e}", program.display());
            return ExitCode::FAILURE;
        }
    };
    let pid = child.id() as i32;
    CHILD.store(pid, Ordering::SeqCst);

    let system = fs::metadata("/").map_or(0, |m| m.st_dev());
    let stat = format!("/sys/dev/block/{}:{}/stat", libc::major(system), libc::minor(system));
    let system = || field(&stat, |t| t.split_whitespace().nth(2));
    let io = format!("/proc/{pid}/io");
    let model = || field(&io, |t| t.lines().find_map(|l| l.strip_prefix("read_bytes: "))).unwrap_or(0);

    let began = Instant::now();
    let (mut turn, mut before, mut read, mut reading) = (Turn::new(began), system(), 0, began);
    // Корень не на своём разделе (проверка в контейнере): уступать некому.
    while let Some(last) = before {
        thread::sleep(STEP);
        if child.try_wait().is_ok_and(|s| s.is_some()) {
            break;
        }
        let now = Instant::now();
        before = system();
        let sectors = before.unwrap_or(last).saturating_sub(last);
        if let Some(pause) = turn.step(sectors, now) {
            // SAFETY: наш ребёнок, ещё не дождались его конца, номер не занят другим.
            unsafe { libc::kill(pid, if pause { libc::SIGSTOP } else { libc::SIGCONT }) };
        }
        let total = model();
        if total != read || turn.paused.is_some() {
            (read, reading) = (total, now);
        }
        if now - reading >= LOADED {
            break;
        }
    }
    match child.wait() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(128 + s.signal().unwrap_or(0)) as u8),
        Err(_) => ExitCode::FAILURE,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_stops_for_a_program_and_goes_on_after_it() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut turn = Turn::new(t);
        assert_eq!(turn.step(10, at(50)), None);
        assert_eq!(turn.step(5000, at(100)), Some(true));
        assert_eq!(turn.step(0, at(500)), None);
        assert_eq!(turn.step(300, at(600)), None);
        assert_eq!(turn.step(0, at(1200)), None);
        assert_eq!(turn.step(0, at(1300)), Some(false));
        assert_eq!(turn.step(900, at(1400)), Some(true));
    }

    #[test]
    fn model_is_not_stopped_forever() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut turn = Turn::new(t);
        assert_eq!(turn.step(900, at(1)), Some(true));
        assert_eq!(turn.step(900, at(40)), None);
        assert_eq!(turn.step(900, at(46)), Some(false));
        assert_eq!(turn.step(900, at(60)), None);
        assert_eq!(turn.step(900, at(92)), Some(true));
    }
}
