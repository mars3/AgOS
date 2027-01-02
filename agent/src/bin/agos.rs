//! Команда `agos`: действия системы, вопрос внешнему агенту и мост MCP для программ человека.
//!
//! Действия идут той же дорогой, что у программ через MCP: своих прав у команды нет.

use agos_agent::{commands, rules};
use agos_agent::learn::{self, Ask as Study, View};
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

const REST: &str = "\
agos агенты              подключённые внешние ИИ
agos спроси [-a ИМЯ] ВОПРОС   без имени отвечает главный агент
agos учёба               чему учится локальная модель и что с этим можно сделать
agos sudo КОМАНДА        команда от root, с записью в журнал
agos локальная ВОПРОС    спросить локальную модель
agos mcp                 сервер MCP через stdin и stdout, для программ с поддержкой MCP
";

const AFTER: &str = "\
Изменения по этим командам AgOS сначала показывает на экране и ждёт вашего «да».
Подключённый агент мелкое делает сам, если вы не запретили это в «Агентах».";

fn usage() -> String {
    let english: Vec<&str> = commands::COMMANDS.iter().map(|c| c.words[1]).chain(["agents", "ask", "learn"]).collect();
    format!("{}{REST}\nТе же команды по-английски: {}.\n{AFTER}", commands::help(), english.join(", "))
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

const STUDY: &str = "\
agos учёба список                      пары, на которых модель будет учиться
agos учёба добавь \"просьба\" \"ответ\"  дописать свою пару
agos учёба убери НОМЕР                 убрать пару из списка
agos учёба прими НОМЕР|все             принять пару, которую предложил подключённый ИИ
agos учёба собери                      сложить примеры и программу обучения в папку «Обучение»
agos учёба обучи                       обучить здесь, на этом компьютере
agos учёба принеси [ФАЙЛ]              проверить обученный слой и включить, если стало лучше
agos учёба включи, выключи, назад      приложить слой, убрать, вернуть предыдущий
agos учёба сотри                       стереть всё выученное";

/// Обучение идёт прямо в этом терминале, поэтому вывод не перехватываем.
fn train() -> (bool, String) {
    match std::process::Command::new("/usr/libexec/agos-train").status() {
        Ok(s) if s.success() => (true, String::new()),
        Ok(_) => (false, "Обучение не закончено".into()),
        Err(e) => (false, format!("Не запустилось: {e}")),
    }
}

/// Обучение локальной модели (ADR 0043). Начинает его только человек.
fn study(words: &[String]) -> (bool, String) {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let tell = |v: View, good: &str| if v.trouble.is_empty() { (true, good.to_string()) } else { (false, v.trouble) };
    let ask = |a: Study, good: &str| learn::call(&a, &[]).map_or_else(|_| (false, learn::SILENT.into()), |v| tell(v, good));
    match words[..] {
        [] => learn::call(&Study::State, &[]).map_or_else(|_| (false, learn::SILENT.into()), |v| {
            let layer = match (v.exam, v.learned_at > 0, v.on) {
                (true, ..) => "Слой проверяется".into(),
                (_, false, _) => "Модель работает без слоя".into(),
                (_, _, on) => format!("Слой {}, примеров в нём: {}", if on { "включён" } else { "выключен" }, v.lessons),
            };
            let last = if v.last.is_empty() { String::new() } else { format!("{}\n", v.last) };
            (true, format!("{layer}\n{last}Верных пар {}, для обучения нужно {}\n\n{STUDY}", v.pairs.len(), v.need))
        }),
        ["список"] => learn::call(&Study::State, &[]).map_or_else(|_| (false, learn::SILENT.into()), |v| {
            let line = |p: &learn::Pair| format!("{}{}\n  просьба: {}\n  ответ:   {}", p.id, if p.check { "  только для проверки" } else { "" }, p.ask, p.answer.replace('\n', "\n           "));
            let mut all = if v.pairs.is_empty() { "Верных пар пока нет. Скажите ИИ «верно» после хорошего ответа или добавьте пару сами".into() } else { v.pairs.iter().map(line).collect::<Vec<_>>().join("\n") };
            if !v.offered.is_empty() {
                let waiting = |p: &learn::Pair| format!("{}  предложил {}\n  просьба: {}\n  ответ:   {}", p.id, p.by, p.ask, p.answer.replace('\n', "\n           "));
                all += &format!("\n\nЖдут вашего решения (agos учёба прими НОМЕР):\n{}", v.offered.iter().map(waiting).collect::<Vec<_>>().join("\n"));
            }
            (true, all)
        }),
        ["добавь", ask_, answer] => ask(Study::Add { ask: ask_.into(), answer: answer.into() }, "Пара добавлена"),
        ["убери", id] => match id.parse() {
            Ok(id) => ask(Study::Skip(id), "Пара убрана"),
            Err(_) => (false, "Нужен номер из списка".into()),
        },
        ["прими", "все"] => ask(Study::Accept(0), "Приняты все предложенные пары"),
        ["прими", id] => match id.parse() {
            Ok(id) => ask(Study::Accept(id), "Пара принята"),
            Err(_) => (false, "Нужен номер из списка".into()),
        },
        ["обучи"] => train(),
        ["собери"] => learn::pack(&learn::folder()).map_or_else(|e| (false, e), |v| tell(v, learn::PACKED)),
        ["принеси"] => learn::bring(&learn::folder().join("layer.gguf")).map_or_else(|e| (false, e), |v| tell(v, "Слой проверяется. Это несколько минут, итог покажет agos учёба")),
        ["принеси", file] => learn::bring(Path::new(file)).map_or_else(|e| (false, e), |v| tell(v, "Слой проверяется. Это несколько минут, итог покажет agos учёба")),
        ["включи"] => ask(Study::On(true), "Слой включён"),
        ["выключи"] => ask(Study::On(false), "Слой выключен, работает прежняя модель"),
        ["назад"] => ask(Study::Back, "Включён предыдущий слой"),
        ["сотри"] => ask(Study::Reset, "Всё выученное стёрто"),
        _ => (false, STUDY.into()),
    }
}

fn run(words: &[String]) -> io::Result<(bool, String)> {
    let Some((word, rest)) = words.split_first() else { return Ok((true, usage())) };
    match word.as_str() {
        "mcp" => bridge().map(|()| (true, String::new())),
        "агенты" | "agents" => Ok((true, match agents()? {
            all if all.is_empty() => "Внешние ИИ не подключены".into(),
            all => all.iter().map(|a| format!("{}  {}", a.name, a.model)).collect::<Vec<_>>().join("\n"),
        })),
        "спроси" | "ask" => ask(rest),
        // Слова команды склеиваются пробелами: сложную команду берут в кавычки целиком.
        "sudo" if !rest.is_empty() => act("system_command", json!({"command": rest.join(" ")})),
        "локальная" | "local" if !rest.is_empty() => act("ask_local", json!({"question": rest.join(" ")})),
        "учёба" | "учеба" | "learn" => Ok(study(rest)),
        "help" | "-h" | "--help" | "помощь" => Ok((true, usage())),
        word => match commands::by_word(word).map(|c| (c.name, c.arg.as_ref())) {
            Some((name, None)) if rest.is_empty() => act(name, json!({})),
            Some((name, Some(arg))) if !rest.is_empty() => act(name, json!({arg.name: rest.join(" ")})),
            _ => Ok((false, usage())),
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
