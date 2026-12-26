//! Чужие серверы MCP (ADR 0027): список инструментов и их вызов по HTTPS.
//!
//! Подключает сервер человек. Каждый вызов идёт через службу прав: сюда приходит только `agos-broker`.
//! Говорим с серверами нового протокола (2026-07-28, без сеанса) и прежних, которые ждут `initialize`.

use crate::magpie::PROXY;
use crate::manage::Cloud;
use crate::store::{Server, Tool};
use agos_control::command::hidden;
use agos_control::tools::{Ask, Job, Reply};
use agos_control::{peer, wire};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::time::Duration;

const MODERN: &str = "2026-07-28";
const LEGACY: &str = "2025-11-25";
/// Описания инструментов уходят агенту с каждым вопросом и стоят денег.
pub const MAX_TOOLS: usize = 60;
const MAX_ABOUT: usize = 600;
const MAX_SCHEMA: usize = 8 * 1024;
const MAX_BODY: u64 = 4 << 20;
const MAX_ARGS: usize = 4000;
const MAX_SAID: usize = 24_000;
/// Ожидание одного ответа. Знакомство это четыре ответа, вызов до трёх, а экран и служба прав ждут 90 и 120 секунд.
const MEET: Duration = Duration::from_secs(20);
const CALL: Duration = Duration::from_secs(35);

type Res<T> = Result<T, String>;

const SILENT: &str = "Сервер не отвечает. Проверьте адрес и подключение к интернету";
const ODD: &str = "По этому адресу нет сервера MCP";

struct Line<'a> {
    http: ureq::Agent,
    url: &'a str,
    token: &'a str,
    modern: bool,
    version: String,
    session: Option<String>,
}

struct Heard {
    code: u16,
    session: Option<String>,
    /// Ответ JSON-RPC, если он был.
    said: Option<Value>,
}

fn http(url: &str, wait: Duration) -> ureq::Agent {
    let mut c = ureq::Agent::config_builder().http_status_as_error(false).max_redirects(0).timeout_global(Some(wait)).user_agent("agos");
    // Свой же компьютер в адресе бывает только у проверки: служба принимает одни https-адреса.
    if !url.starts_with("http://127.0.0.1:") {
        c = c.proxy(ureq::Proxy::new(&format!("http://{PROXY}")).ok()).https_only(true);
    } else {
        c = c.proxy(None);
    }
    c.build().into()
}

/// Ответ с номером `id`. В потоке событий до него бывают уведомления.
fn find(kind: &str, body: impl Read, id: u64) -> Option<Value> {
    let mut r = BufReader::new(body.take(MAX_BODY));
    let ours = |text: &str| serde_json::from_str::<Value>(text).ok().filter(|v| v["id"] == id || v["id"].is_null() && v["error"].is_object());
    if !kind.starts_with("text/event-stream") {
        let mut text = String::new();
        r.read_to_string(&mut text).ok()?;
        return ours(&text);
    }
    let (mut line, mut data) = (String::new(), String::new());
    loop {
        line.clear();
        let n = r.read_line(&mut line).ok()?;
        let l = line.trim_end_matches(['\r', '\n']);
        if let Some(part) = l.strip_prefix("data:") {
            if !data.is_empty() {
                data.push('\n');
            }
            data += part.strip_prefix(' ').unwrap_or(part);
        } else if l.is_empty() {
            if let Some(v) = ours(&data) {
                return Some(v);
            }
            data.clear();
        }
        if n == 0 {
            return None;
        }
    }
}

