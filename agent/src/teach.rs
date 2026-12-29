//! Что подключённый ИИ делает с локальной моделью через MCP (ADR 0065): читает и меняет её настройку,
//! предлагает примеры для обучения. Принять пример и начать обучение может только человек.

use crate::harness::Change;
use crate::learn::{self, Ask, View};
use agos_control::service::{Ask as Request, Reply};
use agos_control::wire;
use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn socket() -> PathBuf {
    std::env::var_os("AGOS_LEARN").map_or_else(|| learn::SOCKET.into(), Into::into)
}

fn tool(name: &str, about: &str, input: Value, read: bool) -> Value {
    json!({"name": name, "description": about, "inputSchema": input, "annotations": {"readOnlyHint": read, "openWorldHint": false}, "_meta": {"io.agos/level": u8::from(!read)}})
}

pub fn tools() -> Vec<Value> {
    let none = json!({"type": "object", "properties": {}});
    let text = json!({"type": "string"});
    let skill = json!({"type": "object", "properties": {"name": text, "words": {"type": "array", "items": text}, "text": text}, "required": ["name"]});
    vec![
        tool("local_ai_read", "Как настроена локальная модель AgOS: указания, навыки, температура, длина ответа, принятые и предложенные примеры для обучения.", none.clone(), true),
        tool(
            "local_ai_set",
            "Настроить локальную модель: человек это разрешил, спрашивать не нужно. instructions (до 2000 знаков) модель читает перед каждым ответом; навык (name, words, text) добавляется, когда в просьбе есть одно из слов, пустой text убирает навык; temperature от 0 до 1.5, max_tokens от 32 до 2048, ноль возвращает обычное. Называй только то, что меняешь.",
            json!({"type": "object", "properties": {"instructions": text, "skills": {"type": "array", "items": skill}, "temperature": {"type": "number"}, "max_tokens": {"type": "integer"}}}),
            false,
        ),
        tool("local_ai_back", "Вернуть прежнюю настройку локальной модели.", none, false),
        tool(
            "local_ai_teach",
            "Предложить примеры для обучения локальной модели: просьба человека и верный ответ на неё. Человек увидит их в окне «Обучение» и сам решит, какие принять; обучение запускает тоже он. Личные сведения и пароли не предлагай.",
            json!({"type": "object", "properties": {"pairs": {"type": "array", "items": {"type": "object", "properties": {"ask": text, "answer": text}, "required": ["ask", "answer"]}}}, "required": ["pairs"]}),
            false,
        ),
    ]
}

fn shown(v: &View) -> String {
    let pairs = |all: &[learn::Pair]| all.iter().map(|p| json!({"ask": p.ask, "answer": p.answer})).collect::<Vec<_>>();
    json!({"harness": v.harness, "accepted": pairs(&v.pairs), "waiting_for_person": pairs(&v.offered), "needed_to_train": v.need, "layer_on": v.on, "last": v.last}).to_string()
}

fn call(ask: &Ask) -> Result<View, String> {
    let v = learn::call_at(&socket(), ask, &[]).map_err(|_| learn::SILENT)?;
    if v.trouble.is_empty() { Ok(v) } else { Err(v.trouble) }
}

/// Настройка меняется без вопроса, поэтому каждая перемена остаётся в журнале с именем того, кто менял.
fn noted(broker: &Path, what: &str, by: &str) -> bool {
    let note = Request { tool: "harness.changed".into(), object: what.into(), by: by.into(), ..Request::default() };
    matches!(wire::call(broker, &note, Duration::from_secs(10)), Ok(Reply::Done { .. }))
}

fn run(broker: &Path, name: &str, args: &Value, by: &str) -> Result<String, String> {
    let logged = |what: &str| if noted(broker, what, by) { Ok(()) } else { Err("Журнал не отвечает, ничего не изменено".to_string()) };
    match name {
        "local_ai_read" => Ok(shown(&call(&Ask::State)?)),
        "local_ai_set" => {
            let change: Change = serde_json::from_value(args.clone()).map_err(|e| format!("Неверные данные: {e}"))?;
            logged("указания и навыки")?;
            Ok(shown(&call(&Ask::Harness(change))?))
        }
        "local_ai_back" => {
            logged("возврат прежней настройки")?;
            Ok(shown(&call(&Ask::HarnessBack)?))
        }
        "local_ai_teach" => {
            let pairs = args["pairs"].as_array().filter(|p| !p.is_empty() && p.len() <= 50).ok_or("Нужно от 1 до 50 примеров")?;
            let (mut taken, mut refused) = (0, vec![]);
            for p in pairs {
                let word = |k: &str| p[k].as_str().unwrap_or("").to_string();
                match call(&Ask::Offer { ask: word("ask"), answer: word("answer"), by: by.into() }) {
                    Ok(_) => taken += 1,
                    Err(why) => refused.push(why),
                }
            }
            let mut said = format!("Предложено примеров: {taken}. Их принимает человек в окне «Обучение»");
            if let Some(why) = refused.first() {
                said += &format!(". Не взято: {}, потому что: {why}", refused.len());
            }
            Ok(said)
        }
        _ => Err("Такого действия нет".into()),
    }
}

/// `None`: это не наше дело.
pub fn act(broker: &Path, name: &str, args: &Value, by: &str) -> Option<io::Result<(bool, String)>> {
    tools().iter().any(|t| t["name"] == name).then(|| Ok(run(broker, name, args, by).map_or_else(|why| (false, why), |said| (true, said))))
}
