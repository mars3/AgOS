//! Сколько секунд без просьб модель остаётся в памяти (ADR 0045). Число пишет `agos-hwprobe` при загрузке.

use std::fs;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixListener;
use std::time::Duration;

const PATH: &str = "/run/agos/tier";

/// Ноль в файле: не выгружать. Нет файла: пять минут.
pub fn limit() -> Option<Duration> {
    parse(&fs::read_to_string(PATH).unwrap_or_default())
}

fn parse(text: &str) -> Option<Duration> {
    let seconds = text.lines().find_map(|l| l.strip_prefix("idle=")?.parse().ok()).unwrap_or(300);
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

/// Ждёт просьбу не дольше `limit`. `false`: никто не пришёл.
pub fn asked(listener: &UnixListener, limit: Duration) -> bool {
    let mut door = libc::pollfd { fd: listener.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    let ms = i32::try_from(limit.as_millis()).unwrap_or(i32::MAX);
    // SAFETY: одна структура, живёт весь вызов. Прерванный сигналом вызов ждём заново на следующем круге.
    unsafe { libc::poll(&raw mut door, 1, ms) != 0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limit_from_the_file() {
        assert_eq!(parse("tier=small\nidle=30\n"), Some(Duration::from_secs(30)));
        assert_eq!(parse("idle=0\n"), None);
        assert_eq!(parse(""), Some(Duration::from_secs(300)));
    }

    #[test]
    fn waits_only_so_long() {
        let path = std::env::temp_dir().join(format!("agos-idle-{}", std::process::id()));
        let _ = fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        assert!(!asked(&listener, Duration::from_millis(20)));
        let _client = std::os::unix::net::UnixStream::connect(&path).unwrap();
        assert!(asked(&listener, Duration::from_millis(20)));
        let _ = fs::remove_file(&path);
    }
}
