//! Разговор служб: одна строка JSON в каждую сторону. Длина строки ограничена.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

const MAX_LINE: u64 = 256 * 1024;

pub fn bad(what: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidData, what.into())
}

pub fn send(mut to: &UnixStream, what: &impl Serialize) -> Result<()> {
    let mut line = serde_json::to_vec(what)?;
    line.push(b'\n');
    to.write_all(&line)
}

pub fn receive<T: DeserializeOwned>(from: &mut impl BufRead) -> Result<T> {
    let mut line = Vec::new();
    from.take(MAX_LINE).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(bad("строка оборвалась"));
    }
    Ok(serde_json::from_slice(&line)?)
}

/// Один вопрос и один ответ.
pub fn call<T: DeserializeOwned>(socket: &Path, what: &impl Serialize, wait: Duration) -> Result<T> {
    let s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(wait))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    send(&s, what)?;
    receive(&mut BufReader::new(s))
}
