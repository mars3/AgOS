//! Модель с другого своего устройства (ADR 0060). Сторона, которая отдаёт модель,
//! пропускает внутрь только две просьбы и собирает запрос заново: остальное у
//! `llama-server` (например, чужие вопросы в `/slots`) наружу не выходит.

use std::io::{self, BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// Столько разговоров сразу. Модель всё равно отвечает по одному.
const MAX_CLIENTS: usize = 4;
const MAX_HEAD: u64 = 16 * 1024;
const MAX_BODY: usize = 1024 * 1024;

#[derive(Debug, PartialEq)]
pub struct Request {
    pub line: &'static str,
    pub body: Vec<u8>,
}

/// Читает просьбу другого устройства. `Err` с кодом HTTP, если так нельзя.
pub fn read_request(r: impl Read) -> Result<Request, u16> {
    let mut r = BufReader::new(r);
    let mut head = (&mut r).take(MAX_HEAD);
    let mut line = String::new();
    head.read_line(&mut line).map_err(|_| 400u16)?;
    let mut words = line.split_whitespace();
    let line_kind = match (words.next(), words.next()) {
        (Some("GET"), Some("/health")) => "GET /health",
        (Some("POST"), Some("/v1/chat/completions")) => "POST /v1/chat/completions",
        _ => return Err(403),
    };
    let mut length = 0;
    loop {
        let mut header = String::new();
        if head.read_line(&mut header).map_err(|_| 400u16)? == 0 {
            return Err(400);
        }
        let header = header.trim_end().to_ascii_lowercase();
        if header.is_empty() {
            break;
        }
        if header.starts_with("transfer-encoding:") {
            return Err(400);
        }
        if let Some(v) = header.strip_prefix("content-length:") {
            length = v.trim().parse::<usize>().map_err(|_| 400u16)?;
        }
    }
    if length > MAX_BODY {
        return Err(413);
    }
    let mut body = vec![0; length];
    r.read_exact(&mut body).map_err(|_| 400u16)?;
    Ok(Request { line: line_kind, body })
}

fn write_request(mut w: impl Write, request: &Request) -> io::Result<()> {
    write!(
        w,
        "{} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        request.line,
        request.body.len()
    )?;
    w.write_all(&request.body)
}

fn answer(mut client: TcpStream, model: &Path) -> io::Result<()> {
    client.set_read_timeout(Some(Duration::from_secs(30)))?;
    client.set_write_timeout(Some(Duration::from_secs(30)))?;
    let request = match read_request(&client) {
        Ok(r) => r,
        Err(code) => return write!(client, "HTTP/1.1 {code} No\r\nConnection: close\r\nContent-Length: 0\r\n\r\n"),
    };
    let Ok(mut server) = UnixStream::connect(model) else {
        return write!(client, "HTTP/1.1 503 No Model\r\nConnection: close\r\nContent-Length: 0\r\n\r\n");
    };
    server.set_read_timeout(Some(Duration::from_secs(180)))?;
    write_request(&server, &request)?;
    // Ушёл спросивший: запись не проходит, соединение с моделью закрывается, и она бросает ответ.
    io::copy(&mut server, &mut client)?;
    Ok(())
}

/// Отдаёт модель: принимает на адресе туннеля, спрашивает местный `llama-server`.
pub fn serve(listener: TcpListener, model: &Path) -> io::Result<()> {
    let busy = Arc::new(AtomicUsize::new(0));
    let model: Arc<Path> = model.into();
    for client in listener.incoming() {
        let Ok(client) = client else {
            thread::sleep(Duration::from_millis(100));
            continue;
        };
        if busy.fetch_add(1, Ordering::SeqCst) >= MAX_CLIENTS {
            busy.fetch_sub(1, Ordering::SeqCst);
            continue;
        }
        let (busy, model) = (busy.clone(), model.clone());
        thread::spawn(move || {
            if let Err(e) = answer(client, &model) {
                eprintln!("agos-link: {e}");
            }
            busy.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

fn connect(remote: &str) -> io::Result<TcpStream> {
    let address = remote.parse().map_err(|_| Error::new(ErrorKind::InvalidInput, "неверный адрес"))?;
    TcpStream::connect_timeout(&address, Duration::from_secs(3))
}

/// Отвечает ли модель на том устройстве.
pub fn healthy(remote: &str) -> bool {
    let ask = || -> io::Result<bool> {
        let mut s = connect(remote)?;
        s.set_read_timeout(Some(Duration::from_secs(3)))?;
        write_request(&s, &Request { line: "GET /health", body: vec![] })?;
        let mut line = String::new();
        BufReader::new(&mut s).read_line(&mut line)?;
        Ok(line.split(' ').nth(1) == Some("200"))
    };
    ask().unwrap_or(false)
}

fn forward(local: UnixStream, remote: &str) -> io::Result<()> {
    let remote = connect(remote)?;
    remote.set_read_timeout(Some(Duration::from_secs(180)))?;
    let (mut from_local, mut to_remote) = (local.try_clone()?, remote.try_clone()?);
    let up = thread::spawn(move || {
        let _ = io::copy(&mut from_local, &mut to_remote);
        let _ = to_remote.shutdown(Shutdown::Both);
    });
    let (mut from_remote, mut to_local) = (remote, local);
    let copied = io::copy(&mut from_remote, &mut to_local);
    let _ = to_local.shutdown(Shutdown::Both);
    let _ = up.join();
    copied.map(|_| ())
}

/// Берёт чужую модель: сокет есть только пока то устройство отвечает.
pub fn borrow(remote: &str, socket: &Path, every: Duration) -> io::Result<()> {
    let mut listener: Option<UnixListener> = None;
    let mut checked: Option<Instant> = None;
    let _ = std::fs::remove_file(socket);
    loop {
        if checked.is_none_or(|t| t.elapsed() >= every) {
            checked = Some(Instant::now());
            if !healthy(remote) {
                if listener.take().is_some() {
                    let _ = std::fs::remove_file(socket);
                }
            } else if listener.is_none() {
                let _ = std::fs::remove_file(socket);
                let l = UnixListener::bind(socket)?;
                l.set_nonblocking(true)?;
                std::fs::set_permissions(socket, std::os::unix::fs::PermissionsExt::from_mode(0o660))?;
                listener = Some(l);
            }
        }
        match listener.as_ref().map(UnixListener::accept) {
            Some(Ok((local, _))) => {
                local.set_nonblocking(false)?;
                let remote = remote.to_string();
                thread::spawn(move || {
                    if let Err(e) = forward(local, &remote) {
                        eprintln!("agos-link: {e}");
                    }
                });
            }
            _ => thread::sleep(Duration::from_millis(50)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(text: &str) -> Result<Request, u16> {
        read_request(text.as_bytes())
    }

    #[test]
    fn only_health_and_chat() {
        assert_eq!(read("GET /health HTTP/1.1\r\n\r\n").unwrap().line, "GET /health");
        let chat = read("POST /v1/chat/completions HTTP/1.1\r\nContent-Length: 2\r\nX-Evil: 1\r\n\r\n{}").unwrap();
        assert_eq!(chat.body, b"{}");
        for no in ["GET /slots", "GET /props", "POST /completion", "POST /health", "DELETE /v1/chat/completions", "GET /health/../slots"] {
            assert_eq!(read(&format!("{no} HTTP/1.1\r\n\r\n")), Err(403), "{no}");
        }
    }

    #[test]
    fn limits() {
        assert_eq!(read("POST /v1/chat/completions HTTP/1.1\r\nContent-Length: 2000000\r\n\r\n"), Err(413));
        assert_eq!(read("POST /v1/chat/completions HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n"), Err(400));
        assert_eq!(read(&format!("GET /health HTTP/1.1\r\nX: {}\r\n\r\n", "a".repeat(20_000))), Err(400));
    }
}
