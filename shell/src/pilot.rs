//! Стол агента глазами человека (ADR 0054): открыт ли он, что на нём, снимок и «Стоп».

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

fn shared() -> PathBuf {
    std::env::var("AGOS_PILOT_SHARE").unwrap_or_else(|_| "/run/agos/pilot".into()).into()
}

/// Имя программы на столе агента, пустое на только что открытом. `None`: стол закрыт.
pub fn open() -> Option<String> {
    let said = std::fs::read_to_string(shared().join("state.json")).ok()?;
    Some(serde_json::from_str::<serde_json::Value>(&said).ok()?["app"].as_str().unwrap_or("").to_string())
}

fn say(word: &str) -> std::io::Result<UnixStream> {
    let mut s = UnixStream::connect(shared().join("control.sock"))?;
    s.set_read_timeout(Some(Duration::from_secs(3)))?;
    s.write_all(word.as_bytes())?;
    s.shutdown(std::net::Shutdown::Write)?;
    Ok(s)
}

pub fn stop() {
    if let Err(e) = say("stop") {
        eprintln!("agos-shell: стол агента не остановился: {e}");
    }
}

/// Свежий снимок: путь к нему.
pub fn shot() -> Option<String> {
    let mut answer = String::new();
    BufReader::new(say("shot").ok()?).read_line(&mut answer).ok()?;
    (answer.trim() == "ok").then(|| shared().join("view.png").to_string_lossy().into_owned())
}
