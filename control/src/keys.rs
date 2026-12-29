//! `agos-keys`: виртуальная клавиатура, на которой нет Enter, Esc, пробела и мыши (ADR 0026).
//!
//! Экран доверия принимает «да» щелчком или Ctrl+Enter. Ядро пропускает от устройства только
//! те клавиши, которые названы при его создании, поэтому ответить за человека этой клавиатурой
//! нельзя, что бы ни попросил ИИ. Служба слушает только `agos-tools` и понимает только слова из `MOVES`.

use crate::peer;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Error, Read, Result, Write};
use std::os::fd::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::time::Duration;

const CTRL: u16 = 29;
const SHIFT: u16 = 42;
const ALT: u16 = 56;

/// Слово, клавиши, что увидит человек. Коды из linux/input-event-codes.h.
pub const MOVES: &[(&str, &[u16], &str)] = &[
    ("down", &[109], "Прокручено вниз"),
    ("up", &[104], "Прокручено вверх"),
    ("top", &[CTRL, 102], "Это начало"),
    ("bottom", &[CTRL, 107], "Это конец"),
    ("back", &[ALT, 105], "Назад"),
    ("forward", &[ALT, 106], "Вперёд"),
    ("reload", &[CTRL, 19], "Обновляю"),
    ("new_tab", &[CTRL, 20], "Новая вкладка"),
    ("next_tab", &[CTRL, 15], "Следующая вкладка"),
    ("previous_tab", &[CTRL, SHIFT, 15], "Предыдущая вкладка"),
    ("zoom_in", &[CTRL, 13], "Крупнее"),
    ("zoom_out", &[CTRL, 12], "Мельче"),
    ("zoom_reset", &[CTRL, 11], "Обычный размер"),
];

/// Правка и вкладки. Меняют больше, чем вид на экране, поэтому это другой инструмент (`window.edit`).
pub const EDITS: &[(&str, &[u16], &str)] = &[
    ("undo", &[CTRL, 44], "Правка отменена"),
    ("redo", &[CTRL, SHIFT, 44], "Правка возвращена"),
    ("copy", &[CTRL, 46], "Скопировано"),
    ("cut", &[CTRL, 45], "Вырезано"),
    ("paste", &[CTRL, 47], "Вставлено"),
    ("select_all", &[CTRL, 30], "Выделено всё"),
    ("save", &[CTRL, 31], "Сохраняю"),
    ("close_tab", &[CTRL, 17], "Вкладка закрыта"),
    ("reopen_tab", &[CTRL, SHIFT, 20], "Вкладка возвращена"),
    ("find", &[CTRL, 33], "Ищу здесь"),
    ("find_next", &[CTRL, 34], "Следующее совпадение"),
    // «f» у проигрывателя и у видео на сайтах. В поле буква вписалась бы, поэтому сначала курсор
    // встаёт на кнопку самого видео (`tools.rs`). Нажать её за человека нельзя: полный экран браузер даёт только клавише.
    ("full", &[33], "Меняю размер видео"),
    // Годятся только проигрывателю.
    ("player_pause", &[37], "Пауза переключена"),
    ("player_ahead", &[106], "Перемотано вперёд"),
    ("player_behind", &[105], "Перемотано назад"),
];

pub fn find(name: &str) -> Option<&'static (&'static str, &'static [u16], &'static str)> {
    MOVES.iter().chain(EDITS).find(|m| m.0 == name)
}

const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;

#[repr(C)]
struct Setup {
    id: libc::input_id,
    name: [u8; 80],
    ff_effects_max: u32,
}

pub struct Keyboard(File);

