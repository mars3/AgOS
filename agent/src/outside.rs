//! Вопросы внешним агентам (ADR 0027). Ключей и сети здесь нет: всё идёт через `agos-cloud`,
//! а просьбы агента о действиях через ту же службу прав, что и у своего ИИ.
//!
//! Протокол как у `wire.rs`: `ask`, но вместо текста вопроса JSON [`Ask`]. В ответе текст агента,
//! между `LOCAL` и `LOCAL_END` слова самой AgOS (в следующий вопрос они не попадают),
//! после `FAILED` причина сбоя.

use crate::llm::{self, Refused};
use crate::skills::{self, End};
use crate::{peer, wire};
use agos_cloud::wire::Agent;
use agos_control::service::{self, Reply};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::io::{self, Error, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

pub const FAILED: char = '\u{1}';
pub const LOCAL: char = '\u{2}';
pub const LOCAL_END: char = '\u{3}';

const MAX_ASK: u64 = 512 * 1024;
/// Длинная история стоит денег на каждом вопросе.
const MAX_TURNS: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub agent: String,
    pub question: String,
    /// Вопрос и ответ этого же агента, от старых к новым.
    #[serde(default)]
    pub turns: Vec<(String, String)>,
    /// Можно ли агенту просить о действиях. Когда спрашивают сразу нескольких, нельзя:
    /// иначе громкость прибавили бы столько раз, сколько агентов.
    #[serde(default)]
    pub act: bool,
}

pub struct Outside {
    pub client: u32,
    pub cloud: PathBuf,
    pub broker: PathBuf,
}

fn system(act: bool) -> Value {
    let mut text = "Ты отвечаешь человеку в операционной системе AgOS. Это не Windows. \
Отвечай на языке вопроса, по делу, обычным текстом без разметки. Не знаешь ответа, так и скажи."
        .to_string();
    if act {
        text += " Функции меняют этот компьютер. Вызывай их, только когда человек прямо об этом просит. \
Разрешение у него спросит система, сам не спрашивай. Результат функции человек увидит сам, тебе он не придёт: \
не говори, что что-то сделано или прочитано.";
    }
    json!({"role": "system", "content": text})
}

/// Список короче, чем у своего ИИ. Последнее слово за службой прав, там он записан ещё раз.
fn functions() -> Vec<Value> {
    let f = |name: &str, about: &str, args: Value| {
        let required: Vec<_> = args.as_object().into_iter().flat_map(|a| a.keys().cloned()).collect();
        json!({"type": "function", "function": {"name": name, "description": about, "parameters": {"type": "object", "properties": args, "required": required}}})
    };
    let percent = || json!({"percent": {"type": "string", "description": "От 0 до 100, например 60. Сдвиг со знаком: +20 или -20"}});
    vec![
        f("set_volume", "Изменить громкость звука", percent()),
        f("set_brightness", "Изменить яркость экрана", percent()),
        f("create_note", "Создать заметку", json!({"text": {"type": "string", "description": "Полный текст заметки"}})),
        f("undo_last_action", "Отменить последнее действие ИИ", json!({})),
        f("system_info", "Показать человеку память, место на диске и заряд батареи", json!({})),
        f("network_status", "Показать человеку состояние сети", json!({})),
    ]
}

/// Причина сбоя словами для человека. Слова сервиса показываем, только если своих нет.
pub(crate) fn explain(e: &Error) -> String {
    let Some(r) = e.get_ref().and_then(|e| e.downcast_ref::<Refused>()) else {
        return "Ответ оборвался. Попробуйте ещё раз".into();
    };
    let why = r.why.to_lowercase();
    let says = |words: &[&str]| words.iter().any(|w| why.contains(w));
    if says(&["proxyconnect", "dial tcp", "no such host", "bad gateway", "timeout"]) {
        "Сервис не отвечает. Проверьте подключение к интернету".into()
    } else if matches!(r.code, 402 | 429) || says(&["http 402", "http 429", "insufficient", "quota", "credit balance", "rate limit"]) {
        "Сервис не отвечает: закончились деньги или лимит на этом ключе".into()
    } else if matches!(r.code, 401 | 403) || says(&["http 401", "http 403"]) {
        "Сервис больше не принимает этот ключ. Отключите агента и подключите заново".into()
    } else if r.code == 503 {
        "Служба внешних ИИ не запустилась. Попробуйте ещё раз".into()
    } else {
        let said = serde_json::from_str::<Value>(&r.why).ok();
        let said = said.as_ref().and_then(|v| v.pointer("/error/message").or_else(|| v.get("message"))).and_then(Value::as_str).unwrap_or("");
        let said: String = said.chars().filter(|c| !c.is_control()).take(200).collect();
        if said.is_empty() { "Сервис ответил ошибкой".into() } else { format!("Сервис ответил ошибкой: {said}") }
    }
}

