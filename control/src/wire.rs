//! Разговор служб: одна строка JSON в каждую сторону. Длина строки ограничена.

use serde::Serialize;
use serde::de::DeserializeOwned;
use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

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

/// То же, но просивший может передумать: тогда соединение закрывается, и работа на той стороне остановится.
pub fn call_while<T: DeserializeOwned>(socket: &Path, what: &impl Serialize, wait: Duration, gone: &dyn Fn() -> bool) -> Result<T> {
    let s = UnixStream::connect(socket)?;
    s.set_read_timeout(Some(Duration::from_millis(300)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    send(&s, what)?;
    receive(&mut BufReader::new(While { s, until: Instant::now() + wait, gone }))
}

struct While<'a> {
    s: UnixStream,
    until: Instant,
    gone: &'a dyn Fn() -> bool,
}

impl Read for While<'_> {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        loop {
            match self.s.read(buf) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) && Instant::now() < self.until && !(self.gone)() => {}
                r => return r,
            }
        }
    }
}
