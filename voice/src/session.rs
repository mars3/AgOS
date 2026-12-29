//! Разговор оболочки с `agos-voice`. Строки UTF-8 через сокет в каталоге сеанса.
//!
//! Оболочка пишет: `start [ru|en|auto]`, когда клавишу нажали; `stop`, когда отпустили; `cancel`.
//! `start ru free`: конец фразы служба замечает сама и пишет `heard`. `stop` и `cancel` тоже действуют.
//! В ответ приходит `listening`, затем одно из: `text …`, `empty`, `cancelled`, `error …`.
//! Коды ошибок: `busy`, `no-mic`, `no-model`, `no-service`, `failed`, `protocol`.
//!
//! Обрыв соединения — это отмена: упавшая оболочка не оставит микрофон открытым.

use crate::mic::Mic;
use crate::speech::{Ear, Heard, has_sound};
use crate::wire::{self, Lang, Reply};
use crate::{MAX_SECONDS, peer};
use std::io::{self, BufRead, BufReader, ErrorKind, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[derive(Clone, Debug)]
pub struct Config {
    pub mic: Vec<String>,
    pub stt: PathBuf,
}

enum End {
    Stop,
    Cancel,
    Gone,
    /// Никто не заговорил.
    Quiet,
}

pub fn serve(listener: UnixListener, config: Config) -> io::Result<()> {
    let me = peer::me().uid;
    // Микрофон один, поэтому и запись одна.
    let busy: &'static Mutex<()> = Box::leak(Box::new(Mutex::new(())));
    for stream in listener.incoming() {
        let stream = stream?;
        if peer::uid_of(&stream).ok() != Some(me) {
            continue;
        }
        let config = config.clone();
        std::thread::spawn(move || {
            let _ = talk(stream, &config, busy);
        });
    }
    Ok(())
}

fn talk(stream: UnixStream, config: &Config, busy: &Mutex<()>) -> io::Result<()> {
    let mut out = stream.try_clone()?;
    let mut lines = BufReader::new(stream);
    loop {
        out.set_read_timeout(None)?;
        let mut line = String::new();
        if lines.read_line(&mut line)? == 0 {
            return Ok(());
        }
        let line = line.trim();
        let (line, free) = line.strip_suffix(" free").map_or((line, false), |l| (l, true));
        let mut words = line.split_whitespace();
        let lang = match (words.next(), words.next()) {
            (Some("start"), None) => Lang::default(),
            (Some("start"), Some(l)) => match Lang::parse(l) {
                Some(l) => l,
                None => {
                    writeln!(out, "error protocol")?;
                    continue;
                }
            },
            // Опоздавшие `stop` и `cancel` после конца записи безобидны.
            (Some("stop" | "cancel"), None) => continue,
            _ => {
                writeln!(out, "error protocol")?;
                continue;
            }
        };
        let Ok(_guard) = busy.try_lock() else {
            writeln!(out, "error busy")?;
            continue;
        };
        let Ok(mic) = Mic::open(&config.mic) else {
            writeln!(out, "error no-mic")?;
            continue;
        };
        // Если оболочки уже нет, `?` закроет микрофон вместе с `mic`.
        writeln!(out, "listening")?;
        wake(config.stt.clone());
        match wait_end(&mut lines, &out, free.then_some(&mic))? {
            End::Gone => return Ok(()),
            End::Cancel => {
                drop(mic);
                writeln!(out, "cancelled")?;
            }
            End::Quiet => {
                drop(mic);
                writeln!(out, "empty")?;
            }
            End::Stop => {
                let pcm = mic.finish();
                if free {
                    writeln!(out, "heard")?;
                }
                writeln!(out, "{}", recognise(&config.stt, lang, &pcm))?;
            }
        }
    }
}

/// Ждёт, пока отпустят клавишу, но не дольше предела записи. С `mic` ещё и слушает, не кончилась ли фраза.
fn wait_end(lines: &mut BufReader<UnixStream>, stream: &UnixStream, mic: Option<&Mic>) -> io::Result<End> {
    let deadline = Instant::now() + Duration::from_secs(MAX_SECONDS as u64);
    let mut line = String::new();
    let mut ear = Ear::default();
    loop {
        if let Some(mic) = mic {
            match ear.listen(&mic.since(ear.taken())) {
                Heard::More => {}
                Heard::Phrase => return Ok(End::Stop),
                Heard::Nobody => return Ok(End::Quiet),
            }
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(End::Stop);
        }
        stream.set_read_timeout(Some(if mic.is_some() { left.min(Duration::from_millis(100)) } else { left }))?;
        match lines.read_line(&mut line) {
            Ok(0) => return Ok(End::Gone),
            Ok(_) => match line.trim() {
                "stop" => return Ok(End::Stop),
                "cancel" => return Ok(End::Cancel),
                _ => line.clear(),
            },
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut | ErrorKind::Interrupted) => {}
            Err(e) => return Err(e),
        }
    }
}

/// Модель распознавания после простоя не в памяти: пока человек говорит, она читается (ADR 0045).
fn wake(stt: PathBuf) {
    std::thread::spawn(move || -> io::Result<()> {
        let mut s = UnixStream::connect(stt)?;
        s.set_read_timeout(Some(Duration::from_secs(90)))?;
        wire::send_request(&mut s, Lang::Ru, &[])?;
        wire::read_reply(&mut s).map(drop)
    });
}

fn recognise(stt: &Path, lang: Lang, pcm: &[i16]) -> String {
    if pcm.is_empty() {
        return "error no-mic".into();
    }
    if !has_sound(pcm) {
        return "empty".into();
    }
    let ask = || -> io::Result<Reply> {
        let mut s = UnixStream::connect(stt)?;
        s.set_read_timeout(Some(Duration::from_secs(90)))?;
        // Распознаватель может дочитывать модель и ещё не брать запись.
        s.set_write_timeout(Some(Duration::from_secs(60)))?;
        wire::send_request(&mut s, lang, pcm)?;
        wire::read_reply(&mut s)
    };
    match ask() {
        // Перевод строки разделяет сообщения, внутри текста его быть не должно.
        Ok(Reply::Text(t)) => format!("text {}", t.split_whitespace().collect::<Vec<_>>().join(" ")),
        Ok(Reply::Empty) => "empty".into(),
        Ok(Reply::NoModel) => "error no-model".into(),
        Ok(Reply::Failed) => "error failed".into(),
        Err(_) => "error no-service".into(),
    }
}
