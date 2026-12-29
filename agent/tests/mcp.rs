//! AgOS как сервер MCP. Вместо службы прав подделка.

use agos_agent::{mcp, peer};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;
use std::{fs, thread};

fn bench(name: &str, reply: &'static str) -> (UnixStream, BufReader<UnixStream>, Receiver<Value>) {
    let dir = std::env::temp_dir().join(format!("agos-mcp-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let (to, asked) = channel();
    let l = UnixListener::bind(dir.join("broker")).unwrap();
    thread::spawn(move || {
        for s in l.incoming() {
            let mut s = s.unwrap();
            let mut line = String::new();
            let mut r = BufReader::new(s.try_clone().unwrap());
            r.read_line(&mut line).unwrap();
            to.send(serde_json::from_str(&line).unwrap()).unwrap();
            writeln!(s, "{}", r#"{"waiting":{"what":"Изменить громкость","details":""}}"#).unwrap();
            if reply.is_empty() {
                // Человек думает. Программа закрылась, значит и просьбы больше нет.
                line.clear();
                assert_eq!(r.read_line(&mut line).unwrap(), 0);
                to.send(json!("отозвано")).unwrap();
            } else {
                writeln!(s, "{reply}").unwrap();
            }
        }
    });
    let l = UnixListener::bind(dir.join("mcp")).unwrap();
    let broker = dir.join("broker");
    thread::spawn(move || mcp::serve(&l, peer::me().uid, &broker));
    let s = UnixStream::connect(dir.join("mcp")).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    (s.try_clone().unwrap(), BufReader::new(s), asked)
}

fn hear(r: &mut BufReader<UnixStream>) -> Value {
    let mut line = String::new();
    r.read_line(&mut line).unwrap();
    serde_json::from_str(&line).unwrap()
}

const OK: &str = r#"{"done":{"said":"Громкость теперь 40 %","undoable":true}}"#;

#[test]
fn old_client_says_hello_first() {
    let (mut s, mut r, asked) = bench("old", OK);
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "Ред\u{202e}актор", "version": "1"}}})).unwrap();
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).unwrap();
    assert_eq!(hear(&mut r)["result"]["protocolVersion"], "2025-06-18");
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"})).unwrap();
    let list = hear(&mut r);
    let names: Vec<_> = list["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"set_volume") && !names.contains(&"run_command"), "{names:?}");
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "set_volume", "arguments": {"percent": 40}}})).unwrap();
    let said = hear(&mut r);
    assert_eq!((said["id"].as_i64(), said["result"]["isError"].as_bool()), (Some(3), Some(false)));
    let ask = asked.recv().unwrap();
    assert_eq!((ask["tool"].as_str(), ask["object"].as_str(), ask["by"].as_str()), (Some("audio.volume"), Some("40"), Some("Редактор (MCP)")));
}

#[test]
fn new_client_needs_no_hello() {
    let (mut s, mut r, asked) = bench("new", r#"{"denied":"Человек отказал"}"#);
    let meta = |v: &str| json!({"io.modelcontextprotocol/protocolVersion": v, "io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/clientInfo": {"name": "x", "version": "1"}});
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": "d", "method": "server/discover", "params": {"_meta": meta("2026-07-28")}})).unwrap();
    let d = hear(&mut r)["result"].clone();
    assert_eq!((&d["supportedVersions"], d["resultType"].as_str()), (&json!(["2026-07-28"]), Some("complete")));
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list", "params": {"_meta": meta("2030-01-01")}})).unwrap();
    assert_eq!(hear(&mut r)["error"]["code"], -32022);
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 2, "method": "tools/call", "params": {"name": "set_volume", "arguments": {"percent": "40"}, "_meta": meta("2026-07-28")}})).unwrap();
    let r2 = hear(&mut r)["result"].clone();
    assert_eq!((r2["isError"].as_bool(), r2["content"][0]["text"].as_str()), (Some(true), Some("Не сделано. Человек отказал")));
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 3, "method": "tools/call", "params": {"name": "read_journal"}})).unwrap();
    assert_eq!(hear(&mut r)["error"]["code"], -32602, "журнал программам не отдаём");
    writeln!(s, "{{").unwrap();
    assert_eq!(hear(&mut r)["error"]["code"], -32700);
    assert_eq!(asked.try_iter().count(), 1);
}

#[test]
fn closed_program_withdraws_its_question() {
    let (mut s, r, asked) = bench("gone", "");
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "undo_last_action"}})).unwrap();
    asked.recv().unwrap();
    drop((s, r));
    assert_eq!(asked.recv_timeout(Duration::from_secs(5)).unwrap(), "отозвано");
}

/// Доктор доступен программам как инструменты MCP (ADR 0048).
#[test]
fn doctor_is_offered_to_programs() {
    let (mut s, mut r, asked) = bench("doctor", OK);
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"})).unwrap();
    let list = hear(&mut r);
    let tools = list["result"]["tools"].as_array().unwrap();
    let reads = |name: &str| tools.iter().find(|t| t["name"] == name).map(|t| t["annotations"]["readOnlyHint"].as_bool().unwrap());
    assert_eq!((reads("check_system"), reads("fix_sound"), reads("fix_services"), reads("repair")), (Some(true), Some(false), Some(false), Some(false)));
    for (id, name, args, tool, object) in [(2, "check_system", json!({}), "system.doctor.check", ""), (3, "repair", json!({"what": "wifi"}), "system.repair", "wifi")] {
        writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})).unwrap();
        hear(&mut r);
        let ask = asked.recv().unwrap();
        assert_eq!((ask["tool"].as_str(), ask["object"].as_str().unwrap_or("")), (Some(tool), object), "{name}");
    }
}
