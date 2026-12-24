//! Служба целиком, но вместо `llama-server` поддельный сервер.

use agos_agent::service::Agent;
use agos_agent::wire::{State, call};
use agos_agent::peer;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use std::{fs, thread};

struct Bench {
    dir: PathBuf,
    /// Тела запросов, которые получила модель.
    asked: Receiver<String>,
}

fn event(text: &str) -> String {
    format!("data: {}\n\n", serde_json::json!({"choices": [{"delta": {"content": text}, "finish_reason": null}]}))
}

/// Режет поток на куски по 7 байт: буквы и строки разрываются посередине.
fn chunked(s: &mut UnixStream, body: &str, finish: bool) {
    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n");
    for part in body.as_bytes().chunks(7) {
        let _ = write!(s, "{:x}\r\n", part.len());
        let _ = s.write_all(part);
        let _ = s.write_all(b"\r\n");
    }
    if finish {
        let _ = s.write_all(b"0\r\n\r\n");
    }
}

fn bench(name: &str, model: bool, health: &'static str, reply: impl Fn(&mut UnixStream) + Send + 'static) -> Bench {
    let dir = std::env::temp_dir().join(format!("agos-agent-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    if model {
        fs::write(dir.join("model.json"), r#"{"name":"M","file":"w","size_bytes":1,"min_ram_mb":1}"#).unwrap();
        fs::write(dir.join("w"), "x").unwrap();
    }
    let (tx, asked) = channel();
    let llm = UnixListener::bind(dir.join("llm")).unwrap();
    let reply = Arc::new(Mutex::new(reply));
    thread::spawn(move || {
        for s in llm.incoming() {
            let mut s = s.unwrap();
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
            if head.starts_with("GET /health ") {
                write!(s, "HTTP/1.1 {health}\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
                continue;
            }
            assert!(head.starts_with("POST /v1/chat/completions "));
            let mut body = vec![0; len];
            r.read_exact(&mut body).unwrap();
            tx.send(String::from_utf8(body).unwrap()).unwrap();
            let reply = reply.clone();
            thread::spawn(move || reply.lock().unwrap()(&mut s));
        }
    });
    let listener = UnixListener::bind(dir.join("agent")).unwrap();
    let agent = Arc::new(Agent::new(peer::me().uid, dir.clone(), dir.join("llm")));
    thread::spawn(move || agent.serve(&listener));
    Bench { dir, asked }
}

impl Bench {
    fn call(&self, request: &str) -> (std::io::Result<State>, String) {
        let mut text = String::new();
        let state = call(&self.dir.join("agent"), request, |t| {
            text += t;
            true
        });
        (state, text)
    }
}

#[test]
fn answer_arrives_whole() {
    let b = bench("whole", true, "200 OK", |s| {
        chunked(s, &(event("Небо ") + ": ping\n\n" + &event("синее 🌌") + "data: [DONE]\n\n"), true);
    });
    assert_eq!(b.call("status\n").0.unwrap(), State::Ready);
    let (state, text) = b.call("ask\nПочему \"небо\" синее?\nКоротко.");
    assert_eq!((state.unwrap(), text.as_str()), (State::Ready, "Небо синее 🌌"));
    let sent: serde_json::Value = serde_json::from_str(&b.asked.recv().unwrap()).unwrap();
    assert_eq!(sent["messages"][1]["content"], "Почему \"небо\" синее?\nКоротко.");
    // Инструментов у модели нет.
    assert!(sent.get("tools").is_none());
}

#[test]
fn broken_answer_is_not_passed_off_as_whole() {
    let b = bench("broken", true, "200 OK", |s| chunked(s, &event("Небо"), false));
    let (state, text) = b.call("ask\nПочему?");
    assert!(state.is_err());
    assert_eq!(text, "Небо");
}

#[test]
fn server_error_is_an_error() {
    let b = bench("error", true, "200 OK", |s| {
        let _ = s.write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 2\r\n\r\n{}");
    });
    assert!(b.call("ask\nПочему?").0.is_err());
}

#[test]
fn says_why_there_is_no_answer() {
    let loading = bench("loading", true, "503 Service Unavailable", |_| {});
    assert_eq!(loading.call("ask\nТы тут?").0.unwrap(), State::Loading);
    let none = bench("none", false, "200 OK", |_| {});
    assert_eq!(none.call("status").0.unwrap(), State::NoModel);
    assert_eq!(none.call("ask\nТы тут?").0.unwrap(), State::NoModel);
}

#[test]
fn second_question_waits_its_turn_but_status_answers() {
    let (go, wait) = channel::<()>();
    let b = bench("busy", true, "200 OK", move |s| {
        let _ = wait.recv();
        chunked(s, &(event("Да") + "data: [DONE]\n\n"), true);
    });
    let path = b.dir.join("agent");
    let first = thread::spawn(move || call(&path, "ask\nПервый", |_| true));
    b.asked.recv().unwrap();
    assert_eq!(b.call("ask\nВторой").0.unwrap(), State::Busy);
    assert_eq!(b.call("status").0.unwrap(), State::Ready);
    go.send(()).unwrap();
    assert_eq!(first.join().unwrap().unwrap(), State::Ready);
}

#[test]
fn leaving_stops_the_model() {
    let (tx, stopped) = channel();
    let b = bench("leave", true, "200 OK", move |s| {
        let _ = s.write_all(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n");
        let e = event("ещё ");
        while write!(s, "{:x}\r\n{e}\r\n", e.len()).is_ok() {
            thread::sleep(Duration::from_millis(5));
        }
        let _ = tx.send(());
    });
    let mut s = UnixStream::connect(b.dir.join("agent")).unwrap();
    s.write_all("ask\nГовори".as_bytes()).unwrap();
    s.shutdown(std::net::Shutdown::Write).unwrap();
    let mut some = [0; 20];
    s.read_exact(&mut some).unwrap();
    drop(s);
    stopped.recv_timeout(Duration::from_secs(5)).unwrap();
}
