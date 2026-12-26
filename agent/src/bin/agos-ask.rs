//! Вопрос к ИИ из консоли: `agos-ask Почему небо синее?`. Без вопроса показывает состояние.
//! `agos-ask --find вопрос` ищет в интернете, `agos-ask --set` показывает настройки,
//! `agos-ask --set web=0` меняет, `agos-ask --in agos-browser вопрос` спрашивает как из этого окна.

use agos_agent::AGENT_SOCKET;
use agos_agent::wire::{State, call};
use std::io::Write;
use std::path::Path;

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let (verb, rest) = match words.first().map(String::as_str) {
        None => ("status", &words[..]),
        Some("--find") => ("find", &words[1..]),
        Some("--in") if words.len() > 2 => ("ask", &words[2..]),
        Some("--set") if words.len() == 1 => ("settings", &words[1..]),
        Some("--set") => ("set", &words[1..]),
        Some(_) => ("ask", &words[..]),
    };
    let request = match words.first() {
        Some(first) if first == "--in" && words.len() > 2 => format!("{verb} {}\n{}", words[1], rest.join(" ")),
        _ => format!("{verb}\n{}", rest.join(" ")),
    };
    let shown = call(Path::new(AGENT_SOCKET), &request, |text| {
        print!("{text}");
        std::io::stdout().flush().is_ok()
    });
    let code = match shown {
        Ok(State::Ready) if verb == "status" => {
            println!("ready");
            0
        }
        Ok(State::Ready) => {
            println!();
            0
        }
        Ok(state) => {
            println!("{}", state.word());
            1
        }
        Err(e) => {
            eprintln!("agos-ask: {e}");
            1
        }
    };
    std::process::exit(code);
}