impl<'a> Line<'a> {
    fn new(url: &'a str, token: &'a str, modern: bool, wait: Duration) -> Line<'a> {
        Line { http: http(url, wait), url, token, modern, version: if modern { MODERN } else { LEGACY }.into(), session: None }
    }

    fn post(&self, id: Option<u64>, method: &str, mut params: Value) -> Res<Heard> {
        let me = json!({"name": "AgOS", "version": env!("CARGO_PKG_VERSION")});
        let first = method == "initialize";
        if self.modern {
            params["_meta"] = json!({
                "io.modelcontextprotocol/protocolVersion": self.version,
                "io.modelcontextprotocol/clientCapabilities": {},
                "io.modelcontextprotocol/clientInfo": me,
            });
        } else if first {
            params = json!({"protocolVersion": self.version, "capabilities": {}, "clientInfo": me});
        }
        let mut req = self.http.post(self.url).header("Accept", "application/json, text/event-stream").header("Content-Type", "application/json");
        if !first {
            req = req.header("MCP-Protocol-Version", &self.version);
        }
        if self.modern {
            req = req.header("Mcp-Method", method);
            if let Some(name) = params["name"].as_str() {
                req = req.header("Mcp-Name", name);
            }
        }
        if let Some(s) = &self.session {
            req = req.header("Mcp-Session-Id", s);
        }
        if !self.token.is_empty() {
            req = req.header("Authorization", format!("Bearer {}", self.token));
        }
        let mut body = json!({"jsonrpc": "2.0", "method": method, "params": params});
        if let Some(id) = id {
            body["id"] = id.into();
        }
        let r = req.send(body.to_string()).map_err(|e| {
            eprintln!("agos-cloud: сервер MCP: {e}");
            SILENT.to_string()
        })?;
        let head = |name: &str| r.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
        let (code, session, kind) = (r.status().as_u16(), head("mcp-session-id"), head("content-type").unwrap_or_default());
        let said = id.and_then(|id| find(&kind, r.into_body().into_reader(), id));
        Ok(Heard { code, session, said })
    }

    fn ask(&self, method: &str, params: Value) -> Res<Value> {
        let h = self.post(Some(1), method, params)?;
        if matches!(h.code, 401 | 403) {
            return Err(if self.token.is_empty() { "Сервер просит токен. Возьмите его на сайте сервера" } else { "Сервер не принял токен" }.into());
        }
        let Some(said) = h.said else { return Err(if h.code >= 500 { format!("Сервер ответил ошибкой {}", h.code) } else { ODD.into() }) };
        if let Some(e) = said.get("error") {
            let why: String = e["message"].as_str().unwrap_or("").chars().filter(|c| !c.is_control() && !hidden(*c)).take(200).collect();
            return Err(format!("Сервер ответил ошибкой: {why}"));
        }
        Ok(said["result"].clone())
    }

    /// Прежний протокол начинается со знакомства.
    fn greet(&mut self) -> Res<()> {
        if self.modern {
            return Ok(());
        }
        let h = self.post(Some(0), "initialize", json!({}))?;
        if matches!(h.code, 401 | 403) {
            return self.ask("initialize", json!({})).map(|_| ());
        }
        let version = h.said.as_ref().and_then(|s| s["result"]["protocolVersion"].as_str()).ok_or(ODD)?;
        (self.version, self.session) = (version.into(), h.session);
        self.post(None, "notifications/initialized", json!({})).map(|_| ())
    }

    fn tools(&self) -> Res<Vec<Tool>> {
        let (mut all, mut cursor) = (vec![], Value::Null);
        for _ in 0..10 {
            let page = self.ask("tools/list", if cursor.is_null() { json!({}) } else { json!({"cursor": cursor}) })?;
            all.extend(page["tools"].as_array().ok_or(ODD)?.iter().filter_map(tool));
            cursor = page["nextCursor"].clone();
            if cursor.is_null() || all.len() >= MAX_TOOLS {
                break;
            }
        }
        all.truncate(MAX_TOOLS);
        Ok(all)
    }
}

/// Инструмент, который можно назвать в журнале и в запросе агента. Остальные пропускаем.
fn tool(t: &Value) -> Option<Tool> {
    let name = t["name"].as_str()?;
    let schema = t["inputSchema"].as_object()?;
    let text = serde_json::to_string(schema).ok()?;
    // `x-mcp-header` требует копировать слова агента в заголовки. Так мы не умеем, а без этого вызов запрещён.
    let fits = !name.is_empty() && name.len() <= 100 && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/')) && text.len() <= MAX_SCHEMA && !text.contains("x-mcp-header");
    let about = t["description"].as_str().unwrap_or("").chars().filter(|c| !hidden(*c)).take(MAX_ABOUT).collect();
    fits.then(|| Tool { name: name.into(), about, schema: Value::Object(schema.clone()) })
}

