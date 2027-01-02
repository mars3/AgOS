//! Одна запись на команду `agos` и инструмент MCP (ADR 0059). Из неё собираются справка,
//! разбор слов команды и список инструментов для программ и внешних агентов.
//!
//! Уровень риска здесь не пишется: он только в реестре брокера. Запись ссылается на реестр
//! по имени, и имя, которого там нет, останавливает сборку.

use agos_broker::registry::{self, Need, Tool};
use serde_json::{Value, json};

pub struct Arg {
    pub name: &'static str,
    pub about: &'static str,
    /// Как аргумент показан в справке команды.
    pub sample: &'static str,
}

pub struct Command {
    /// Имя функции для модели и программ.
    pub name: &'static str,
    /// Инструмент в реестре брокера.
    pub tool: &'static str,
    /// Слово команды `agos`: по-русски и по-английски.
    pub words: [&'static str; 2],
    pub arg: Option<Arg>,
    /// Описание для модели.
    pub about: &'static str,
    /// Описание в справке команды.
    pub help: &'static str,
}

const PERCENT: &str = "От 0 до 100, например 60. Сдвиг со знаком: +20 или -20";

pub const COMMANDS: &[Command] = &[
    Command {
        name: "set_volume",
        tool: "audio.volume",
        words: ["громкость", "volume"],
        arg: Some(Arg { name: "percent", about: PERCENT, sample: "40" }),
        about: "Изменить громкость звука",
        help: "громкость; +10 и -10 сдвигают",
    },
    Command {
        name: "set_brightness",
        tool: "display.brightness",
        words: ["яркость", "brightness"],
        arg: Some(Arg { name: "percent", about: PERCENT, sample: "60" }),
        about: "Изменить яркость экрана",
        help: "яркость экрана",
    },
    Command {
        name: "create_note",
        tool: "notes.create",
        words: ["заметка", "note"],
        arg: Some(Arg { name: "text", about: "Полный текст заметки", sample: "ТЕКСТ" }),
        about: "Создать заметку",
        help: "создать заметку",
    },
    Command {
        name: "undo_last_action",
        tool: "journal.undo",
        words: ["отмени", "undo"],
        arg: None,
        about: "Отменить последнее действие ИИ",
        help: "отменить последнее действие ИИ",
    },
    Command {
        name: "system_info",
        tool: "system.info",
        words: ["система", "info"],
        arg: None,
        about: "Показать человеку память, место на диске и заряд батареи",
        help: "память, диск, батарея",
    },
    Command {
        name: "network_status",
        tool: "network.status",
        words: ["сеть", "network"],
        arg: None,
        about: "Показать человеку состояние сети",
        help: "подключение к сети",
    },
    Command {
        name: "read_kernel",
        tool: "kernel.read",
        words: ["ядро", "kernel"],
        arg: Some(Arg { name: "what", about: "info (версия и модули), log СЛОВО (журнал ядра), param ИМЯ (настройка, например vm.swappiness), module ИМЯ или build (как идёт сборка своего ядра)", sample: "info" }),
        about: "Посмотреть ядро Linux этого компьютера",
        help: "ядро: info, log, param, module, build",
    },
    Command {
        name: "change_kernel",
        tool: "kernel.change",
        words: ["ядро-изменить", "kernel-set"],
        arg: Some(Arg { name: "what", about: "set имя=значение, load модуль или unload модуль", sample: "'set имя=1'" }),
        about: "Изменить настройку ядра или загрузить и выгрузить модуль. Держится до выключения",
        help: "настройка и модули ядра",
    },
    Command {
        name: "build_kernel",
        tool: "kernel.build",
        words: ["ядро-собрать", "kernel-build"],
        arg: Some(Arg { name: "step", about: "start (собрать своё ядро из patches и config в /var/agos/kernel), package (пакет для пробной установки), install (поставить во вторую копию на одну загрузку), stop или clean", sample: "start" }),
        about: "Собрать своё ядро Linux. Ставится только во вторую копию системы, на одну пробную загрузку",
        help: "сборка своего ядра",
    },
    Command {
        name: "read_interface",
        tool: "ui.read",
        words: ["интерфейс", "interface"],
        arg: None,
        about: "Узнать, что можно менять в интерфейсе AgOS (цвета, фон, шрифт, раскладка, виджеты) и какой он сейчас. Вызови это перед change_interface",
        help: "что можно менять на экране",
    },
    Command {
        name: "change_interface",
        tool: "ui.look",
        words: ["вид", "look"],
        arg: Some(Arg { name: "changes", about: "Объект JSON только с тем, что меняется, например {\"colors\":{\"accent\":\"синий\"}} или {\"widget\":{\"kind\":\"note\",\"title\":\"Дела\",\"text\":\"позвонить\"}}. Все поля описывает read_interface", sample: "'{JSON}'" }),
        about: "Изменить интерфейс AgOS: цвета, фон, шрифт, раскладку, виджеты на главном экране",
        help: "изменить вид экрана",
    },
];

// Проверка сборкой: у каждой записи есть инструмент в реестре, и это не то, что дано только человеку.
const _: () = {
    let mut i = 0;
    while i < COMMANDS.len() {
        let tool = registry::known(COMMANDS[i].tool);
        assert!(tool.level < 4 && !matches!(tool.need, Need::Human), "это только для человека");
        i += 1;
    }
};

impl Command {
    pub fn registered(&self) -> &'static Tool {
        registry::known(self.tool)
    }

    /// Описание функции в том виде, в каком его ждут модели.
    pub fn function(&self) -> Value {
        let mut properties = serde_json::Map::new();
        if let Some(a) = &self.arg {
            properties.insert(a.name.into(), json!({"type": "string", "description": a.about}));
        }
        let required: Vec<_> = self.arg.iter().map(|a| a.name).collect();
        json!({"type": "function", "function": {"name": self.name, "description": self.about, "parameters": {"type": "object", "properties": properties, "required": required}}})
    }
}

/// Команда по русскому или английскому слову.
pub fn by_word(word: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.words.contains(&word))
}

pub fn by_name(name: &str) -> Option<&'static Command> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// Строки справки `agos` о действиях.
pub fn help() -> String {
    COMMANDS
        .iter()
        .map(|c| {
            let line = match &c.arg {
                Some(a) => format!("agos {} {}", c.words[0], a.sample),
                None => format!("agos {}", c.words[0]),
            };
            format!("{line:<25}{}\n", c.help)
        })
        .collect()
}