impl Keyboard {
    /// Нужен root. Дальше хватает открытого файла.
    pub fn plug() -> Result<Keyboard> {
        let f = OpenOptions::new().write(true).open("/dev/uinput")?;
        let set = |request, value: libc::c_int| {
            // SAFETY: оба запроса принимают число, дескриптор открыт.
            if unsafe { libc::ioctl(f.as_raw_fd(), request as _, value) } < 0 { Err(Error::last_os_error()) } else { Ok(()) }
        };
        set(UI_SET_EVBIT, EV_KEY.into())?;
        for key in MOVES.iter().chain(EDITS).flat_map(|m| m.1) {
            set(UI_SET_KEYBIT, (*key).into())?;
        }
        let mut setup = Setup { id: libc::input_id { bustype: 6, vendor: 0, product: 0, version: 1 }, name: [0; 80], ff_effects_max: 0 };
        setup.name[..9].copy_from_slice(b"agos-keys");
        // SAFETY: размер структуры зашит в номер запроса и проверен тестом.
        unsafe {
            if libc::ioctl(f.as_raw_fd(), UI_DEV_SETUP as _, &raw const setup) < 0 || libc::ioctl(f.as_raw_fd(), UI_DEV_CREATE as _) < 0 {
                return Err(Error::last_os_error());
            }
        }
        Ok(Keyboard(f))
    }

    fn event(&mut self, kind: u16, code: u16, value: i32) -> Result<()> {
        // struct input_event: время ядро ставит само.
        let mut raw = [0u8; size_of::<libc::timeval>() + 8];
        let at = size_of::<libc::timeval>();
        raw[at..at + 2].copy_from_slice(&kind.to_ne_bytes());
        raw[at + 2..at + 4].copy_from_slice(&code.to_ne_bytes());
        raw[at + 4..].copy_from_slice(&value.to_ne_bytes());
        self.0.write_all(&raw)
    }

    fn tap(&mut self, keys: &[u16]) -> Result<()> {
        let all = keys.iter().map(|k| (*k, 1)).chain(keys.iter().rev().map(|k| (*k, 0)));
        for (key, value) in all {
            self.event(EV_KEY, key, value)?;
            self.event(EV_SYN, 0, 0)?;
            std::thread::sleep(Duration::from_millis(8));
        }
        Ok(())
    }
}

/// Сторона инструментов.
pub fn tap(socket: &Path, name: &str) -> std::result::Result<(), String> {
    let talk = || -> Result<String> {
        let mut s = UnixStream::connect(socket)?;
        s.set_read_timeout(Some(Duration::from_secs(2)))?;
        writeln!(s, "{name}")?;
        let mut said = String::new();
        BufReader::new(s.take(16)).read_line(&mut said)?;
        Ok(said)
    };
    if talk().is_ok_and(|s| s == "ok\n") { Ok(()) } else { Err("Клавиши не сработали".into()) }
}

pub fn serve(listener: &UnixListener, mut keyboard: Keyboard, client: u32) {
    for mut s in listener.incoming().flatten() {
        if peer::uid_of(&s).ok() != Some(client) || s.set_read_timeout(Some(Duration::from_secs(2))).is_err() {
            continue;
        }
        let mut line = String::new();
        let _ = BufReader::new((&s).take(32)).read_line(&mut line);
        let done = find(line.trim_end()).is_some_and(|m| keyboard.tap(m.1).is_ok());
        let _ = s.write_all(if done { b"ok\n" } else { b"no\n" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_here_can_answer_the_trust_screen() {
        // Esc, Enter, пробел, Enter на цифрах, Super, кнопки мыши и клавиши F1–F12, которые переключают консоль.
        let forbidden = [1, 28, 57, 96, 125, 126, 87, 88].into_iter().chain(59..=68).chain(0x110..=0x117).collect::<Vec<u16>>();
        for (name, keys, _) in MOVES.iter().chain(EDITS) {
            assert!(!keys.is_empty() && keys.iter().all(|k| !forbidden.contains(k)), "{name}");
        }
    }

    #[test]
    fn kernel_structures() {
        assert_eq!(size_of::<Setup>(), (UI_DEV_SETUP >> 16 & 0x3fff) as usize);
    }
}
