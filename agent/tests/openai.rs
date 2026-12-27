//! Вход для программ целиком, а вместо моделей и службы прав подделки.

use agos_agent::openai::OpenAi;
use agos_agent::outside::Outside;
use agos_agent::peer;
use agos_agent::service::Agent;
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::{fs, thread};

struct Bench {
    dir: PathBuf,
    own: Receiver<Value>,
    cloud: Receiver<Value>,
    journal: Receiver<Value>,
}

/// Сервер HTTP: на `GET` отдаёт `get`, на `POST` запоминает тело и отдаёт `post` как есть.
fn http(at: &Path, get: String, post: &'static str) -> Receiver<Value> {
    let (tx, rx) = channel();
    let l = UnixListener::bind(at).unwrap();
    thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut head, mut len) = (String::new(), 0);
            while !head.ends_with("\r\n\r\n") {
                let at = head.len();
                r.read_line(&mut head).unwrap();
                if let Some(n) = head[at..].strip_prefix("Content-Length: ") {
                    len = n.trim().parse().unwrap();
                }
            }
            if head.starts_with("GET ") {
                // Проверка «модель жива?» закрывает связь сразу после первой строки ответа.
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\n\r\n{get}").as_bytes());
                continue;
            }
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            tx.send(serde_json::from_slice(&body).unwrap()).unwrap();
            let _ = s.write_all(post.as_bytes());
        }
    });
    rx
}

fn bench(name: &str, broker: bool, own: &'static str, cloud: &'static str) -> Bench {
    let dir = std::env::temp_dir().join(format!("agos-openai-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("model.json"), r#"{"name":"M","file":"w","size_bytes":1,"min_ram_mb":1}"#).unwrap();
    fs::write(dir.join("w"), "x").unwrap();
    let own = http(&dir.join("llm"), "{}".into(), own);
    let cloud = http(&dir.join("cloud"), json!([{"id": "1", "name": "Клод", "model": "anthropic/claude"}]).to_string(), cloud);
    let (tx, journal) = channel();
    if broker {
        let l = UnixListener::bind(dir.join("broker")).unwrap();
        thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut line = String::new();
                BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
                tx.send(serde_json::from_str(&line).unwrap()).unwrap();
                writeln!(s, r#"{{"done":{{"said":"","undoable":false}}}}"#).unwrap();
            }
        });
    }
    let l = UnixListener::bind(dir.join("openai")).unwrap();
    let uid = peer::me().uid;
    let agent = Arc::new(Agent::new(uid, dir.clone(), dir.join("llm"), dir.join("broker"), dir.join("settings")));
    let outside = Arc::new(Outside { client: uid, cloud: dir.join("cloud"), broker: dir.join("broker") });
    thread::spawn(move || Arc::new(OpenAi { agent, outside }).serve(&l));
    Bench { dir, own, cloud, journal }
}

