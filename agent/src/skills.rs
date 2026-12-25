//! О чём модель может попросить и как просьба доходит до брокера.
//!
//! Имена функций здесь для модели, имена инструментов для брокера. Проверяет просьбу
//! брокер, поэтому этот файл не защита, а перевод.

use crate::llm::Call;
use crate::peer;
use agos_control::service::{Ask, Reply};
use agos_control::wire;
use serde_json::{Value, json};
use std::io::{self, BufReader, ErrorKind, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

/// Как часто проверяем, что человек ещё ждёт ответа.
const TICK: Duration = Duration::from_millis(300);

///
/// Маленькая модель со списком функций перед глазами хуже отвечает на обычные вопросы: отказывается
/// переводить и сокращать. Поэтому список идёт, только если о деле напоминает слово в вопросе.
/// Слово ничего не разрешает: вызывает функцию модель, а решает служба прав.
pub fn functions(question: &str) -> Vec<Value> {
    if !wanted(question) {
        return vec![];
    }
    let f = |name: &str, about: &str, args: Value| {
        let required: Vec<_> = args.as_object().into_iter().flat_map(|a| a.keys().cloned()).collect();
        json!({"type": "function", "function": {"name": name, "description": about, "parameters": {"type": "object", "properties": args, "required": required}}})
    };
    let percent = |of: &str| json!({"percent": {"type": "string", "description": format!("{of} от 0 до 100, например 60. Сдвиг пиши со знаком: громче или ярче +20, тише или темнее -20")}});
    vec![
        f("set_volume", "Изменить громкость звука: громче, тише, потише, погромче, выключить звук", percent("Громкость")),
        f("set_brightness", "Изменить яркость экрана: ярче, темнее", percent("Яркость")),
        f("create_note", "Создать заметку, записать текст для человека", json!({"text": {"type": "string", "description": "Полный текст заметки"}})),
        f("undo_last_action", "Отменить последнее действие, вернуть как было", json!({})),
        f("system_info", "Узнать оперативную память, место на диске, заряд батареи и время работы", json!({})),
        f("network_status", "Узнать, есть ли подключение к сети и к какой", json!({})),
        f("read_journal", "Узнать, что ты делал на этом компьютере: список твоих действий за сегодня и раньше", json!({})),
    ]
}

/// Начала слов, с которыми просят о том, что ИИ умеет.
#[rustfmt::skip]
const STEMS: &[&str] = &[
    "громк", "громч", "погромч", "тиш", "тих", "потиш", "звук", "приглуш", "volume", "sound", "loud", "quiet", "mute",
    "ярк", "ярч", "поярч", "темн", "потемн", "светл", "посветл", "экран", "подсвет", "bright", "dim", "screen",
    "заметк", "запиш", "запис", "запомни", "note",
    "отмен", "верни", "верну", "обратно", "undo", "revert",
    "памят", "диск", "мест", "батаре", "заряд", "memory", "disk", "storage", "battery",
    "сеть", "сети", "интернет", "wifi", "wi", "вайфай", "подключ", "network", "internet",
    "журнал", "journal",
];

fn wanted(question: &str) -> bool {
    let question = question.to_lowercase().replace('ё', "е");
    let words: Vec<&str> = question.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let about = |stems: &[&str]| words.iter().any(|w| stems.iter().any(|s| w.starts_with(s)));
    // «Что ты делал?» это вопрос к журналу, «кто сделал самолёт?» нет.
    let you = words.iter().any(|w| ["ты", "ии", "you"].contains(w));
    about(STEMS) || you && about(&["делал", "сделал", "менял", "поменял", "изменил", "did", "done", "changed"])
}

/// Просьба для брокера и признак, что это только чтение.
pub fn translate(call: &Call, question: &str) -> Option<(Ask, bool)> {
    let args: Value = if call.arguments.trim().is_empty() { json!({}) } else { serde_json::from_str(&call.arguments).ok()? };
    let arg = |name: &str| match args.get(name)? {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    };
    let (tool, object, text, read) = match call.name.as_str() {
        "set_volume" => ("audio.volume", arg("percent")?, String::new(), false),
        "set_brightness" => ("display.brightness", arg("percent")?, String::new(), false),
        "create_note" => ("notes.create", String::new(), arg("text")?, false),
        "undo_last_action" => ("journal.undo", String::new(), String::new(), false),
        "system_info" => ("system.info", String::new(), String::new(), true),
        "network_status" => ("network.status", String::new(), String::new(), true),
        "read_journal" => ("journal.read", String::new(), String::new(), true),
        _ => return None,
    };
    Some((Ask { tool: tool.into(), object, text, reason: words(question), ..Ask::default() }, read))
}

/// Просьба человека одной короткой строкой: её увидят на экране подтверждения.
fn words(question: &str) -> String {
    let visible = |c: &char| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let line = question.split_whitespace().collect::<Vec<_>>().join(" ").chars().filter(visible).collect::<String>();
    if line.chars().count() <= 160 { line } else { line.chars().take(159).chain(['…']).collect() }
}

pub enum End {
    /// Готовая строка для человека.
    Said(String),
    /// Сведения для модели.
    Read(String),
}

/// Соединение, которое читается, только пока человек не закрыл ответ.
struct WhileOpen<'a> {
    from: &'a UnixStream,
    human: &'a UnixStream,
}

impl Read for WhileOpen<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match self.from.read(buf) {
                Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                    if peer::gone(self.human) {
                        return Err(ErrorKind::BrokenPipe.into());
                    }
                }
                r => return r,
            }
        }
    }
}

pub fn ask(broker: &Path, call: &Call, question: &str, human: &mut UnixStream) -> io::Result<End> {
    let Some((request, read)) = translate(call, question) else {
        return Ok(End::Said("ИИ попросил о том, чего AgOS не понимает. Ничего не сделано".into()));
    };
    self::request(broker, &request, read, human)
}

/// Готовая просьба: брокер решает, человек видит, чего ждут.
pub fn request(broker: &Path, request: &Ask, read: bool, human: &mut UnixStream) -> io::Result<End> {
    let talk = UnixStream::connect(broker).and_then(|s| {
        s.set_read_timeout(Some(TICK))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        wire::send(&s, request).map(|()| s)
    });
    let Ok(s) = talk else { return Ok(End::Said("Служба прав не отвечает. Ничего не сделано".into())) };
    let watcher = human.try_clone()?;
    let mut lines = BufReader::new(WhileOpen { from: &s, human: &watcher });
    loop {
        return Ok(match wire::receive(&mut lines) {
            Ok(Reply::Waiting { what, details }) => {
                let about = if details.is_empty() { what } else { details };
                writeln!(human, "{about}. Жду вашего ответа")?;
                continue;
            }
            // Свои дела модель пересказывает неверно («сегодня ничего не делал»), журнал человек видит как есть.
            Ok(Reply::Done { said, .. }) if request.tool == "journal.read" => End::Said(said),
            Ok(Reply::Done { said, .. }) if read => End::Read(said),
            Ok(Reply::Done { said, undoable }) => End::Said(format!("Готово. {said}{}", if undoable { ". Вернуть: «отмени последнее»" } else { "" })),
            Ok(Reply::Denied(why)) => End::Said(format!("Не сделано. {why}")),
            Ok(Reply::Failed(why)) => End::Said(format!("Не получилось. {why}")),
            Err(e) if e.kind() == ErrorKind::BrokenPipe => return Err(e),
            // Брокер упал посреди дела. Чем кончилось, знает только журнал.
            Err(_) => End::Said("Служба прав прервалась. Что успело произойти, видно в журнале: agos-log".into()),
        });
    }
}
