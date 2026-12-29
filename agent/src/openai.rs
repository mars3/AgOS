//! Вход для программ человека, которым ИИ нужен внутри: офиса (ADR 0028).
//!
//! HTTP в формате OpenAI на сокете `/run/agos/openai.sock`. `GET /v1/models` называет своего ИИ
//! и подключённых агентов, `POST /v1/chat/completions` отвечает любой из них. Ключей программа не видит,
//! сети ей не нужно. Функции в запросе принадлежат самой программе: действий AgOS через этот вход нет.

use crate::outside::{Outside, explain};
use crate::service::Agent;
use crate::wire::State;
use crate::{llm::Refused, peer};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Error, ErrorKind, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

/// Как называется в списке локальная модель.
pub const OWN: &str = "own";

/// Столько же принимает `agos-cloud`.
const MAX_BODY: usize = 1 << 20;
/// Своя модель пишет медленно: это уже несколько минут работы.
const MAX_OWN_TOKENS: u64 = 2048;
/// Длинный документ она сначала долго читает и молчит.
const PATIENCE: Duration = Duration::from_secs(300);
const TICK: Duration = Duration::from_millis(300);

pub struct OpenAi {
    pub agent: Arc<Agent>,
    pub outside: Arc<Outside>,
}

/// Отказ: код HTTP и слова для человека.
type No = (u16, String);

fn reply(s: &mut UnixStream, code: u16, body: &Value) -> io::Result<()> {
    let body = body.to_string();
    write!(s, "HTTP/1.1 {code} -\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
}

/// Первая строка и тело. `None`: тело длиннее, чем можно.
fn request(s: &UnixStream) -> io::Result<(String, Option<Vec<u8>>)> {
    let mut r = BufReader::new(s.try_clone()?);
    let mut head = (&mut r).take(16 * 1024);
    let (mut first, mut line, mut len) = (String::new(), String::new(), 0usize);
    head.read_line(&mut first)?;
    loop {
        line.clear();
        if head.read_line(&mut line)? == 0 {
            return Err(ErrorKind::InvalidData.into());
        }
        if line == "\r\n" {
            break;
        }
        if let Some(n) = line.to_ascii_lowercase().strip_prefix("content-length:") {
            len = n.trim().parse().map_err(|_| Error::from(ErrorKind::InvalidData))?;
        }
    }
    let first = first.trim_end().to_string();
    if len > MAX_BODY {
        // Дочитать, иначе программа увидит обрыв вместо объяснения.
        io::copy(&mut r.take(len.min(64 << 20) as u64), &mut io::sink())?;
        return Ok((first, None));
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body)?;
    Ok((first, Some(body)))
}

/// Картинок своя модель не видит: остаётся текст.
fn plain(mut message: Value) -> Value {
    if let Some(parts) = message["content"].as_array() {
        let text: Vec<&str> = parts.iter().filter_map(|p| p["text"].as_str()).collect();
        message["content"] = text.join("\n").into();
    }
    message
}

/// Своей модели уходит только то, что нужно для ответа. Остальное решает система, как и в `llm::ask`.
fn own_body(asked: &Value) -> Value {
    let messages: Vec<Value> = asked["messages"].as_array().into_iter().flatten().cloned().map(plain).collect();
    let mut body = json!({
        "messages": messages,
        "stream": asked["stream"].as_bool().unwrap_or(false),
        "max_tokens": asked["max_tokens"].as_u64().unwrap_or(MAX_OWN_TOKENS).min(MAX_OWN_TOKENS),
        "temperature": crate::llm::temperature(),
        "chat_template_kwargs": {"enable_thinking": false},
    });
    if let Some(tools) = asked["tools"].as_array().filter(|t| !t.is_empty()) {
        body["tools"] = tools.clone().into();
    }
    // Ответ строго по образцу: так офис просит у модели только слова и числа.
    if asked["response_format"].is_object() {
        body["response_format"] = asked["response_format"].clone();
    }
    body
}

/// Передаёт запрос дальше, а ответ обратно слово в слово, пока программа слушает.
fn pass(s: &mut UnixStream, to: &Path, body: &Value) -> io::Result<Result<(), Refused>> {
    let mut out = UnixStream::connect(to)?;
    out.set_read_timeout(Some(TICK))?;
    let body = body.to_string();
    write!(out, "POST /v1/chat/completions HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())?;
    let (mut buf, mut quiet) = ([0; 16 * 1024], Duration::ZERO);
    let (mut start, mut passing) = (Vec::new(), false);
    loop {
        match out.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                quiet = Duration::ZERO;
                if passing {
                    s.write_all(&buf[..n])?;
                    continue;
                }
                start.extend_from_slice(&buf[..n]);
                // «HTTP/1.1 200»: удачный ответ идёт дальше сразу, отказ собирается целиком.
                if start.len() >= 12 && &start[9..12] == b"200" {
                    s.write_all(&start)?;
                    passing = true;
                } else if start.len() > 64 * 1024 {
                    break;
                }
            }
            // Человек остановил ответ: закрываем и дальше, чтобы там перестали считать.
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                quiet += TICK;
                if agos_control::peer::gone(s) || quiet > PATIENCE {
                    return Ok(Ok(()));
                }
            }
            Err(e) => return Err(e),
        }
    }
    if passing {
        return Ok(Ok(()));
    }
    let text = String::from_utf8_lossy(&start);
    let code = text.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(502);
    let why = text.split_once("\r\n\r\n").map_or("", |(_, b)| b).to_string();
    Ok(Err(Refused { code, why }))
}

