//! Разговор `agos-voice` с `agos-stt`: одно соединение — одна фраза.
//!
//! Запрос: код языка (2 байта), число отсчётов (u32), отсчёты i16.
//! Ответ: код (1 байт), длина текста (u32), текст UTF-8. Числа — от младшего байта.

use crate::{MAX_SECONDS, RATE};
use std::io::{self, Error, ErrorKind, Read, Write};

pub const MAX_SAMPLES: usize = RATE * MAX_SECONDS;
const MAX_TEXT: usize = 16 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Lang {
    #[default]
    Ru,
    En,
    /// Русский или английский, что вероятнее. Заметно медленнее.
    Auto,
}

impl Lang {
    pub fn parse(s: &str) -> Option<Lang> {
        match s {
            "ru" => Some(Lang::Ru),
            "en" => Some(Lang::En),
            "auto" => Some(Lang::Auto),
            _ => None,
        }
    }

    fn code(self) -> &'static [u8; 2] {
        match self {
            Lang::Ru => b"ru",
            Lang::En => b"en",
            Lang::Auto => b"--",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    Text(String),
    /// Речи в записи нет.
    Empty,
    NoModel,
    Failed,
}

fn bad(what: &str) -> Error {
    Error::new(ErrorKind::InvalidData, what.to_string())
}

pub fn send_request(w: &mut impl Write, lang: Lang, pcm: &[i16]) -> io::Result<()> {
    if pcm.len() > MAX_SAMPLES {
        return Err(bad("запись длиннее допустимого"));
    }
    let mut out = Vec::with_capacity(6 + pcm.len() * 2);
    out.extend_from_slice(lang.code());
    out.extend_from_slice(&(pcm.len() as u32).to_le_bytes());
    out.extend(pcm.iter().flat_map(|s| s.to_le_bytes()));
    w.write_all(&out)
}

pub fn read_request(r: &mut impl Read) -> io::Result<(Lang, Vec<i16>)> {
    let mut head = [0; 6];
    r.read_exact(&mut head)?;
    let lang = match &head[..2] {
        b"ru" => Lang::Ru,
        b"en" => Lang::En,
        b"--" => Lang::Auto,
        _ => return Err(bad("неизвестный язык")),
    };
    let n = u32::from_le_bytes(head[2..].try_into().unwrap()) as usize;
    if n > MAX_SAMPLES {
        return Err(bad("запись длиннее допустимого"));
    }
    let mut bytes = vec![0; n * 2];
    r.read_exact(&mut bytes)?;
    Ok((lang, samples(&bytes)))
}

pub fn samples(bytes: &[u8]) -> Vec<i16> {
    bytes.chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect()
}

pub fn send_reply(w: &mut impl Write, reply: &Reply) -> io::Result<()> {
    let (code, text) = match reply {
        Reply::Text(t) => (0, t.as_str()),
        Reply::Empty => (1, ""),
        Reply::NoModel => (2, ""),
        Reply::Failed => (3, ""),
    };
    let mut out = vec![code];
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(text.as_bytes());
    w.write_all(&out)
}

pub fn read_reply(r: &mut impl Read) -> io::Result<Reply> {
    let mut head = [0; 5];
    r.read_exact(&mut head)?;
    let n = u32::from_le_bytes(head[1..].try_into().unwrap()) as usize;
    if n > MAX_TEXT {
        return Err(bad("слишком длинный ответ"));
    }
    let mut text = vec![0; n];
    r.read_exact(&mut text)?;
    match head[0] {
        0 => Ok(Reply::Text(String::from_utf8(text).map_err(|_| bad("ответ не UTF-8"))?)),
        1 => Ok(Reply::Empty),
        2 => Ok(Reply::NoModel),
        3 => Ok(Reply::Failed),
        _ => Err(bad("неизвестный код ответа")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_and_reply_survive_the_wire() {
        let mut buf = Vec::new();
        send_request(&mut buf, Lang::En, &[1, -2, i16::MIN]).unwrap();
        assert_eq!(read_request(&mut buf.as_slice()).unwrap(), (Lang::En, vec![1, -2, i16::MIN]));
        for reply in [Reply::Text("тише".into()), Reply::Empty, Reply::NoModel, Reply::Failed] {
            let mut buf = Vec::new();
            send_reply(&mut buf, &reply).unwrap();
            assert_eq!(read_reply(&mut buf.as_slice()).unwrap(), reply);
        }
    }

    #[test]
    fn hostile_input_is_refused_before_memory_is_taken() {
        let mut huge = b"ru".to_vec();
        huge.extend_from_slice(&u32::MAX.to_le_bytes());
        assert_eq!(read_request(&mut huge.as_slice()).unwrap_err().kind(), ErrorKind::InvalidData);
        assert!(read_request(&mut b"xx\0\0\0\0".as_slice()).is_err());
        assert!(read_request(&mut b"ru\x02\0\0\0\0".as_slice()).is_err());
        assert!(read_reply(&mut [0, 255, 255, 255, 255].as_slice()).is_err());
        assert!(send_request(&mut Vec::new(), Lang::Ru, &vec![0; MAX_SAMPLES + 1]).is_err());
    }
}
