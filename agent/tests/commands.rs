//! У каждой функции, которую видит модель или программа, есть инструмент с уровнем риска (ADR 0059).

use agos_agent::llm::Call;
use agos_agent::{commands, outside, skills};
use agos_broker::registry;
use agos_control::apps::App;
use serde_json::{Map, Value};

/// Аргументы по схеме функции: годятся, чтобы узнать, в какой инструмент она переводится.
fn sample(function: &Value) -> String {
    let mut args = Map::new();
    for (name, schema) in function["parameters"]["properties"].as_object().into_iter().flatten() {
        let value = schema["enum"].get(0).cloned().unwrap_or_else(|| "1".into());
        args.insert(name.clone(), value);
    }
    Value::from(args).to_string()
}

fn tool_of(function: &Value) -> String {
    let name = function["name"].as_str().expect("у функции есть имя");
    let call = Call { name: name.into(), arguments: sample(function), ..Call::default() };
    skills::translate(&call, "").unwrap_or_else(|| panic!("{name} не переводится в инструмент")).0.tool
}

#[test]
fn every_function_has_a_registered_tool() {
    let apps = [App { name: "Файлы".into(), ..App::default() }];
    let own = skills::all(&apps).into_iter().map(|(_, f)| f);
    for f in own.chain(outside::functions()) {
        let tool = tool_of(&f["function"]);
        let entry = registry::find(&tool).unwrap_or_else(|| panic!("{tool} нет в реестре"));
        assert!(entry.level < 4, "{tool}");
    }
}

#[test]
fn a_command_goes_to_the_tool_it_names() {
    for c in commands::COMMANDS {
        assert_eq!(tool_of(&c.function()["function"]), c.tool, "{}", c.name);
    }
}

#[test]
fn words_and_names_do_not_repeat() {
    for c in commands::COMMANDS {
        assert_eq!(commands::by_name(c.name).map(|x| x.tool), Some(c.tool));
        for word in c.words {
            assert_eq!(commands::by_word(word).map(|x| x.name), Some(c.name), "{word}");
            assert!(!["mcp", "агенты", "agents", "спроси", "ask", "help", "помощь"].contains(&word), "{word}");
        }
        assert!(commands::help().contains(c.words[0]));
    }
}
