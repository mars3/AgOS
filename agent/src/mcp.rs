//! AgOS как сервер MCP (ADR 0027): программа человека просит систему о тех же действиях, что и внешний агент.
//!
//! Строка JSON-RPC в каждую сторону, как в MCP через stdio: `agos mcp` только переносит строки сюда.
//! Понимаем протокол 2026-07-28, где каждый запрос сам по себе, и прежние, с `initialize`.
//! Разрешение спрашивает служба прав, прав у этого файла нет.

use crate::llm::Call;
use crate::skills::{self, End};
use crate::{LLM_SOCKET, commands, llm, peer};
use agos_control::command::{hidden, program};
use agos_control::service::{Ask, Reply};
use agos_control::wire;
use agos_broker::registry;
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

const MODERN: &str = "2026-07-28";
const LEGACY: &[&str] = &["2025-11-25", "2025-06-18", "2025-03-26", "2024-11-05"];
const MAX_LINE: u64 = 256 * 1024;
const MAX_OPEN: usize = 16;
const VERSION: &str = "io.modelcontextprotocol/protocolVersion";
const CLIENT: &str = "io.modelcontextprotocol/clientInfo";
const ABOUT: &str = include_str!("../access.md");
const LOCAL: &str = "ask_local";

/// Имя, которое увидит человек. Приписка не даёт программе назваться подключённым агентом.
fn name(client: &Value) -> String {
    let said = client["title"].as_str().or(client["name"].as_str()).unwrap_or("");
    let plain: String = said.chars().filter(|c| !hidden(*c) && !c.is_whitespace() || *c == ' ').take(20).collect();
    let plain = plain.trim();
    format!("{} (MCP)", if plain.is_empty() { "программа" } else { plain })
}

/// Инструмент брокера за функцией: уровень риска берётся только из реестра.
fn tool(name: &str) -> &str {
    match name {
        "system_command" => "system.run",
        "install_program" => "program.install",
        "remove_program" => "program.remove",
        "check_system" => "system.doctor.check",
        "fix_sound" => "system.doctor.sound",
        "fix_services" => "system.doctor.services",
        "repair" => "system.repair",
        other => commands::by_name(other).map_or(other, |c| c.tool),
    }
}

fn tools() -> Vec<Value> {
    // Окно «Программы» ставит и удаляет через этот же вход, доктор (ADR 0061) тоже.
    // Подключённым агентам этих функций не дают: в COMMANDS их нет.
    let programs = skills::named(&["system_command".into(), "install_program".into(), "remove_program".into()], &[]);
    let commands = commands::COMMANDS.iter().map(commands::Command::function);
    let local = json!({"type": "function", "function": {"name": LOCAL, "description": "Задать вопрос локальной модели AgOS на этом компьютере. Отвечает она словами, ничего не делает", "parameters": {"type": "object", "properties": {"question": {"type": "string", "description": "Вопрос целиком: прошлых вопросов модель не помнит"}}, "required": ["question"]}}});
    let actions = commands.chain(programs).chain(skills::doctor()).chain([local]).map(|t| {
        let f = &t["function"];
        let name = f["name"].as_str().unwrap_or("");
        let level = if name == LOCAL { 0 } else { registry::known(tool(name)).level };
        json!({"name": f["name"], "description": f["description"], "inputSchema": f["parameters"], "annotations": {"readOnlyHint": level == 0, "openWorldHint": false}, "_meta": {"io.agos/level": level}})
    });
    // Настройка и примеры локальной модели (ADR 0070) идут не через службу прав, а в `agos-learn`.
    actions.chain(crate::teach::tools()).collect()
}

/// Вопрос локальной модели без функций: так подключённый агент видит, что она отвечает (ADR 0066).
fn ask_local(socket: &Path, question: &str) -> (bool, String) {
    if question.trim().is_empty() {
        return (false, "Вопрос пустой".into());
    }
    let body = json!({"messages": [{"role": "user", "content": question}], "max_tokens": 512, "temperature": llm::temperature(), "chat_template_kwargs": {"enable_thinking": false}});
    let socket = llm::borrowed(socket).filter(|b| llm::ready(b)).unwrap_or(socket);
    match llm::once(&socket, &body) {
        Ok(said) => match said["choices"][0]["message"]["content"].as_str().map(str::trim) {
            Some(text) if !text.is_empty() => (true, text.into()),
            _ => (false, "Локальная модель ответила пусто".into()),
        },
        Err(_) => (false, "Локальная модель не отвечает: ещё загружается или выключена".into()),
    }
}

