//! Модель уступает диск человеку: пока читается копия системы, она стоит (ADR 0035).
//!
//! Модели лежат на разделе данных, программы в копии системы. На флешке один длинный файл не пускает к ней
//! никого: пока читалась модель, браузер открывался больше минуты, и приоритеты ввода-вывода не помогали,
//! потому что расшифровка раздела идёт в потоках ядра. Поэтому, как только кто-то читает копию системы,
//! модель останавливается и продолжает, когда чтение затихло. Решения: docs/adr/0035-speed.md

use std::fs;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::linux::fs::MetadataExt;
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_millis(50);
/// Меньше этого за шаг читают и сами службы, программа при запуске читает больше.
const NOTICE: u64 = 64;
/// Столько тишины значит, что программа открылась.
const QUIET: Duration = Duration::from_millis(700);
/// Модель, которая столько не читала диск, никому не мешает: она думает или разбирает речь, и стоять ей незачем.
const EAGER: Duration = Duration::from_millis(500);
/// Модель, которая столько не читает диск, уже загружена.
const LOADED: Duration = Duration::from_secs(15);
/// Дольше модель подряд не стоит: ИИ тоже нужен.
const PATIENCE: Duration = Duration::from_secs(45);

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
    /// `eager`: модель сама сейчас читает диск. Остановить ту, что уже прочитана, значило бы оборвать ответ человеку.
    fn step(&mut self, sectors: u64, eager: bool, now: Instant) -> Option<bool> {
        if sectors >= NOTICE {
            self.busy = now;
        }
        match self.paused {
            None if eager && sectors >= NOTICE && now >= self.until => {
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

/// Следит за процессом, который читает модель, пока он её не прочитал или не закончился.
///
/// Процесс держим по описателю, а не по номеру: номер закончившегося мог достаться другому.
pub fn watch(pid: u32) {
    // SAFETY: простой вызов, описатель сразу получает владельца.
    let door = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if door < 0 {
        return;
    }
    // SAFETY: описатель только что открыт и больше никому не принадлежит.
    let door = unsafe { OwnedFd::from_raw_fd(door as i32) };
    // SAFETY: сигнал без дополнительных сведений. Процесса уже нет: вызов вернёт ошибку, это не беда.
    let send = |signal: libc::c_int| unsafe { libc::syscall(libc::SYS_pidfd_send_signal, door.as_raw_fd(), signal, std::ptr::null::<libc::siginfo_t>(), 0) };

    // Поверх копии системы лежит слой программ (ADR 0036), своего диска у него нет: номер раздела записал image/init.
    let system = fs::read_to_string("/run/agos-system").map_or_else(
        |_| {
            let system = fs::metadata("/").map_or(0, |m| m.st_dev());
            format!("{}:{}", libc::major(system), libc::minor(system))
        },
        |told| told.trim().to_string(),
    );
    let stat = format!("/sys/dev/block/{system}/stat");
    let system = || field(&stat, |t| t.split_whitespace().nth(2));
    let io = format!("/proc/{pid}/io");
    let model = || field(&io, |t| t.lines().find_map(|l| l.strip_prefix("read_bytes: "))).unwrap_or(0);

    let began = Instant::now();
    let (mut turn, mut before, mut read, mut reading) = (Turn::new(began), system(), 0, began);
    // Корень не на своём разделе (проверка в контейнере): уступать некому.
    while let Some(last) = before {
        let mut end = libc::pollfd { fd: door.as_raw_fd(), events: libc::POLLIN, revents: 0 };
        // SAFETY: одна структура, живёт весь вызов. Описатель читается, когда процесс закончился.
        if unsafe { libc::poll(&raw mut end, 1, STEP.as_millis() as i32) } > 0 {
            return;
        }
        let now = Instant::now();
        before = system();
        let sectors = before.unwrap_or(last).saturating_sub(last);
        if let Some(pause) = turn.step(sectors, now - reading < EAGER, now) {
            send(if pause { libc::SIGSTOP } else { libc::SIGCONT });
        }
        let total = model();
        if total != read || turn.paused.is_some() {
            (read, reading) = (total, now);
        }
        if now - reading >= LOADED {
            break;
        }
    }
    send(libc::SIGCONT);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_stops_for_a_program_and_goes_on_after_it() {
        let t = Instant::now();
        let at = |ms| t + Duration::from_millis(ms);
        let mut turn = Turn::new(t);
        assert_eq!(turn.step(10, true, at(50)), None);
        assert_eq!(turn.step(5000, true, at(100)), Some(true));
        assert_eq!(turn.step(0, true, at(500)), None);
        assert_eq!(turn.step(300, true, at(600)), None);
        assert_eq!(turn.step(0, true, at(1200)), None);
        assert_eq!(turn.step(0, true, at(1300)), Some(false));
        assert_eq!(turn.step(900, true, at(1400)), Some(true));
    }

    #[test]
    fn model_is_not_stopped_forever() {
        let t = Instant::now();
        let at = |s| t + Duration::from_secs(s);
        let mut turn = Turn::new(t);
        assert_eq!(turn.step(900, true, at(1)), Some(true));
        assert_eq!(turn.step(900, true, at(40)), None);
        assert_eq!(turn.step(900, true, at(46)), Some(false));
        assert_eq!(turn.step(900, true, at(60)), None);
        assert_eq!(turn.step(900, true, at(92)), Some(true));
    }

    #[test]
    fn loaded_model_is_left_alone() {
        let t = Instant::now();
        let mut turn = Turn::new(t);
        assert_eq!(turn.step(5000, false, t + Duration::from_millis(50)), None);
        assert_eq!(turn.step(5000, true, t + Duration::from_millis(100)), Some(true));
    }
}
