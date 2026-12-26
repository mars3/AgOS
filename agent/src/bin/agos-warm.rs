//! `agos-warm <список>`: заранее читает программы в память, чтобы они открывались без ожидания флешки.
//!
//! Память остаётся свободной: ядро отдаст её, как только она понадобится другим. Читает маленькими кусками
//! по одному, поэтому программу, которую человек открыл раньше, почти не задерживает.

use std::fs::{self, File};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

/// Блок копии системы (squashfs).
const PIECE: usize = 128 * 1024;

/// Свободно в памяти, МиБ.
fn free() -> u64 {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let line = text.lines().find_map(|l| l.strip_prefix("MemAvailable:"));
    line.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

/// Сколько всего прочитано с дисков, в секторах.
fn sectors(diskstats: &str) -> u64 {
    diskstats.lines().filter_map(|l| l.split_whitespace().nth(5)?.parse::<u64>().ok()).sum()
}

/// Ждёт, пока три секунды подряд с дисков почти ничего не читают: модель загружена, программы открыты.
fn quiet() {
    let now = || sectors(&fs::read_to_string("/proc/diskstats").unwrap_or_default());
    let (began, mut calm, mut last) = (Instant::now(), 0, now());
    while calm < 3 && began.elapsed() < Duration::from_secs(300) {
        thread::sleep(Duration::from_secs(1));
        let read = now();
        calm = if read.saturating_sub(last) < 1024 { calm + 1 } else { 0 };
        last = read;
    }
}

fn main() -> ExitCode {
    let Some(list) = std::env::args().nth(1).and_then(|p| fs::read_to_string(p).ok()) else {
        eprintln!("agos-warm: нужен список файлов");
        return ExitCode::from(2);
    };
    let mut piece = vec![0; PIECE];
    let (mut files, mut bytes) = (0, 0);
    // Строка «нужно N»: дальше читать, только если свободно не меньше N МиБ. «тишина»: сначала другие.
    for line in list.lines().filter(|l| !l.is_empty()) {
        if let Some(need) = line.strip_prefix("нужно ") {
            if need.parse().is_ok_and(|n: u64| free() < n) {
                break;
            }
            continue;
        }
        if line == "тишина" {
            quiet();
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

#[cfg(test)]
mod tests {
    #[test]
    fn counts_sectors_of_all_disks() {
        let text = "   8       0 sda 100 5 2048 30 1 0 8 0 0 0 0\n 259       0 nvme0n1 10 0 512 3 0 0 0 0 0 0 0\n";
        assert_eq!(super::sectors(text), 2560);
    }
}
