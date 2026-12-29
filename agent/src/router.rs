//! Средняя ступень между правилами и полным разговором (ADR 0047).
//!
//! 1. `instant`: понятная команда выполняется без модели.
//! 2. Здесь: короткая просьба без единого знакомого слова («глаза режет») идёт модели с малым
//!    набором функций уровня 0 и 1. Вызов принимается, только если модель в нём уверена.
//! 3. Всё остальное, включая любое сомнение, идёт обычным путём, как раньше.
//!
//! Идея из голосового помощника Omi в Omarchy. Уверенность считается по вероятностям токенов.

use crate::llm::{self, Call};
use crate::skills;
use agos_control::apps::App;
use serde_json::{Value, json};
use std::io;
use std::path::Path;

/// Только то, что свой ИИ и так делает без вопроса и что легко вернуть.
const SMALL: [&str; 7] = ["set_volume", "set_brightness", "set_alarm", "set_timer", "open_app", "system_info", "network_status"];

/// Ниже этой вероятности самого сомнительного слова вызов не выполняется.
const SURE: f64 = 0.5;

const RULE: &str = "Если человеку нужно одно из действий функций, вызови её. Если он о чём-то спрашивает, рассказывает или просит другое, ответь одним словом: дальше";

/// Стоит ли спрашивать: коротко, не вопрос и не текст для обработки.
pub fn worth(question: &str) -> bool {
    let words = question.split_whitespace().count();
    (2..=10).contains(&words) && !question.contains(['?', ':', '«', '"', '\n'])
}

pub fn tools(apps: &[App]) -> Vec<Value> {
    skills::named(&SMALL.map(String::from), apps)
}

/// Вызов и уверенность в нём из ответа llama-server. `None`: вызова нет.
fn read(said: &Value) -> Option<(Call, f64)> {
    let choice = &said["choices"][0];
    let f = &choice["message"]["tool_calls"][0]["function"];
    let name = f["name"].as_str().filter(|n| SMALL.contains(n))?;
    let arguments = f["arguments"].as_str()?.to_string();
    // Сервер не прислал вероятностей: значит, и уверенности нет.
    let tokens = choice["logprobs"]["content"].as_array()?;
    let low = tokens.iter().filter_map(|t| t["logprob"].as_f64()).fold(f64::INFINITY, f64::min);
    let sure = if low.is_finite() { low.exp() } else { 0.0 };
    Some((Call { name: name.into(), arguments, ..Call::default() }, sure))
}

/// Что делать по просьбе, если модель уверена. В журнале службы остаётся, каким путём пошла просьба.
pub fn route(socket: &Path, question: &str, apps: &[App]) -> io::Result<Option<Call>> {
    let body = json!({
        "messages": [{"role": "system", "content": RULE}, {"role": "user", "content": question}],
        "tools": tools(apps),
        "max_tokens": 64,
        "temperature": llm::temperature(),
        "logprobs": true,
        "chat_template_kwargs": {"enable_thinking": false},
    });
    let found = llm::once(socket, &body)?;
    let Some((call, sure)) = read(&found) else {
        eprintln!("agos-agent: ступень 2: без вызова, дальше");
        return Ok(None);
    };
    let taken = sure >= SURE;
    eprintln!("agos-agent: ступень 2: {} уверенность {sure:.2}, {}", call.name, if taken { "выполняю" } else { "дальше" });
    Ok(taken.then_some(call))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(name: &str, logprobs: Value) -> Value {
        json!({"choices": [{"message": {"tool_calls": [{"function": {"name": name, "arguments": "{}"}}]}, "logprobs": logprobs}]})
    }

    #[test]
    fn only_a_sure_small_call_is_read() {
        let p = json!({"content": [{"logprob": -0.01}, {"logprob": -1.2}]});
        let (call, sure) = read(&said("set_brightness", p.clone())).unwrap();
        assert_eq!(call.name, "set_brightness");
        assert!((sure - (-1.2f64).exp()).abs() < 1e-9);
        assert!(read(&said("run_command", p)).is_none(), "чужая функция");
        assert!(read(&said("set_volume", Value::Null)).is_none(), "без вероятностей");
        assert!(read(&json!({"choices": [{"message": {"content": "дальше"}}]})).is_none());
    }

    #[test]
    fn only_short_orders_go_to_the_small_step() {
        assert!(worth("что-то глаза режет от экрана"));
        for no in ["привет", "почему небо синее?", "переведи: добрый день", "расскажи мне пожалуйста очень подробно о том как устроены звёзды в нашей галактике"] {
            assert!(!worth(no), "{no}");
        }
    }

    #[test]
    fn the_small_set_is_known_and_low_risk() {
        let apps = vec![App { id: "files".into(), name: "Файлы".into(), ..App::default() }];
        let have: Vec<String> = tools(&apps).iter().map(|f| skills::name(f).to_string()).collect();
        assert_eq!(have.len(), SMALL.len(), "{have:?}");
    }
}