fn clean(text: &str) -> String {
    text.replace(['\0', FAILED, LOCAL, LOCAL_END], "")
}

impl Outside {
    /// Служба не отвечает: значит, никто не подключён.
    pub(crate) fn agents(&self) -> Vec<Agent> {
        llm::get(&self.cloud, "/agents").and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    fn agent(&self, id: &str) -> Option<Agent> {
        self.agents().into_iter().find(|a| a.id == id)
    }

    /// Запись в журнал до отправки. Не записалось, значит и не отправлено.
    pub(crate) fn journal(&self, a: &Agent) -> Result<(), String> {
        let ask = service::Ask { tool: "cloud.send".into(), object: a.model.clone(), by: a.name.clone(), ..Default::default() };
        match agos_control::wire::call(&self.broker, &ask, Duration::from_secs(10)) {
            Ok(Reply::Done { .. }) => Ok(()),
            Ok(Reply::Denied(why) | Reply::Failed(why)) => Err(why),
            _ => Err("Служба прав не отвечает, поэтому вопрос не отправлен".into()),
        }
    }

    fn answer(&self, mut s: UnixStream) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        let mut text = String::new();
        (&mut s).take(MAX_ASK).read_to_string(&mut text)?;
        let ask: Ask = serde_json::from_str(text.strip_prefix("ask\n").unwrap_or_default())?;
        if ask.question.chars().count() > wire::MAX_QUESTION {
            return writeln!(s, "{}", wire::State::TooLong.word());
        }
        writeln!(s, "{}", wire::State::Ready.word())?;
        let end = match self.agent(&ask.agent) {
            None => Err("Этот агент больше не подключён".into()),
            Some(a) => self.journal(&a).and_then(|()| self.talk(&mut s, &a, &ask).map_err(|e| {
                if e.get_ref().is_none_or(|e| !e.is::<Refused>()) {
                    eprintln!("agos-agent: {}: {e}", a.model);
                }
                explain(&e)
            })),
        };
        if let Err(why) = end {
            write!(s, "{FAILED}{why}")?;
        }
        s.write_all(&[0])
    }

    fn talk(&self, s: &mut UnixStream, a: &Agent, ask: &Ask) -> io::Result<()> {
        let mut messages = vec![system(ask.act)];
        for (q, said) in &ask.turns[ask.turns.len().saturating_sub(MAX_TURNS)..] {
            messages.push(json!({"role": "user", "content": q}));
            messages.push(json!({"role": "assistant", "content": said}));
        }
        messages.push(json!({"role": "user", "content": ask.question}));
        let mut body = json!({"model": a.model, "messages": messages, "stream": true});
        if ask.act {
            body["tools"] = functions().into();
        }
        let mut wrote = false;
        let calls = llm::stream(&self.cloud, &body, Duration::from_secs(300), |text| {
            let text = clean(text);
            wrote |= !text.is_empty();
            s.write_all(text.as_bytes())
        })?;
        for call in calls.iter().filter(|_| ask.act) {
            write!(s, "{LOCAL}{}", if wrote { "\n" } else { "" })?;
            wrote = true;
            let end = match skills::translate(call, &ask.question) {
                Some((request, read)) => skills::request(&self.broker, &service::Ask { by: a.name.clone(), ..request }, read, s)?,
                None => End::Said("Агент попросил о том, чего AgOS не понимает. Ничего не сделано".into()),
            };
            // Прочитанное видит человек. Сведения о компьютере наружу не уходят.
            let (End::Said(text) | End::Read(text)) = end;
            write!(s, "{}{LOCAL_END}", clean(&text))?;
        }
        if wrote { Ok(()) } else { Err(Error::other(Refused { code: 0, why: String::new() })) }
    }

    pub fn serve(self: Arc<Outside>, listener: &UnixListener) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(self.client) {
                continue;
            }
            let me = self.clone();
            // Каждый агент отвечает в своём потоке: спросить можно сразу всех.
            std::thread::spawn(move || {
                if let Err(e) = me.answer(s) {
                    eprintln!("agos-agent: {e}");
                }
            });
        }
    }
}