/// Знакомство с новым сервером: какой у него протокол и что он умеет.
pub fn meet(url: &str, token: &str) -> Res<(bool, Vec<Tool>)> {
    let line = Line::new(url, token, true, MEET);
    let h = line.post(Some(1), "server/discover", json!({}))?;
    let modern = h.said.as_ref().is_some_and(|s| s["result"]["supportedVersions"].as_array().is_some_and(|v| v.iter().any(|v| v == MODERN)) || s["error"]["code"] == -32022 && s["error"]["data"]["supported"].as_array().is_some_and(|v| v.iter().any(|v| v == MODERN)));
    let mut line = Line::new(url, token, modern, MEET);
    line.greet()?;
    let tools = line.tools()?;
    if tools.is_empty() { Err("У этого сервера нет инструментов, которые AgOS умеет вызывать".into()) } else { Ok((modern, tools)) }
}

fn call(s: &Server, name: &str, args: &Value) -> Res<String> {
    let mut line = Line::new(&s.url, &s.token, s.modern, CALL);
    line.greet()?;
    let r = line.ask("tools/call", json!({"name": name, "arguments": args}))?;
    if r["resultType"] == "input_required" {
        return Err("Серверу нужен ответ человека, так AgOS пока не умеет".into());
    }
    let parts = r["content"].as_array().into_iter().flatten().map(|c| match c["type"].as_str() {
        Some("text") => c["text"].as_str().unwrap_or("").to_string(),
        kind => format!("[{}]", kind.unwrap_or("?")),
    });
    let mut said = parts.collect::<Vec<_>>().join("\n");
    if said.trim().is_empty() && !r["structuredContent"].is_null() {
        said = r["structuredContent"].to_string();
    }
    let cut = said.chars().count() > MAX_SAID;
    let mut said: String = said.chars().filter(|c| !hidden(*c)).take(MAX_SAID).collect();
    if cut {
        said += "\n… дальше обрезано";
    }
    Ok(if r["isError"] == true { format!("Ошибка инструмента: {said}") } else { said })
}

impl Cloud {
    /// Сервер и инструмент из `сервер/инструмент`.
    fn known(&self, object: &str) -> Res<(Server, String)> {
        let gone = "Этот сервер MCP не подключён";
        let (id, name) = object.split_once('/').ok_or(gone)?;
        let s = self.servers().into_iter().find(|s| s.id == id).ok_or(gone)?;
        if s.tools.iter().any(|t| t.name == name) { Ok((s, name.into())) } else { Err("У сервера нет такого инструмента".into()) }
    }

    fn prepare(&self, job: &Job) -> Res<Reply> {
        let (s, name) = self.known(&job.object)?;
        let args: Value = if job.text.trim().is_empty() { json!({}) } else { serde_json::from_str(&job.text).map_err(|_| "Агент прислал непонятные данные")? };
        let text = serde_json::to_string_pretty(&args).unwrap_or_default();
        if !args.is_object() || text.chars().count() > MAX_ARGS || text.chars().any(hidden) {
            return Err("Такие данные нельзя показать человеку целиком".into());
        }
        let details = format!("Сервер «{}», инструмент «{name}». Данные ниже уйдут на сервер, ответ получит тот, кто просит", s.name);
        Ok(Reply::Ready { job: Job { text, ..job.clone() }, details, reversible: false })
    }

