//! Журнал действий: только дописывается, каждая запись хранит хеш предыдущей.
//!
//! Строка файла это JSON записи, в конце `"hash"` от всего, что перед ним.
//! Изменить, вставить или вынуть запись незаметно нельзя. От root и от стирания
//! последних строк хеши не защищают (docs/threat-model.md).

use crate::{clock, peer, wire};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{BufReader, Result, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// Два таких файла это десятки тысяч действий. Дальше самые старые записи уходят.
const LIMIT: u64 = 8 << 20;
const START: &str = "0000000000000000000000000000000000000000000000000000000000000000";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Undo {
    pub tool: String,
    pub object: String,
}

/// Что присылает брокер. Лишнее поле, например текст письма, отклоняется целиком.
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Record {
    pub actor: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub case: Option<String>,
    pub tool: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub object: String,
    pub level: u8,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub confirmed_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub grant: Option<u64>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub note: String,
    /// Номер записи, о результате которой идёт речь.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub of: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub result: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undo: Option<Undo>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub time: String,
    #[serde(flatten)]
    pub record: Record,
    pub prev_hash: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Append(Record),
    Tail(usize),
    Verify,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Written(u64),
    Entries(Vec<Entry>),
    /// Сколько записей проверено.
    Whole(u64),
    Error(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Last {
    id: u64,
    hash: String,
}

fn hash(text: &str) -> String {
    Sha256::digest(text).iter().map(|b| format!("{b:02x}")).collect()
}

/// Проверяет цепочку. `after` это конец предыдущего файла.
fn check(text: &str, mut after: Option<Last>, mut each: impl FnMut(Entry)) -> std::result::Result<Option<Last>, String> {
    for (n, line) in text.lines().enumerate() {
        let wrong = |what: &str| format!("строка {}: {what}", n + 1);
        let (body, tail) = line.rsplit_once(",\"hash\":\"").ok_or_else(|| wrong("нет хеша"))?;
        let claimed = tail.strip_suffix("\"}").ok_or_else(|| wrong("нет хеша"))?;
        let body = format!("{body}}}");
        if hash(&body) != claimed {
            return Err(wrong("запись изменена"));
        }
        let e: Entry = serde_json::from_str(&body).map_err(|_| wrong("запись не читается"))?;
        let follows = match &after {
            Some(l) => e.id == l.id + 1 && e.prev_hash == l.hash,
            // Начало файла без предыдущего: либо самое первое, либо служба сама его так отметила.
            None => (e.id == 1 && e.prev_hash == START) || (e.id > 1 && matches!(e.record.tool.as_str(), "journal.broken" | "journal.continued")),
        };
        if !follows {
            return Err(wrong("цепочка разорвана"));
        }
        after = Some(Last { id: e.id, hash: claimed.into() });
        each(e);
    }
    Ok(after)
}

pub struct Store {
    dir: PathBuf,
    file: File,
    size: u64,
    limit: u64,
    last: Last,
}

fn read(path: &Path) -> Result<String> {
    match fs::read(path) {
        Ok(b) => Ok(String::from_utf8_lossy(&b).into_owned()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

fn append_to(path: &Path) -> Result<File> {
    OpenOptions::new().create(true).append(true).mode(0o600).open(path)
}

impl Store {
    pub fn open(dir: &Path) -> Result<Store> {
        Store::with_limit(dir, LIMIT)
    }

    fn with_limit(dir: &Path, limit: u64) -> Result<Store> {
        let (current, old) = (dir.join("journal.jsonl"), dir.join("journal.old.jsonl"));
        // Строка без конца не была подтверждена: питание пропало посреди записи.
        let text = fs::read(&current).unwrap_or_default();
        let whole = text.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        if whole < text.len() {
            OpenOptions::new().write(true).open(&current)?.set_len(whole as u64)?;
        }
        let (old_text, text) = (read(&old)?, read(&current)?);
        let state = check(&old_text, None, |_| {}).and_then(|l| check(&text, l, |_| {}));
        let mut broken = None;
        let last = match state {
            Ok(l) => l.unwrap_or(Last { id: 0, hash: START.into() }),
            Err(why) => {
                // Испорченный журнал не стираем и не выдаём за целый: откладываем и начинаем новый.
                let stamp = clock::now();
                let all = old_text + &text;
                for (path, name) in [(&old, "old"), (&current, "last")] {
                    if path.exists() {
                        fs::rename(path, dir.join(format!("broken-{stamp}-{name}.jsonl")))?;
                    }
                }
                broken = Some(why);
                Last { id: all.lines().count() as u64 + 1, hash: hash(&all) }
            }
        };
        let file = append_to(&current)?;
        let size = file.metadata()?.len();
        let mut store = Store { dir: dir.into(), file, size, limit, last };
        if let Some(why) = broken {
            eprintln!("agos-journal: прежний журнал повреждён: {why}");
            store.append(Record { actor: "agos-journal".into(), tool: "journal.broken".into(), note: why, ..Record::default() })?;
        }
        File::open(dir)?.sync_all()?;
        Ok(store)
    }

    /// Возвращается только после записи на диск.
    pub fn append(&mut self, record: Record) -> Result<u64> {
        if self.size >= self.limit {
            fs::rename(self.dir.join("journal.jsonl"), self.dir.join("journal.old.jsonl"))?;
            self.file = append_to(&self.dir.join("journal.jsonl"))?;
            self.size = 0;
            File::open(&self.dir)?.sync_all()?;
            self.write(Record { actor: "agos-journal".into(), tool: "journal.continued".into(), ..Record::default() })?;
        }
        self.write(record)
    }

    fn write(&mut self, record: Record) -> Result<u64> {
        let e = Entry { id: self.last.id + 1, time: clock::iso(clock::now()), record, prev_hash: self.last.hash.clone() };
        let body = serde_json::to_string(&e)?;
        let hash = hash(&body);
        let line = format!("{},\"hash\":\"{hash}\"}}\n", &body[..body.len() - 1]);
        if let Err(e) = self.file.write_all(line.as_bytes()).and_then(|()| self.file.sync_data()) {
            // Кусок строки испортил бы следующую запись.
            self.file.set_len(self.size)?;
            return Err(e);
        }
        self.size += line.len() as u64;
        self.last = Last { id: e.id, hash };
        Ok(e.id)
    }

    fn walk(&self, mut each: impl FnMut(Entry)) -> std::result::Result<(), String> {
        let text = |name| read(&self.dir.join(name)).map_err(|e| e.to_string());
        let end = check(&text("journal.old.jsonl")?, None, &mut each)?;
        let end = check(&text("journal.jsonl")?, end, &mut each)?;
        // Служба помнит последнюю запись: стереть конец на ходу тоже не выйдет.
        if end.unwrap_or(Last { id: 0, hash: START.into() }) != self.last {
            return Err("последние записи пропали".into());
        }
        Ok(())
    }

    pub fn tail(&self, n: usize) -> std::result::Result<Vec<Entry>, String> {
        let mut all = vec![];
        self.walk(|e| all.push(e))?;
        Ok(all.split_off(all.len().saturating_sub(n)))
    }

    pub fn verify(&self) -> std::result::Result<u64, String> {
        let mut n = 0;
        self.walk(|_| n += 1)?;
        Ok(n)
    }
}

/// Пишет только брокер, читать могут ещё человек и root.
pub fn serve(listener: &UnixListener, store: Store, writer: u32, reader: u32) {
    let store = Mutex::new(store);
    std::thread::scope(|scope| {
        for s in listener.incoming().flatten() {
            let Ok(uid) = peer::uid_of(&s) else { continue };
            if ![writer, reader, 0].contains(&uid) {
                continue;
            }
            let store = &store;
            scope.spawn(move || {
                if let Err(e) = answer(&s, store, uid == writer) {
                    eprintln!("agos-journal: {e}");
                }
            });
        }
    });
}

fn answer(s: &UnixStream, store: &Mutex<Store>, writer: bool) -> Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let ask = wire::receive(&mut BufReader::new(s))?;
    let mut store = store.lock().unwrap_or_else(|e| e.into_inner());
    let reply = match ask {
        Ask::Append(_) if !writer => Reply::Error("Писать в журнал может только служба прав".into()),
        Ask::Append(r) => store.append(r).map_or_else(|e| Reply::Error(e.to_string()), Reply::Written),
        Ask::Tail(n) => store.tail(n.min(200)).map_or_else(Reply::Error, Reply::Entries),
        Ask::Verify => store.verify().map_or_else(Reply::Error, Reply::Whole),
    };
    drop(store);
    wire::send(s, &reply)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agos-journal-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        d
    }
    fn rec(object: &str) -> Record {
        Record { actor: "agos-agent".into(), tool: "audio.volume".into(), object: object.into(), level: 1, decision: Some("allowed".into()), ..Record::default() }
    }
    fn filled(name: &str) -> (PathBuf, Store) {
        let d = dir(name);
        let mut s = Store::open(&d).unwrap();
        for (i, o) in ["40", "\",\"hash\":\"x\"}", "80"].iter().enumerate() {
            assert_eq!(s.append(rec(o)).unwrap(), i as u64 + 1);
        }
        (d, s)
    }

    #[test]
    fn survives_restart() {
        let (d, s) = filled("restart");
        assert_eq!(s.verify(), Ok(3));
        drop(s);
        let mut s = Store::open(&d).unwrap();
        assert_eq!(s.append(rec("90")).unwrap(), 4);
        assert_eq!(s.verify(), Ok(4));
        let last = s.tail(2).unwrap();
        assert_eq!(last.iter().map(|e| e.record.object.as_str()).collect::<Vec<_>>(), ["80", "90"]);
    }

    #[test]
    fn every_kind_of_tampering_is_seen() {
        let edit = |name: &str, f: &dyn Fn(String) -> String| {
            let (d, s) = filled(name);
            let path = d.join("journal.jsonl");
            fs::write(&path, f(fs::read_to_string(&path).unwrap())).unwrap();
            assert!(s.verify().is_err(), "{name}");
        };
        edit("changed", &|t| t.replace("\"80\"", "\"81\""));
        edit("removed", &|t| t.lines().enumerate().filter(|(i, _)| *i != 1).map(|(_, l)| format!("{l}\n")).collect());
        edit("first", &|t| t.lines().skip(1).map(|l| format!("{l}\n")).collect());
        edit("cut", &|t| t.lines().take(2).map(|l| format!("{l}\n")).collect());
        edit("empty", &|_| String::new());
        edit("swapped", &|t| t.lines().rev().map(|l| format!("{l}\n")).collect());
    }

    #[test]
    fn broken_journal_is_kept_and_named() {
        let (d, s) = filled("broken");
        drop(s);
        let path = d.join("journal.jsonl");
        fs::write(&path, fs::read_to_string(&path).unwrap().replace("\"80\"", "\"81\"")).unwrap();
        let mut s = Store::open(&d).unwrap();
        assert_eq!(s.tail(9).unwrap()[0].record.tool, "journal.broken");
        assert!(s.append(rec("1")).unwrap() > 4);
        assert_eq!(s.verify(), Ok(2));
        assert!(fs::read_dir(&d).unwrap().any(|f| f.unwrap().file_name().to_string_lossy().starts_with("broken-")));
        drop(s);
        assert_eq!(Store::open(&d).unwrap().verify(), Ok(2));
    }

    #[test]
    fn half_written_line_is_dropped() {
        let (d, s) = filled("torn");
        drop(s);
        append_to(&d.join("journal.jsonl")).unwrap().write_all("{\"id\":4,\"ti".as_bytes()).unwrap();
        let mut s = Store::open(&d).unwrap();
        assert_eq!((s.verify(), s.append(rec("5")).unwrap(), s.verify()), (Ok(3), 4, Ok(4)));
    }

    #[test]
    fn size_is_limited_and_the_chain_goes_on() {
        let d = dir("limit");
        let mut s = Store::with_limit(&d, 1000).unwrap();
        let ids: Vec<_> = (0..40).map(|_| s.append(rec("5")).unwrap()).collect();
        assert!(fs::read_dir(&d).unwrap().map(|f| f.unwrap().metadata().unwrap().len()).sum::<u64>() < 3000);
        assert!(s.verify().unwrap() < 12);
        drop(s);
        assert_eq!(Store::with_limit(&d, 1000).unwrap().tail(1).unwrap()[0].id, ids[39]);
    }

    /// Поля для секрета в записи нет, и подсунуть его нельзя.
    #[test]
    fn there_is_no_place_for_a_secret() {
        for field in ["text", "password", "key", "reason"] {
            let line = format!(r#"{{"append":{{"actor":"a","tool":"t","{field}":"s"}}}}"#);
            assert!(serde_json::from_str::<Ask>(&line).is_err(), "{field}");
        }
    }
}
