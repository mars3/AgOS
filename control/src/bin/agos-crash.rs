//! Ядро запускает эту программу, когда упала другая, и отдаёт ей снимок памяти.
//! Настройка: `kernel.core_pattern = |/usr/libexec/agos-crash %P %u %s`.
//!
//! Работает от root, поэтому делает мало: читает начало снимка, пишет одну запись и выходит.

use agos_control::crash::{self, Crash, DIR};
use agos_control::{clock, peer};
use std::io::{Error, Read, Result};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, chown};
use std::path::Path;
use std::process::Command;
use std::{fs, io::Write};

/// Регистры и список файлов лежат в самом начале.
const HEAD: u64 = 16 << 20;
const KEEP: usize = 20;

fn package(path: &str) -> String {
    let out = Command::new("/sbin/apk").args(["info", "--who-owns", path]).env_clear().output();
    let said = out.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    said.lines().next().and_then(|l| l.rsplit_once(" is owned by ")).map_or(String::new(), |(_, p)| crash::plain(p.trim()))
}

fn free() -> u64 {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    let line = text.lines().find_map(|l| l.strip_prefix("MemAvailable:"));
    line.and_then(|l| l.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

fn run() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [pid, uid, signal] = &args[..] else { return Err(Error::other("нужны номер процесса, пользователь и сигнал")) };
    let (Ok(pid), Ok(uid), Ok(signal)) = (pid.parse::<u32>(), uid.parse::<u32>(), signal.parse::<i32>()) else { return Err(Error::other("это не числа")) };
    let human = peer::find("agos").ok_or_else(|| Error::other("нет пользователя agos"))?;
    // О службах человеку сообщать незачем: их сразу запускает OpenRC.
    if uid != human.uid {
        return Ok(());
    }
    // Пока снимок не дочитан, процесс ещё виден в /proc.
    let path = fs::read_link(format!("/proc/{pid}/exe")).map(|p| crash::plain(&p.to_string_lossy())).unwrap_or_default();
    let comm = fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
    let program = Path::new(&path).file_name().map_or_else(|| crash::plain(comm.trim()), |n| n.to_string_lossy().into_owned());
    let mut core = vec![];
    std::io::stdin().take(HEAD).read_to_end(&mut core)?;
    let place = crash::place(&core).unwrap_or_default();
    drop(core);

    let dir = Path::new(DIR);
    fs::create_dir_all(dir)?;
    fs::set_permissions(dir, fs::Permissions::from_mode(0o750))?;
    chown(dir, Some(0), Some(human.gid))?;
    let old = crash::load(dir);
    let times = 1 + old.iter().find(|c| c.program == program).map_or(0, |c| c.times);
    // Программа падает по кругу: остаётся одна запись, со счётом.
    for c in old.iter().filter(|c| c.program == program).chain(old.iter().filter(|c| c.program != program).skip(KEEP)) {
        let _ = fs::remove_file(dir.join(format!("{}.json", c.id)));
    }
    let now = clock::now();
    let id = format!("{now}-{pid}");
    let c = Crash { id: id.clone(), package: if path.is_empty() { String::new() } else { package(&path) }, program, path, signal, place, time: clock::iso(now).replace('T', " "), free: free(), times };
    let new = dir.join(format!("{id}.new"));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o640).open(&new)?;
    f.write_all(serde_json::to_string(&c)?.as_bytes())?;
    chown(&new, Some(0), Some(human.gid))?;
    fs::rename(new, dir.join(format!("{id}.json")))
}

fn main() {
    // Ошибку видно только в журнале ядра, больше писать некуда.
    if let Err(e) = run()
        && let Ok(mut k) = fs::OpenOptions::new().write(true).open("/dev/kmsg")
    {
        let _ = writeln!(k, "agos-crash: {e}");
    }
}
