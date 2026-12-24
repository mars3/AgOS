//! Вопрос к ИИ из консоли: `agos-ask Почему небо синее?`. Без вопроса показывает состояние.

use agos_agent::AGENT_SOCKET;
use agos_agent::wire::{State, call};
use std::io::Write;
use std::path::Path;

fn main() {
    let question = std::env::args().skip(1).collect::<Vec<_>>().join(" ");
    let request = if question.is_empty() { "status\n".to_string() } else { format!("ask\n{question}") };
    let shown = call(Path::new(AGENT_SOCKET), &request, |text| {
        print!("{text}");
        let _ = std::io::stdout().flush();
    });
    let code = match shown {
        Ok(State::Ready) if question.is_empty() => {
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