/// Одно действие. `None`: такого инструмента нет.
fn act(broker: &Path, params: &Value, by: &str, client: &UnixStream) -> Option<io::Result<(bool, String)>> {
    let known = tools().iter().any(|t| t["name"] == params["name"]);
    let call = Call { name: params["name"].as_str()?.into(), arguments: params["arguments"].as_object().map(|a| Value::from(a.clone()).to_string()).unwrap_or_default(), ..Call::default() };
    if !known {
        return None;
    }
    if call.name == LOCAL {
        return Some(Ok(ask_local(LLM_SOCKET.as_ref(), params["arguments"]["question"].as_str().unwrap_or(""))));
    }
    if let Some(end) = crate::teach::act(broker, &call.name, &params["arguments"], by) {
        return Some(end);
    }
    let Some((request, read)) = skills::translate(&call, "") else { return Some(Ok((false, "Не хватает данных или они неверные".into()))) };
    let request = Ask { by: by.into(), ..request };
    // Строки «жду ответа» клиенту MCP не нужны, а узнать, что он ушёл, надо: вопрос исчезнет с экрана.
    let run = || -> io::Result<(bool, String)> {
        let (ours, mut theirs) = UnixStream::pair()?;
        let done = AtomicBool::new(false);
        std::thread::scope(|s| {
            s.spawn(|| {
                while !done.load(Ordering::Relaxed) {
                    if peer::gone(client) {
                        let _ = ours.shutdown(Shutdown::Both);
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
            });
            let end = skills::request(broker, &request, read, &mut theirs);
            done.store(true, Ordering::Relaxed);
            Ok(match end? {
                End::Read(text) => (true, text),
                End::Said { text, done } => (done, text),
            })
        })
    };
    Some(run())
}

/// Claude Code и Codex сообщают о деле до того, как его сделать (ADR 0031). Из команды берётся
/// только имя программы: в самой команде бывают слова человека.
fn told(broker: &Path, params: &Value, by: &str) -> bool {
    let object = match (params["command"].as_str(), params["tool"].as_str()) {
        (Some(c), _) => program(c),
        (None, Some(t)) => program(t),
        _ => return false,
    };
    matches!(wire::call(broker, &Ask { tool: "cli.told".into(), object, by: by.into(), ..Ask::default() }, Duration::from_secs(10)), Ok(Reply::Done { .. }))
}

/// Ответ на одну строку. Уведомлениям не отвечают.
fn answer(line: &str, broker: &Path, by: &mut String, client: &UnixStream) -> io::Result<Option<Value>> {
    let fail = |id: &Value, code: i32, message: &str, data: Value| {
        let mut error = json!({"code": code, "message": message});
        if !data.is_null() {
            error["data"] = data;
        }
        Ok(Some(json!({"jsonrpc": "2.0", "id": id, "error": error})))
    };
    let Ok(q) = serde_json::from_str::<Value>(line) else { return fail(&Value::Null, -32700, "Parse error", Value::Null) };
    let (id, params) = (&q["id"], &q["params"]);
    let Some(method) = q["method"].as_str() else { return if q["result"].is_null() && q["error"].is_null() { fail(id, -32600, "Invalid Request", Value::Null) } else { Ok(None) } };
    if id.is_null() {
        return Ok(None);
    }
    let meta = &params["_meta"];
    let modern = match meta[VERSION].as_str() {
        None => false,
        Some(MODERN) => true,
        Some(v) if LEGACY.contains(&v) => false,
        Some(v) => return fail(id, -32022, "Unsupported protocol version", json!({"supported": [MODERN], "requested": v})),
    };
    if meta[CLIENT].is_object() {
        *by = name(&meta[CLIENT]);
    }
    let me = json!({"name": "agos", "title": "AgOS", "version": env!("CARGO_PKG_VERSION")});
    let mut result = match method {
        "initialize" => {
            *by = name(&params["clientInfo"]);
            let version = params["protocolVersion"].as_str().filter(|v| LEGACY.contains(v)).unwrap_or(LEGACY[0]);
            json!({"protocolVersion": version, "capabilities": {"tools": {}}, "serverInfo": me, "instructions": ABOUT})
        }
        "server/discover" => json!({"supportedVersions": [MODERN], "capabilities": {"tools": {}}, "instructions": ABOUT, "ttlMs": 3_600_000, "cacheScope": "public"}),
        "ping" => json!({}),
        "tools/list" => json!({"tools": tools(), "ttlMs": 3_600_000, "cacheScope": "public"}),
        "tools/call" => match act(broker, params, by, client) {
            None => return fail(id, -32602, "Unknown tool", Value::Null),
            Some(end) => {
                let (good, text) = end?;
                json!({"content": [{"type": "text", "text": text}], "isError": !good})
            }
        },
        "agos/told" => {
            if !told(broker, params, &name(&json!({"name": params["by"]}))) {
                return fail(id, -32603, "Not recorded", Value::Null);
            }
            json!({})
        }
        _ => return fail(id, -32601, "Method not found", Value::Null),
    };
    if modern || method == "server/discover" {
        result["resultType"] = "complete".into();
        result["_meta"] = json!({"io.modelcontextprotocol/serverInfo": me});
    }
    Ok(Some(json!({"jsonrpc": "2.0", "id": id, "result": result})))
}

fn talk(mut s: &UnixStream, broker: &Path) -> io::Result<()> {
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let (mut r, mut by) = (BufReader::new(s), name(&Value::Null));
    loop {
        let mut line = String::new();
        (&mut r).take(MAX_LINE).read_line(&mut line)?;
        if !line.ends_with('\n') {
            return Ok(());
        }
        if line.trim().is_empty() {
            continue;
        }
        if let Some(said) = answer(&line, broker, &mut by, s)? {
            s.write_all(format!("{said}\n").as_bytes())?;
        }
    }
}

pub fn serve(listener: &UnixListener, client: u32, broker: &Path) {
    let open = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(client) || open.load(Ordering::Relaxed) >= MAX_OPEN {
                continue;
            }
            open.fetch_add(1, Ordering::Relaxed);
            let open = &open;
            scope.spawn(move || {
                // Клиент ушёл посреди просьбы: это не сбой.
                if let Err(e) = talk(&s, broker)
                    && e.kind() != io::ErrorKind::BrokenPipe
                {
                    eprintln!("agos-agent: MCP: {e}");
                }
                open.fetch_sub(1, Ordering::Relaxed);
            });
        }
    });
}