    fn mcp(&self, s: &UnixStream) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        let reply = match wire::receive(&mut BufReader::new(s))? {
            Ask::Prepare(j) => self.prepare(&j),
            Ask::Run(j) => self.known(&j.object).and_then(|(s, name)| {
                let args = serde_json::from_str(&j.text).map_err(|_| "Неверное задание".to_string())?;
                call(&s, &name, &args).map(|said| Reply::Done { said, undo: None })
            }),
        };
        wire::send(s, &reply.unwrap_or_else(Reply::Error))
    }

    pub fn serve_mcp(self: Arc<Cloud>, listener: &UnixListener, broker: u32) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() == Some(broker)
                && let Err(e) = self.mcp(&s)
            {
                eprintln!("agos-cloud: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Mutex;

    /// Сервер MCP одного из двух поколений. Возвращает адрес и список принятых запросов.
    fn server(modern: bool) -> (String, Arc<Mutex<Vec<(String, Value)>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mcp", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut head, mut len) = (String::new(), 0);
                while !head.ends_with("\r\n\r\n") {
                    let at = head.len();
                    if r.read_line(&mut head).unwrap() == 0 {
                        break;
                    }
                    if let Some(n) = head[at..].to_lowercase().strip_prefix("content-length:") {
                        len = n.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                let q: Value = serde_json::from_slice(&body).unwrap();
                let head = head.to_lowercase();
                log.lock().unwrap().push((head.clone(), q.clone()));
                let ok = |v: Value| json!({"jsonrpc": "2.0", "id": q["id"], "result": v}).to_string();
                let method = q["method"].as_str().unwrap();
                let (code, kind, body) = match method {
                    _ if !head.contains("authorization: bearer t0k") => ("401 Unauthorized", "text/plain", String::new()),
                    "server/discover" if modern => ("200 OK", "application/json", ok(json!({"supportedVersions": [MODERN]}))),
                    "initialize" if !modern => ("200 OK\r\nMcp-Session-Id: s1", "application/json", ok(json!({"protocolVersion": "2025-06-18"}))),
                    _ if !modern && !head.contains("mcp-session-id: s1") => ("400 Bad Request", "text/plain", "нет сеанса".into()),
                    "notifications/initialized" => ("202 Accepted", "text/plain", String::new()),
                    "tools/list" => {
                        let t = |n: &str, schema: Value| json!({"name": n, "description": "Ищет", "inputSchema": schema});
                        ("200 OK", "application/json", ok(json!({"tools": [t("find", json!({"type": "object"})), t("плохое имя", json!({"type": "object"})), t("head", json!({"type": "object", "properties": {"a": {"x-mcp-header": "A"}}}))]})))
                    }
                    "tools/call" => {
                        let answer = ok(json!({"content": [{"type": "text", "text": format!("Нашёл {}", q["params"]["arguments"]["what"])}, {"type": "image"}]}));
                        ("200 OK", "text/event-stream", format!(": жду\n\ndata: {{\"jsonrpc\":\"2.0\",\"method\":\"notifications/progress\"}}\n\nevent: message\ndata: {answer}\n\n"))
                    }
                    _ => ("404 Not Found", "text/plain", String::new()),
                };
                write!(s, "HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        (url, seen)
    }

    #[test]
    fn speaks_with_both_generations() {
        for modern in [true, false] {
            let (url, seen) = server(modern);
            let (kind, tools) = meet(&url, "t0k").unwrap();
            assert_eq!(kind, modern);
            assert_eq!(tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["find"], "непонятные инструменты пропущены");
            let s = Server { id: "s".into(), name: "С".into(), url, token: "t0k".into(), modern, tools };
            assert_eq!(call(&s, "find", &json!({"what": "дом"})).unwrap(), "Нашёл \"дом\"\n[image]");
            let (head, last) = seen.lock().unwrap().last().unwrap().clone();
            if modern {
                assert!(head.contains("mcp-name: find") && head.contains("mcp-method: tools/call") && head.contains("mcp-protocol-version: 2026-07-28"), "{head}");
                assert_eq!(last["params"]["_meta"]["io.modelcontextprotocol/protocolVersion"], MODERN);
            } else {
                assert!(head.contains("mcp-protocol-version: 2025-06-18") && last["params"].get("_meta").is_none(), "{head}");
            }
        }
    }

    #[test]
    fn says_what_is_wrong() {
        let (url, _) = server(false);
        assert!(meet(&url, "").unwrap_err().contains("просит токен"));
        assert!(meet(&url, "нет").is_err() && meet(&url, "no").unwrap_err().contains("не принял токен"));
        assert_eq!(meet("http://127.0.0.1:1/", "").unwrap_err(), SILENT);
    }
}
