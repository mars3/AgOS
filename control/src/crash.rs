//! Сбой программы человека (ADR 0030): что упало, от какого сигнала и в каком файле.
//!
//! Ядро отдаёт снимок памяти, а в нём бывают пароли и письма. Поэтому из снимка читается только
//! начало, где лежат регистры и список файлов, а сам он никуда не пишется.
//! Файл общий с экраном, поэтому зависит только от serde.

use serde::{Deserialize, Serialize};
use std::path::Path;

/// Читает только человек. После перезагрузки пусто.
pub const DIR: &str = "/run/agos/crashes";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crash {
    /// Имя файла без `.json`: время и номер процесса.
    pub id: String,
    /// Имя файла программы.
    pub program: String,
    pub path: String,
    /// Пакет Alpine вместе с версией.
    pub package: String,
    pub signal: i32,
    /// Файл и смещение, где это случилось.
    pub place: String,
    pub time: String,
    /// Свободная память в мегабайтах.
    pub free: u64,
    /// Который раз с включения компьютера.
    pub times: u32,
}

pub fn load(dir: &Path) -> Vec<Crash> {
    let mut all: Vec<Crash> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.path().extension().is_some_and(|e| e == "json"))
        .filter_map(|f| serde_json::from_str(&std::fs::read_to_string(f.path()).ok()?).ok())
        .collect();
    all.sort_by(|a, b| b.id.cmp(&a.id));
    all
}

pub fn signal(number: i32) -> &'static str {
    match number {
        4 => "SIGILL",
        5 => "SIGTRAP",
        6 => "SIGABRT",
        7 => "SIGBUS",
        8 => "SIGFPE",
        11 => "SIGSEGV",
        31 => "SIGSYS",
        _ => "другой",
    }
}

impl Crash {
    /// Вопрос агенту. Человек видит его до отправки и может поправить.
    pub fn question(&self) -> String {
        let or = |s: &str| if s.is_empty() { "неизвестно".to_string() } else { s.to_string() };
        format!(
            "В AgOS упала программа. Разберись почему, пользуйся навыком agos-crash.\n\
Программа: {}\nФайл: {}\nПакет: {}\nСигнал: {} ({})\nМесто: {}\nВремя: {}\nСвободной памяти: {} МБ\nСбоев этой программы с включения: {}",
            self.program, or(&self.path), or(&self.package), signal(self.signal), self.signal, or(&self.place), self.time, self.free, self.times
        )
    }
}

/// Сигнал и место из начала снимка (ELF core для x86_64). Не разобралось: пусто.
pub fn place(core: &[u8]) -> Option<String> {
    let u = |at: usize, len: usize| -> Option<u64> {
        let b = core.get(at..at.checked_add(len)?)?;
        Some(b.iter().rev().fold(0, |n, b| n << 8 | u64::from(*b)))
    };
    // ELF, 64 бита, порядок байтов обычный, снимок, x86_64.
    if core.get(..6)? != b"\x7fELF\x02\x01" || u(16, 2)? != 4 || u(18, 2)? != 62 {
        return None;
    }
    let (table, size, count) = (u(32, 8)? as usize, u(54, 2)? as usize, u(56, 2)? as usize);
    let notes = (0..count).map(|i| table.saturating_add(i * size)).find(|at| u(*at, 4) == Some(4))?;
    let (mut at, end) = (u(notes + 8, 8)? as usize, (u(notes + 8, 8)?.checked_add(u(notes + 32, 8)?)?) as usize);
    let (mut pc, mut files) = (None, None);
    while at < end && (pc.is_none() || files.is_none()) {
        let (name, len, kind) = (u(at, 4)? as usize, u(at + 4, 4)? as usize, u(at + 8, 4)?);
        let body = at + 12 + name.next_multiple_of(4);
        match kind {
            // NT_PRSTATUS: первой идёт нить, которая упала. rip это семнадцатый регистр.
            1 if pc.is_none() => pc = u(body + 112 + 16 * 8, 8),
            // NT_FILE
            0x4649_4c45 => files = Some((body, len)),
            _ => {}
        }
        at = body + len.next_multiple_of(4);
    }
    let (pc, (at, len)) = (pc?, files?);
    let (count, page) = (u(at, 8)? as usize, u(at + 8, 8)?);
    if count > 100_000 {
        return None;
    }
    let mut names = core.get(at + 16 + count * 24..at + len)?.split(|b| *b == 0);
    for i in 0..count {
        let name = names.next()?;
        let row = at + 16 + i * 24;
        let (from, to, shift) = (u(row, 8)?, u(row + 8, 8)?, u(row + 16, 8)?);
        if (from..to).contains(&pc) {
            let offset = (pc - from).checked_add(shift.checked_mul(page)?)?;
            return Some(format!("{}+{offset:#x}", plain(&String::from_utf8_lossy(name))));
        }
    }
    // Прыжок по испорченному адресу: такого файла в памяти нет.
    Some("вне всех файлов программы".into())
}

/// Имя выбирает сама программа, а читать его будут человек и агент.
pub fn plain(s: &str) -> String {
    s.chars().filter(|c| !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')).take(200).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn core(pc: u64) -> Vec<u8> {
        let note = |kind: u32, body: &[u8]| {
            let mut n = [5u32.to_le_bytes(), (body.len() as u32).to_le_bytes(), kind.to_le_bytes()].concat();
            n.extend(b"CORE\0\0\0\0");
            n.extend(body);
            n.resize(n.len().next_multiple_of(4), 0);
            n
        };
        let mut status = vec![0; 336];
        status[240..248].copy_from_slice(&pc.to_le_bytes());
        let mut files: Vec<u8> = [2u64, 4096, 0x1000, 0x3000, 0, 0x7000, 0x9000, 5].iter().flat_map(|n| n.to_le_bytes()).collect();
        files.extend(b"/usr/bin/app\0/lib/libc.so\0");
        let notes = [note(1, &status), note(1, &vec![0; 336]), note(0x4649_4c45, &files)].concat();
        let mut c = vec![0; 64 + 56];
        c[..6].copy_from_slice(b"\x7fELF\x02\x01");
        c[16] = 4;
        c[18] = 62;
        c[32] = 64;
        c[54] = 56;
        c[56] = 1;
        c[64] = 4;
        c[72] = 120;
        c[96..104].copy_from_slice(&(notes.len() as u64).to_le_bytes());
        c.extend(notes);
        c
    }

    #[test]
    fn place_is_a_file_and_an_offset() {
        assert_eq!(place(&core(0x7010)).as_deref(), Some("/lib/libc.so+0x5010"));
        assert_eq!(place(&core(0x1001)).as_deref(), Some("/usr/bin/app+0x1"));
        assert_eq!(place(&core(0)).as_deref(), Some("вне всех файлов программы"));
    }

    #[test]
    fn broken_core_is_not_a_crash_of_ours() {
        let whole = core(0x7010);
        for cut in 0..whole.len() {
            place(&whole[..cut]);
        }
        for at in 0..whole.len() {
            let mut bad = whole.clone();
            bad[at] = 0xff;
            place(&bad);
        }
    }

    #[test]
    fn question_has_no_empty_lines_of_fact() {
        let q = Crash { program: "files".into(), signal: 11, ..Crash::default() }.question();
        assert!(q.contains("Сигнал: SIGSEGV (11)") && q.contains("Место: неизвестно") && q.contains("agos-crash"));
    }
}
