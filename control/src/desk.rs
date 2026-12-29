//! Связь с экраном человека. Программы открывает и окна переключает `agos-shell assist`
//! в сеансе `agos`: у инструментов нет ни экрана, ни прав человека.
//!
//! Экран подключается сам и ждёт. Просьба и ответ это по одной строке, части разделены табуляцией:
//! `open agos-browser [адрес]`, `close app_id`, `show home|next`, `active`, `ring время now|late карта текст`.
//! Внутри открытого приложения: `find название` и `field название` отвечают номером, `press номер` и
//! `write номер текст` действуют только по нему, `focus номер` ставит курсор, `look` перечисляет кнопки, `mark` запоминает
//! курсор перед Ctrl+F, `seek текст` пишет в открывшуюся строку поиска. `site` называет сайт, открытый в браузере.
//! `look_now` отдаёт вид экрана JSON-строкой, `restyle заплатка` меняет его, `unstyle` возвращает прежний (ADR 0064).
//! Ответ начинается с `ok` или `no`.

use crate::peer;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Mutex;
use std::time::Duration;

#[derive(Default)]
pub struct Desk(Mutex<Option<UnixStream>>);

/// Табуляция и перевод строки служебные, внутри слов их быть не должно.
fn word(s: &str) -> String {
    s.chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

impl Desk {
    pub fn call(&self, parts: &[&str]) -> Result<String, String> {
        let mut link = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let mut s = link.take().filter(|s| !peer::gone(s)).ok_or("Экран ещё не готов")?;
        let line = parts.iter().map(|p| word(p)).collect::<Vec<_>>().join("\t") + "\n";
        let mut talk = || -> std::io::Result<String> {
            s.write_all(line.as_bytes())?;
            let mut said = String::new();
            BufReader::new((&s).take(64 * 1024)).read_line(&mut said)?;
            Ok(said)
        };
        let said = talk().ok().filter(|s| s.ends_with('\n')).ok_or("Экран не ответил")?;
        // Сбойное соединение не возвращается: экран подключится заново.
        *link = Some(s);
        match said.trim_end_matches('\n').split_once('\t').unwrap_or((said.trim_end(), "")) {
            ("ok", text) => Ok(text.into()),
            (_, text) => Err(if text.is_empty() { "Экран не смог это сделать".into() } else { text.into() }),
        }
    }

    pub fn serve(&self, listener: &UnixListener, human: u32) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(human) || s.set_read_timeout(Some(Duration::from_secs(12))).and_then(|()| s.set_write_timeout(Some(Duration::from_secs(2)))).is_err() {
                continue;
            }
            // Последнее подключение главное: прежний экран мог упасть.
            *self.0.lock().unwrap_or_else(|e| e.into_inner()) = Some(s);
        }
    }
}
