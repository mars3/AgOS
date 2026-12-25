//! Команда `agos`: действия системы, вопрос внешнему агенту и мост MCP для программ человека.
//!
//! Действия идут той же дорогой, что у программ через MCP: своих прав у команды нет.

use agos_agent::rules;
use agos_agent::outside::{Ask, FAILED, LOCAL, LOCAL_END};
use agos_agent::wire::{State, call};
use agos_agent::{MCP_SOCKET, OUTSIDE_SOCKET};
use agos_cloud::MANAGE_SOCKET;
use agos_cloud::wire::{self as cloud, Agent};
use serde_json::{Value, json};
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

const HELP: &str = "\
agos громкость 40        громкость; +10 и -10 сдвигают
agos яркость 60          яркость экрана
agos заметка ТЕКСТ       создать заметку
agos отмени              отменить последнее действие ИИ
agos система             память, диск, батарея
agos сеть                подключение к сети
agos агенты              подключённые внешние ИИ
agos спроси [-a ИМЯ] ВОПРОС   без имени отвечает главный агент
agos mcp                 сервер MCP через stdin и stdout, для программ с поддержкой MCP

Те же команды по-английски: volume, brightness, note, undo, info, network, agents, ask.
Изменения по этим командам AgOS сначала показывает на экране и ждёт вашего «да».
Подключённый агент мелкое делает сам, если вы не запретили это в «Агентах».";

/// Слово команды, имя инструмента и его аргумент.
fn tool(word: &str) -> Option<(&'static str, Option<&'static str>)> {
    Some(match word {
        "громкость" | "volume" => ("set_volume", Some("percent")),
        "яркость" | "brightness" => ("set_brightness", Some("percent")),
        "заметка" | "note" => ("create_note", Some("text")),
        "отмени" | "undo" => ("undo_last_action", None),
        "система" | "info" => ("system_info", None),
        "сеть" | "network" => ("network_status", None),
        _ => return None,
    })
}

fn act(name: &str, args: Value) -> io::Result<(bool, String)> {
    let mut s = UnixStream::connect(MCP_SOCKET)?;
    let meta = json!({"io.modelcontextprotocol/protocolVersion": "2026-07-28", "io.modelcontextprotocol/clientCapabilities": {}, "io.modelcontextprotocol/clientInfo": {"name": "команда agos", "version": env!("CARGO_PKG_VERSION")}});
    writeln!(s, "{}", json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args, "_meta": meta}}))?;
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    let said: Value = serde_json::from_str(&line)?;
    let result = &said["result"];
    Ok((result["isError"] == false, result["content"][0]["text"].as_str().unwrap_or("Служба ответила непонятно").trim_end().into()))
}

fn agents() -> io::Result<Vec<Agent>> {
    match agos_control::wire::call(Path::new(MANAGE_SOCKET), &cloud::Ask::Agents, Duration::from_secs(10))? {
        cloud::Reply::Agents(all) => Ok(all),
        _ => Err(io::Error::other("служба внешних ИИ ответила непонятно")),
    }
}

fn ask(mut words: &[String]) -> io::Result<(bool, String)> {
    let mut wanted = None;
    if let [flag, name, rest @ ..] = words
        && flag == "-a"
    {
        (wanted, words) = (Some(name.to_lowercase()), rest);
    }
    let all = agents()?;
    let names = all.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ");
    let main = rules::main_agent();
    let agent = match (&wanted, all.as_slice()) {
        (_, []) => return Ok((false, "Внешние ИИ не подключены. Подключить: программа «Агенты»".into())),
        (None, [one]) => one,
        (None, all) if all.iter().any(|a| Some(&a.id) == main.as_ref()) => all.iter().find(|a| Some(&a.id) == main.as_ref()).expect("только что нашли"),
        (None, _) => return Ok((false, format!("Кого спросить? agos спроси -a ИМЯ ВОПРОС. Подключены: {names}"))),
        (Some(w), all) => match all.iter().find(|a| a.name.to_lowercase() == *w) {
            Some(a) => a,
            None => return Ok((false, format!("Такого агента нет. Подключены: {names}"))),
        },
    };
    let question = words.join(" ");
    if question.trim().is_empty() {
        return Ok((false, "Вопрос пустой".into()));
    }
    let request = serde_json::to_string(&Ask { agent: agent.id.clone(), question, act: true, trusted: rules::trusted(), rules: rules::rules(), skills: rules::skills(), ..Ask::default() })?;
    let mut good = true;
    let state = call(Path::new(OUTSIDE_SOCKET), &format!("ask\n{request}"), |text| {
        good &= !text.contains(FAILED);
        print!("{}", text.replace(FAILED, "\nНе получилось. ").replace([LOCAL, LOCAL_END], ""));
        io::stdout().flush().is_ok()
    })?;
    Ok((good && state == State::Ready, if state == State::Ready { String::new() } else { "Вопрос не принят: он слишком длинный или служба занята".into() }))
}

/// Мост для программ, которые запускают сервер MCP сами.
fn bridge() -> io::Result<()> {
    let s = UnixStream::connect(MCP_SOCKET)?;
    let mut to = s.try_clone()?;
    std::thread::spawn(move || {
        let _ = io::copy(&mut io::stdin().lock(), &mut to);
        let _ = to.shutdown(Shutdown::Write);
    });
    let mut out = io::stdout().lock();
    for line in BufReader::new(s).lines() {
        writeln!(out, "{}", line?)?;
        out.flush()?;
    }
    Ok(())
}

fn run(words: &[String]) -> io::Result<(bool, String)> {
    let Some((word, rest)) = words.split_first() else { return Ok((true, HELP.into())) };
    match word.as_str() {
        "mcp" => bridge().map(|()| (true, String::new())),
        "агенты" | "agents" => Ok((true, match agents()? {
            all if all.is_empty() => "Внешние ИИ не подключены".into(),
            all => all.iter().map(|a| format!("{}  {}", a.name, a.model)).collect::<Vec<_>>().join("\n"),
        })),
        "спроси" | "ask" => ask(rest),
        "help" | "-h" | "--help" | "помощь" => Ok((true, HELP.into())),
        word => match tool(word) {
            Some((name, None)) if rest.is_empty() => act(name, json!({})),
            Some((name, Some(arg))) if !rest.is_empty() => act(name, json!({arg: rest.join(" ")})),
            _ => Ok((false, HELP.into())),
        },
    }
}

fn main() {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let good = match run(&words) {
        Ok((good, said)) => {
            if good { println!("{said}") } else { eprintln!("{said}") }
            good
        }
        Err(e) => {
            eprintln!("agos: служба не отвечает: {e}");
            false
        }
    };
    std::process::exit(i32::from(!good));
}