impl OpenAi {
    fn models(&self) -> Value {
        let mut data = vec![];
        if !matches!(self.agent.state(), State::NoModel | State::LowMemory) {
            data.push(json!({"id": OWN, "object": "model", "display_name": "Своя модель, без интернета", "supports_images": false, "max_output_tokens": MAX_OWN_TOKENS}));
        }
        data.extend(self.outside.agents().iter().map(|a| json!({"id": a.model, "object": "model", "display_name": a.name})));
        json!({"object": "list", "data": data})
    }

    fn own(&self, s: &mut UnixStream, asked: &Value) -> io::Result<Result<(), No>> {
        let Ok(_talking) = self.agent.talking.try_lock() else {
            return Ok(Err((503, "ИИ сейчас отвечает на другой вопрос. Подождите немного".into())));
        };
        let why = match self.agent.state() {
            State::Ready => {
                return Ok(pass(s, &self.agent.llm, &own_body(asked))?.map_err(|r| {
                    let long = r.why.contains("exceed") || r.why.contains("context");
                    (r.code, if long { "Для своей модели это слишком длинный текст. Выделите часть и спросите о ней".into() } else { "Своя модель не смогла ответить".into() })
                }));
            }
            State::Loading => "Своя модель ещё загружается. Подождите минуту",
            State::LowMemory => "Для своей модели не хватает памяти",
            State::NoModel => "Своей модели в этой системе нет",
            State::Off => "Своя модель выключена. Включить её можно в «Локальной модели»",
            _ => "Своя модель не запустилась",
        };
        Ok(Err((503, why.into())))
    }

    fn cloud(&self, s: &mut UnixStream, asked: &Value) -> io::Result<Result<(), No>> {
        let model = asked["model"].as_str().unwrap_or("");
        let Some(a) = self.outside.agents().into_iter().find(|a| a.model == model) else {
            return Ok(Err((404, "Этот ИИ больше не подключён. Выберите другой".into())));
        };
        if let Err(why) = self.outside.journal(&a) {
            return Ok(Err((503, why)));
        }
        Ok(pass(s, &self.outside.cloud, asked)?.map_err(|r| (r.code, explain(&Error::other(r)))))
    }

    fn answer(&self, mut s: UnixStream) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(10)))?;
        let (first, body) = request(&s)?;
        let end = match first.as_str() {
            "GET /v1/models HTTP/1.1" => return reply(&mut s, 200, &self.models()),
            "POST /v1/chat/completions HTTP/1.1" => match body.map(|b| serde_json::from_slice::<Value>(&b)) {
                None => Err((413, "Слишком много данных за один раз. Уберите картинки или часть файлов".into())),
                Some(Err(_)) => Err((400, "Непонятный запрос".into())),
                Some(Ok(asked)) if asked["model"] == OWN => self.own(&mut s, &asked)?,
                Some(Ok(asked)) => self.cloud(&mut s, &asked)?,
            },
            _ => Err((404, "Такого здесь нет".into())),
        };
        match end {
            Ok(()) => Ok(()),
            Err((code, why)) => reply(&mut s, code, &json!({"error": {"message": why}})),
        }
    }

    pub fn serve(self: Arc<OpenAi>, listener: &UnixListener) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(self.agent.client) {
                continue;
            }
            let me = self.clone();
            // Ни текст документа, ни вопрос никуда не пишутся, только причина сбоя.
            std::thread::spawn(move || {
                if let Err(e) = me.answer(s)
                    && e.kind() != ErrorKind::BrokenPipe
                {
                    eprintln!("agos-agent: {e}");
                }
            });
        }
    }
}
