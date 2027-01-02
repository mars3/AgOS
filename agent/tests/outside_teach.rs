//! Агент по ключу настраивает локальную модель (ADR 0070): вызов доходит до службы обучения,
//! перемена пишется в журнал с его именем, а ответ возвращается агенту.

use agos_agent::outside::{Ask, Outside};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;

/// Служба, которая на каждую строку отвечает одной и той же строкой и запоминает просьбу.
fn lines(l: UnixListener, reply: String, seen: Sender<Value>) {
    thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut line = String::new();
            BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
            seen.send(serde_json::from_str(&line).unwrap()).unwrap();
            writeln!(s, "{reply}").unwrap();
        }
    });
}

fn cloud(l: UnixListener, asked: Sender<Value>) {
    thread::spawn(move || {
        let mut turn = 0;
        for mut s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let (mut head, mut len) = (String::new(), 0);
            loop {
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                if let Some(n) = line.strip_prefix("Content-Length: ") {
                    len = n.trim().parse().unwrap();
                }
                if line == "\r\n" {
                    break;
                }
                head += &line;
            }
            let body = if head.starts_with("GET /agents ") {
                r#"[{"id":"a","name":"Облачный","model":"x/y"}]"#.to_string()
            } else if head.starts_with("GET /mcp ") {
                "[]".to_string()
            } else {
                let mut got = vec![0; len];
                r.read_exact(&mut got).unwrap();
                asked.send(serde_json::from_slice(&got).unwrap()).unwrap();
                turn += 1;
                let delta = if turn == 1 {
                    json!({"tool_calls": [{"index": 0, "id": "1", "type": "function", "function": {"name": "local_ai_set", "arguments": "{\"instructions\":\"Отвечай коротко\"}"}}]})
                } else {
                    json!({"content": "Настроил"})
                };
                format!("data: {}\n\ndata: [DONE]\n\n", json!({"choices": [{"delta": delta, "finish_reason": null}]}))
            };
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
        }
    });
}

#[test]
fn an_agent_by_key_tunes_the_local_model() {
    let dir = std::env::temp_dir().join(format!("agos-outside-teach-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let bind = |name: &str| UnixListener::bind(dir.join(name)).unwrap();
    // SAFETY: тест в этом файле один, других потоков ещё нет.
    unsafe { std::env::set_var("AGOS_LEARN", dir.join("learn")) };
    let (asked_tx, asked) = channel();
    let (noted_tx, noted) = channel();
    let (learn_tx, learned) = channel();
    cloud(bind("cloud"), asked_tx);
    lines(bind("broker"), r#"{"done":{"said":"","undoable":false}}"#.into(), noted_tx);
    lines(bind("learn"), serde_json::to_string(&agos_agent::learn::View::default()).unwrap(), learn_tx);
    let outside = Arc::new(Outside { client: agos_agent::peer::me().uid, cloud: dir.join("cloud"), broker: dir.join("broker") });
    let listener = bind("outside");
    thread::spawn(move || outside.serve(&listener));

    let mut s = UnixStream::connect(dir.join("outside")).unwrap();
    let ask = Ask { agent: "a".into(), question: "Настрой локальную модель".into(), act: true, ..Ask::default() };
    write!(s, "ask\n{}", serde_json::to_string(&ask).unwrap()).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let mut said = String::new();
    s.read_to_string(&mut said).unwrap();

    assert!(said.contains("Настраивает локальный ИИ") && said.contains("Отвечай коротко") && said.contains("Настроил"), "{said}");
    let first = asked.recv().unwrap();
    assert!(first["tools"].as_array().unwrap().iter().any(|t| t["function"]["name"] == "local_ai_teach"));
    assert!(learned.recv().unwrap().to_string().contains("Отвечай коротко"));
    let notes: Vec<Value> = noted.try_iter().collect();
    assert!(notes.iter().any(|n| n["tool"] == "harness.changed" && n["by"] == "Облачный"), "{notes:?}");
    // Результат вернулся агенту.
    let second = asked.recv().unwrap();
    assert!(second["messages"].as_array().unwrap().iter().any(|m| m["role"] == "tool" && m["content"].as_str().is_some_and(|c| c.contains("harness"))));
    let _ = std::fs::remove_dir_all(&dir);
}
