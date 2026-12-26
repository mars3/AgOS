//! `agos-warm <список>`: заранее читает программы в память, чтобы они открывались без ожидания флешки.
//!
//! Память остаётся свободной: ядро отдаст её, как только она понадобится другим. Читает маленькими кусками
//! по одному, поэтому программу, которую человек открыл раньше, почти не задерживает.

use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::ExitCode;

/// Блок копии системы (squashfs).
const PIECE: usize = 128 * 1024;

/// Свободно в памяти, МиБ.
fn free() -> u64 {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let line = text.lines().find_map(|l| l.strip_prefix("MemAvailable:"));
    line.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

fn main() -> ExitCode {
    let Some(list) = std::env::args().nth(1).and_then(|p| fs::read_to_string(p).ok()) else {
        eprintln!("agos-warm: нужен список файлов");
        return ExitCode::from(2);
    };
    let mut piece = vec![0; PIECE];
    let (mut files, mut bytes) = (0, 0);
    // Строка «нужно N»: дальше читать, только если свободно не меньше N МиБ.
    for line in list.lines().filter(|l| !l.is_empty()) {
        if let Some(need) = line.strip_prefix("нужно ") {
            if need.parse().is_ok_and(|n: u64| free() < n) {
                break;
            }
            continue;
        }
        let Ok(mut file) = File::open(line) else {
            eprintln!("agos-warm: нет файла {line}");
            continue;
        };
        // SAFETY: простой вызов. Без него ядро читало бы далеко вперёд и занимало бы флешку целиком.
        unsafe { libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_RANDOM) };
        files += 1;
        while let Ok(n @ 1..) = file.read(&mut piece) {
            bytes += n;
        }
    }
    println!("agos-warm: в памяти {files} файлов, {} МиБ", bytes >> 20);
    ExitCode::SUCCESS
}
