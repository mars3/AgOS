//! Вопросы от `agos-agent`. Из всего, что умеет magpie, открыто одно: спросить подключённого агента.

use crate::magpie::drain;
use crate::manage::Cloud;
use agos_control::peer;
use serde::Deserialize;
use std::io::{self, BufRead, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::time::Duration;

/// Вместе с вопросом идут выводы команд и ответы серверов MCP.
const MAX_BODY: usize = 4 << 20;
/// Рассуждающая модель может молчать минутами.
const PATIENCE: Duration = Duration::from_secs(300);

#[derive(Deserialize)]
struct Model {
    model: String,
}

fn reply(s: &mut UnixStream, code: &str, body: &str) -> io::Result<()> {
    write!(s, "HTTP/1.1 {code}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

fn head(r: &mut impl BufRead) -> io::Result<(String, usize)> {
    let mut r = r.take(16 * 1024);
    let mut first = String::new();
    r.read_line(&mut first)?;
    let (mut len, mut line) = (0, String::new());
    loop {
        line.clear();
        if r.read_line(&mut line)? == 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        if line == "\r\n" {
            return Ok((first.trim_end().to_string(), len));
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = n.trim().parse().map_err(|_| io::Error::from(ErrorKind::InvalidData))?;
        }
    }
}

impl Cloud {
    fn chat(&self, mut s: UnixStream) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(10)))?;
        let mut r = BufReader::new(s.try_clone()?);
        let (first, len) = head(&mut r)?;
        if first == "GET /agents HTTP/1.1" {
            return reply(&mut s, "200 OK", &serde_json::to_string(&self.agents())?);
        }
        if first == "GET /mcp HTTP/1.1" {
            // Адреса и токены агентам не нужны.
            let tools: Vec<_> = self.servers().iter().map(|s| serde_json::json!({"id": s.id, "name": s.name, "tools": s.tools})).collect();
            return reply(&mut s, "200 OK", &serde_json::to_string(&tools)?);
        }
        if first != "POST /v1/chat/completions HTTP/1.1" || len > MAX_BODY {
            drain(&mut r);
            return reply(&mut s, "404 Not Found", "{}");
        }
        let mut body = vec![0; len];
        r.read_exact(&mut body)?;
        let model = serde_json::from_slice::<Model>(&body).map(|m| m.model).ok();
        let Some(model) = model.filter(|m| self.agents().iter().any(|a| a.model == *m)) else {
            return reply(&mut s, "404 Not Found", "{}");
        };
        // Записывается, как бы ни кончился ответ: сервис берёт деньги и за оборванный.
        let mut meter = self.spent.meter(model);
        let Ok(mut out) = self.magpie.dial() else { return reply(&mut s, "503 Service Unavailable", "{}") };
        out.set_read_timeout(Some(Duration::from_millis(300)))?;
        write!(out, "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {len}\r\n\r\n")?;
        out.write_all(&body)?;
        let (mut buf, mut quiet) = ([0; 16 * 1024], Duration::ZERO);
        loop {
            match out.read(&mut buf) {
                Ok(0) => return Ok(()),
                Ok(n) => {
                    quiet = Duration::ZERO;
                    meter.hear(&buf[..n]);
                    s.write_all(&buf[..n])?;
                }
                // Человек закрыл ответ: разрываем и с сервисом, чтобы он не тратил деньги дальше.
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    quiet += Duration::from_millis(300);
                    if peer::gone(&s) || quiet > PATIENCE {
                        return Ok(());
                    }
                }
                Err(e) => return Err(e),
            }
        }
    }

    pub fn serve_chat(self: Arc<Cloud>, listener: &UnixListener, agent: u32) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(agent) {
                continue;
            }
            let me = self.clone();
            // Вопросы и ответы никуда не пишутся, только причина сбоя.
            std::thread::spawn(move || {
                // Ответ дочитан или остановлен человеком: это не сбой.
                if let Err(e) = me.chat(s)
                    && e.kind() != std::io::ErrorKind::BrokenPipe
                {
                    eprintln!("agos-cloud: {e}");
                }
            });
        }
    }
}
