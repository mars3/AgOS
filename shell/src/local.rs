//! Локальная модель под этот компьютер (ADR 0032): разговор со службой `agos-models`.

#[path = "../../agent/src/local.rs"]
#[allow(dead_code)]
mod shared;

pub use shared::{Ask, BUILT_IN, Model, Running, View, running};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub fn ask(what: &Ask) -> Result<View, String> {
    let talk = || -> std::io::Result<View> {
        let mut s = UnixStream::connect(shared::SOCKET)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        writeln!(s, "{}", serde_json::to_string(what)?)?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    talk().map_err(|_| "Служба моделей не отвечает".into())
}

/// Гигабайты словами: 5,7 ГБ.
pub fn gb(bytes: u64) -> String {
    format!("{:.1} ГБ", bytes as f64 / 1e9).replace('.', ",")
}

/// Что работает сейчас, одной строкой для панели.
pub fn note(r: &Running) -> String {
    let name = if r.name.is_empty() { BUILT_IN } else { &r.name };
    if r.speed > 0.0 { format!("{name}, {:.0} ток/с, без интернета", r.speed) } else { format!("{name}, без интернета, бесплатно") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        assert_eq!(gb(5_680_000_000), "5,7 ГБ");
        assert_eq!(note(&Running::default()), "Qwen3.5 2B, без интернета, бесплатно");
        assert_eq!(note(&Running { name: "Qwen3.5 9B".into(), speed: 6.4, ..Running::default() }), "Qwen3.5 9B, 6 ток/с, без интернета");
    }
}
