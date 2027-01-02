//! Внешние агенты целиком, но вместо `agos-cloud` и службы прав подделки.

use agos_agent::outside::{Ask, FAILED, LOCAL, LOCAL_END, Outside};
use agos_agent::{peer, wire};
use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Barrier};
use std::{fs, thread};

struct Bench {
    dir: PathBuf,
    sent: Receiver<Value>,
    asked: Receiver<Value>,
}

fn event(delta: Value) -> String {
    format!("data: {}\n\n", json!({"choices": [{"delta": delta}]}))
}

const DONE: &str = "data: [DONE]\n\n";

fn bench(name: &str, code: &'static str, broker: &'static str, reply: impl Fn(&Value) -> String + Send + Sync + 'static) -> Bench {
    let dir = std::env::temp_dir().join(format!("agos-outside-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    let ((to, sent), (tb, asked), reply) = (channel(), channel(), Arc::new(reply));
    let cloud = UnixListener::bind(dir.join("cloud")).unwrap();
    thread::spawn(move || {
        for s in cloud.incoming() {
            let (mut s, to, reply) = (s.unwrap(), to.clone(), reply.clone());
            thread::spawn(move || {
                let mut r = BufReader::new(s.try_clone().unwrap());
                let (mut head, mut len) = (String::new(), 0);
                while !head.ends_with("\r\n\r\n") {
                    let at = head.len();
                    r.read_line(&mut head).unwrap();
                    if let Some(n) = head[at..].strip_prefix("Content-Length: ") {
                        len = n.trim().parse().unwrap();
                    }
                }
                let (code, body) = if head.starts_with("GET /agents ") {
                    ("200 OK", json!([{"id": "1", "name": "Клод", "model": "anthropic/claude"}, {"id": "2", "name": "Грок", "model": "xai/grok"}]).to_string())
                } else if head.starts_with("GET /mcp ") {
                    ("200 OK", json!([{"id": "mcp.example.com", "name": "Погода", "tools": [{"name": "day.now", "about": "Погода сейчас", "schema": {"type": "object"}}]}]).to_string())
                } else {
                    let mut body = vec![0; len];
                    r.read_exact(&mut body).unwrap();
                    let body: Value = serde_json::from_slice(&body).unwrap();
                    let said = reply(&body);
                    to.send(body).unwrap();
                    (code, said)
                };
                write!(s, "HTTP/1.1 {code}\r\n\r\n{body}").unwrap();
            });
        }
    });
    if !broker.is_empty() {
        let l = UnixListener::bind(dir.join("broker")).unwrap();
        thread::spawn(move || {
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut line = String::new();
                BufReader::new(s.try_clone().unwrap()).read_line(&mut line).unwrap();
                let ask: Value = serde_json::from_str(&line).unwrap();
                let said = if ask["tool"] == "cloud.send" { r#"{"done":{"said":"","undoable":false}}"# } else { broker };
                tb.send(ask).unwrap();
                writeln!(s, "{said}").unwrap();
            }
        });
    }
    let l = UnixListener::bind(dir.join("outside")).unwrap();
    let me = Arc::new(Outside { client: peer::me().uid, cloud: dir.join("cloud"), broker: dir.join("broker") });
    thread::spawn(move || me.serve(&l));
    Bench { dir, sent, asked }
}

fn ask(dir: &std::path::Path, ask: &Ask) -> String {
    let mut text = String::new();
    let state = wire::call(&dir.join("outside"), &format!("ask\n{}", serde_json::to_string(ask).unwrap()), |t| {
        text += t;
        true
    });
    assert_eq!(state.unwrap(), wire::State::Ready);
    text
}

fn to(agent: &str, act: bool) -> Ask {
    Ask { agent: agent.into(), question: "Который из них?".into(), act, ..Ask::default() }
}

const OK: &str = r#"{"done":{"said":"Громкость теперь 50 %","undoable":true}}"#;

#[test]
fn all_answer_at_once() {
    // Никто не получит ответ, пока не спросили обоих.
    let both = Barrier::new(2);
    let b = bench("both", "200 OK", OK, move |q| {
        both.wait();
        event(json!({"content": format!("Я {}", q["model"].as_str().unwrap())})) + DONE
    });
    let dir = b.dir.clone();
    let one = thread::spawn(move || ask(&dir, &to("1", false)));
    assert_eq!(ask(&b.dir, &to("2", false)), "Я xai/grok");
    assert_eq!(one.join().unwrap(), "Я anthropic/claude");
    for _ in 0..2 {
        assert!(b.sent.recv().unwrap().get("tools").is_none(), "когда спрашивают нескольких, действий нет");
        let log = b.asked.recv().unwrap();
        assert_eq!(log["tool"], "cloud.send");
        assert!(["anthropic/claude", "xai/grok"].contains(&log["object"].as_str().unwrap()));
        assert!(!log.to_string().contains("Который"), "вопрос в журнал не попадает");
    }
}

#[test]
fn rules_and_skills_reach_the_agent() {
    let b = bench("skills", "200 OK", OK, |q| {
        let last = q["messages"].as_array().unwrap().last().unwrap();
        if last["role"] == "tool" {
            assert_eq!(last["content"], "Полный текст");
            return event(json!({"content": "Прочитал"})) + DONE;
        }
        event(json!({"tool_calls": [{"index": 0, "id": "c", "function": {"name": "read_skill", "arguments": "{\"name\":\"игра\"}"}}]})) + DONE
    });
    let skill = agos_agent::rules::Skill { name: "игра".into(), about: "Делать игры".into(), text: "Полный текст".into() };
    let said = ask(&b.dir, &Ask { rules: "Отвечай стихами".into(), skills: vec![skill], trusted: true, ..to("1", true) });
    assert!(said.contains("Читает навык «игра»") && said.ends_with("Прочитал"), "{said}");
    let first = b.sent.recv().unwrap();
    let system = first["messages"][0]["content"].as_str().unwrap();
    assert!(system.contains("Отвечай стихами") && system.contains("игра: Делать игры") && !system.contains("Полный текст"));
    assert!(b.asked.iter().take(2).all(|a| a["tool"] == "cloud.send"), "навык человека читается без вопроса");
}

#[test]
fn each_agent_remembers_its_own_talk() {
    let b = bench("turns", "200 OK", OK, |_| event(json!({"content": "Да"})) + DONE);
    ask(&b.dir, &Ask { turns: vec![("Раз".into(), "Два".into())], ..to("1", false) });
    let m = b.sent.recv().unwrap()["messages"].clone();
    let said: Vec<_> = m.as_array().unwrap().iter().skip(1).map(|m| (m["role"].as_str().unwrap(), m["content"].as_str().unwrap())).collect();
    assert_eq!(said, [("user", "Раз"), ("assistant", "Два"), ("user", "Который из них?")]);
}

#[test]
fn action_goes_through_the_rights_service_under_its_name() {
    let call = |name: &'static str, args: &'static str| move |_: &Value| event(json!({"content": "Меняю\u{2}"})) + &event(json!({"tool_calls": [{"index": 0, "function": {"name": name, "arguments": args}}]})) + DONE;
    let b = bench("act", "200 OK", OK, call("set_volume", r#"{"percent":"50"}"#));
    // Знак своих слов агент подделать не может.
    assert_eq!(ask(&b.dir, &to("1", true)), format!("Меняю{LOCAL}\nГотово. Громкость теперь 50 %. Вернуть: «отмени последнее»{LOCAL_END}"));
    b.asked.recv().unwrap();
    let a = b.asked.recv().unwrap();
    assert_eq!((a["tool"].as_str(), a["by"].as_str()), (Some("audio.volume"), Some("Клод")));

    // Сервис вызвал функцию, которую ему не давали.
    let b = bench("act-many", "200 OK", OK, call("set_volume", r#"{"percent":"50"}"#));
    assert_eq!(ask(&b.dir, &to("1", false)), "Меняю");
    b.asked.recv().unwrap();
    assert!(b.asked.try_recv().is_err());

    // Прочитанное с компьютера остаётся у человека.
    let b = bench("read", "200 OK", r#"{"done":{"said":"Память: 2 из 4","undoable":false}}"#, call("system_info", "{}"));
    assert!(ask(&b.dir, &to("1", true)).contains("Память: 2 из 4"));
    b.sent.recv().unwrap();
    assert!(b.sent.try_recv().is_err());
}

#[test]
fn nothing_leaves_without_the_journal() {
    let b = bench("nojournal", "200 OK", "", |_| DONE.into());
    assert_eq!(ask(&b.dir, &to("1", false)), format!("{FAILED}Служба прав не отвечает, поэтому вопрос не отправлен"));
    assert!(b.sent.try_recv().is_err());
    assert_eq!(ask(&b.dir, &to("7", false)), format!("{FAILED}Этот агент больше не подключён"));
}

#[test]
fn failure_is_told_in_plain_words() {
    let fail = |name: &str, code, body: &'static str| ask(&bench(name, code, OK, move |_| body.into()).dir, &to("1", false));
    assert!(fail("key", "401 Unauthorized", r#"{"error":{"message":"Incorrect API key"}}"#).contains("не принимает этот ключ"));
    assert!(fail("money", "429 Too Many Requests", "{}").contains("закончились деньги или лимит"));
    let late = fail("net", "200 OK", "data: {\"error\":{\"message\":\"Post: proxyconnect tcp: dial tcp\"}}\n\n");
    assert!(late.contains("Проверьте подключение к интернету"), "{late}");
    assert!(fail("odd", "400 Bad Request", r#"{"error":{"message":"model is retired"}}"#).ends_with("Сервис ответил ошибкой: model is retired"));
    assert!(fail("cut", "200 OK", "data: {\"choices\":[{\"delta\":{\"content\":\"Да\"}}]}\n\n").starts_with("Да\u{1}Ответ оборвался"));
}

fn calls(name: &str, args: &str) -> String {
    event(json!({"tool_calls": [{"index": 0, "id": "z-7", "function": {"name": name, "arguments": args}}]})) + DONE
}

#[test]
fn agent_sees_the_output_and_goes_on() {
    let b = bench("steps", "200 OK", r#"{"done":{"said":"ясно\n","undoable":false}}"#, |q| match q["messages"].as_array().unwrap().len() {
        2 => calls("run_command", r#"{"command":"cat погода.txt"}"#),
        4 => calls("mcp1_day_now", r#"{"city":"Алматы"}"#),
        _ => event(json!({"content": "Сегодня ясно"})) + DONE,
    });
    let said = ask(&b.dir, &to("1", true));
    assert_eq!(said, format!("{LOCAL}$ cat погода.txt\nясно{LOCAL_END}{LOCAL}\nПогода: day.now\nясно{LOCAL_END}\nСегодня ясно"));
    let asked: Vec<_> = b.asked.try_iter().map(|a| (a["tool"].as_str().unwrap().to_string(), a["object"].as_str().unwrap().to_string(), a["text"].as_str().unwrap().to_string())).collect();
    let send = || ("cloud.send".to_string(), "anthropic/claude".to_string(), String::new());
    assert_eq!(asked, [send(), ("cli.run".into(), String::new(), "cat погода.txt".into()), send(), ("mcp.call".into(), "mcp.example.com/day.now".into(), r#"{"city":"Алматы"}"#.into()), send()]);
    let last = b.sent.try_iter().last().unwrap()["messages"].clone();
    assert_eq!((last[2]["tool_calls"][0]["id"].as_str(), last[3]["tool_call_id"].as_str(), last[3]["content"].as_str()), (Some("z-7"), Some("z-7"), Some("ясно\n")));
}

#[test]
fn no_means_stop() {
    let b = bench("no", "200 OK", r#"{"denied":"Человек отказал"}"#, |_| calls("run_command", r#"{"command":"ls"}"#));
    assert_eq!(ask(&b.dir, &to("1", true)), format!("{LOCAL}$ ls\nНе сделано. Человек отказал{LOCAL_END}"));
    assert_eq!(b.sent.try_iter().count(), 1);
}

#[test]
fn agent_cannot_go_on_forever() {
    let b = bench("forever", "200 OK", OK, |_| calls("run_command", r#"{"command":"ls"}"#));
    assert!(ask(&b.dir, &to("1", true)).contains("30 шагов"));
    assert_eq!(b.sent.try_iter().count(), 30);
}

#[test]
fn shared_talk_reaches_the_agent_in_turns() {
    let b = bench("group", "200 OK", OK, |_| event(json!({"content": "Да"})) + DONE);
    let group = vec![(false, "Человек: Привет".into()), (false, "ИИ компьютера: здравствуйте".into()), (true, "и вам".into())];
    assert_eq!(ask(&b.dir, &Ask { group, ..to("1", false) }), "Да");
    let sent = b.sent.recv().unwrap();
    let messages = sent["messages"].as_array().unwrap();
    let roles: Vec<_> = messages.iter().map(|m| m["role"].as_str().unwrap()).collect();
    assert_eq!(roles, ["system", "user", "assistant", "user"], "соседние склеены, после своих слов идёт просьба");
    assert!(messages[0]["content"].as_str().unwrap().contains("Ты в нём «Клод»"));
    assert_eq!(messages[1]["content"], "Человек: Привет\n\nИИ компьютера: здравствуйте");
    assert!(sent.get("tools").is_none());
}