fn call(b: &Bench, first: &str, body: &str) -> String {
    let mut s = UnixStream::connect(b.dir.join("openai")).unwrap();
    write!(s, "{first} HTTP/1.1\r\nHost: agos\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
    let mut said = String::new();
    s.read_to_string(&mut said).unwrap();
    said
}

fn chat(b: &Bench, body: &Value) -> String {
    call(b, "POST /v1/chat/completions", &body.to_string())
}

const STREAM: &str = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"Да\"}}]}\n\ndata: [DONE]\n\n";

#[test]
fn list_has_own_model_and_connected_agents() {
    let b = bench("list", true, STREAM, STREAM);
    let said = call(&b, "GET /v1/models", "");
    let list: Value = serde_json::from_str(said.split_once("\r\n\r\n").unwrap().1).unwrap();
    let ids: Vec<_> = list["data"].as_array().unwrap().iter().map(|m| (m["id"].as_str().unwrap(), m["display_name"].as_str().unwrap())).collect();
    assert_eq!(ids, [("own", "Своя модель, без интернета"), ("anthropic/claude", "Клод")]);
    assert!(call(&b, "GET /anything", "").starts_with("HTTP/1.1 404"));
}

#[test]
fn own_model_gets_only_what_it_can_use() {
    let b = bench("own", false, STREAM, STREAM);
    let ask = json!({"model": "own", "stream": true, "temperature": 1.5, "max_tokens": 99999, "reasoning_effort": "high",
        "response_format": {"type": "json_schema", "json_schema": {"schema": {"type": "object"}}},
        "tools": [{"type": "function", "function": {"name": "f"}}],
        "messages": [{"role": "user", "content": [{"type": "text", "text": "Раз"}, {"type": "image_url", "image_url": {"url": "data:"}}, {"type": "text", "text": "Два"}]}]});
    assert_eq!(chat(&b, &ask), STREAM);
    let got = b.own.recv().unwrap();
    assert_eq!(got["messages"][0]["content"], "Раз\nДва");
    assert_eq!((got["temperature"].as_f64(), got["max_tokens"].as_u64(), got["stream"].as_bool()), (Some(0.4), Some(2048), Some(true)));
    assert_eq!(got["chat_template_kwargs"]["enable_thinking"], false);
    assert_eq!(got["tools"][0]["function"]["name"], "f");
    assert_eq!(got["response_format"], ask["response_format"]);
    assert!(got.get("reasoning_effort").is_none());
    // Ничего не ушло с компьютера: в журнал писать нечего, и служба прав для этого не нужна.
    assert!(b.cloud.try_recv().is_err());
}

#[test]
fn long_text_is_explained() {
    let b = bench("long", true, "HTTP/1.1 400 Bad Request\r\n\r\n{\"error\":{\"message\":\"the request exceeds the available context size\"}}", STREAM);
    let said = chat(&b, &json!({"model": "own", "messages": []}));
    assert!(said.starts_with("HTTP/1.1 400") && said.contains("слишком длинный текст"), "{said}");
}

#[test]
fn agent_is_asked_word_for_word_after_a_journal_entry() {
    let b = bench("cloud", true, STREAM, STREAM);
    let ask = json!({"model": "anthropic/claude", "stream": true, "tools": [{"type": "function"}], "messages": [{"role": "user", "content": "Тайна"}]});
    assert_eq!(chat(&b, &ask), STREAM);
    assert_eq!(b.cloud.recv().unwrap(), ask);
    let log = b.journal.recv().unwrap();
    assert_eq!((log["tool"].as_str(), log["object"].as_str()), (Some("cloud.send"), Some("anthropic/claude")));
    assert!(!log.to_string().contains("Тайна"));

    let gone = chat(&b, &json!({"model": "xai/grok", "messages": []}));
    assert!(gone.starts_with("HTTP/1.1 404") && gone.contains("больше не подключён"));
}

#[test]
fn nothing_leaves_without_the_journal() {
    let b = bench("nojournal", false, STREAM, STREAM);
    let said = chat(&b, &json!({"model": "anthropic/claude", "messages": []}));
    assert!(said.starts_with("HTTP/1.1 503") && said.contains("Служба прав не отвечает"), "{said}");
    assert!(b.cloud.try_recv().is_err());
}

#[test]
fn failures_are_told_in_plain_words() {
    let b = bench("fail", true, STREAM, "HTTP/1.1 401 Unauthorized\r\n\r\n{\"error\":{\"message\":\"Incorrect API key\"}}");
    let said = chat(&b, &json!({"model": "anthropic/claude", "messages": []}));
    assert!(said.starts_with("HTTP/1.1 401") && said.contains("не принимает этот ключ"), "{said}");
    let big = chat(&b, &json!({"model": "own", "messages": "ы".repeat(1 << 20)}));
    assert!(big.starts_with("HTTP/1.1 413") && big.contains("Слишком много данных"));
    assert!(call(&b, "POST /v1/chat/completions", "{").starts_with("HTTP/1.1 400"));
}
