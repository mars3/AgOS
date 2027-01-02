//! Постановка проверенного пакета в другую копию (ADR 0006, 0023, 0048).
//!
//! Порядок такой, чтобы обрыв питания в любом месте оставил рабочую копию
//! первой в меню: сначала новая копия выключается в загрузчике, потом пишется,
//! и только проверенная включается с одной попыткой.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::{Entry, Refusal, Version, open};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    pub fn letter(self) -> &'static str {
        match self {
            Slot::A => "a",
            Slot::B => "b",
        }
    }

    pub fn other(self) -> Slot {
        match self {
            Slot::A => Slot::B,
            Slot::B => Slot::A,
        }
    }

    /// Работающая копия по строке ядра, как в `image/init`.
    pub fn from_cmdline(cmdline: &str) -> Option<Slot> {
        cmdline.split_whitespace().rev().find_map(|word| match word {
            "agos.slot=a" => Some(Slot::A),
            "agos.slot=b" => Some(Slot::B),
            _ => None,
        })
    }
}

/// Куда ставить. В системе `slot` это раздел, `esp` это смонтированный ESP.
pub struct Target<'a> {
    pub running: Slot,
    pub slot: &'a Path,
    pub esp: &'a Path,
    /// Сбросить кэш раздела, чтобы чтение обратно шло с диска.
    pub flush: &'a dyn Fn() -> io::Result<()>,
}

fn broken(what: &str) -> impl FnOnce(io::Error) -> Refusal + '_ {
    move |e| Refusal::Write(format!("{what}: {e}"))
}

fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

/// Записи загрузчика копии: `agos-a.conf`, `agos-a+1.conf`, `agos-a+0-1.conf`.
fn entries(dir: &Path, slot: Slot) -> io::Result<Vec<PathBuf>> {
    let stem = format!("agos-{}", slot.letter());
    let mut found = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = item?;
        let name = item.file_name().to_string_lossy().into_owned();
        let Some(tail) = name.strip_prefix(&stem).and_then(|t| t.strip_suffix(".conf")) else { continue };
        if tail.is_empty() || tail.starts_with('+') {
            found.push(item.path());
        }
    }
    found.sort();
    Ok(found)
}

fn replace(path: &Path, text: &str) -> io::Result<()> {
    let next = path.with_extension("new");
    let mut file = File::create(&next)?;
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    fs::rename(&next, path)
}

/// Переписывает строку `sort-key` и переименовывает запись под счётчик `tries`.
/// Порядок в меню задаёт только `sort-key`, строки default нет (ADR 0023).
fn arrange(dir: &Path, slot: Slot, order: &str, tries: Option<&str>) -> io::Result<()> {
    let found = entries(dir, slot)?;
    let Some(first) = found.first() else {
        return Err(io::Error::other(format!("нет записи загрузчика копии {}", slot.letter())));
    };
    let text: String = fs::read_to_string(first)?
        .lines()
        .map(|l| if l.starts_with("sort-key ") { format!("sort-key {order}\n") } else { format!("{l}\n") })
        .collect();
    let to = match tries {
        Some(t) => dir.join(format!("agos-{}{t}.conf", slot.letter())),
        None => first.clone(),
    };
    replace(first, &text)?;
    fs::rename(first, &to)?;
    for extra in found.iter().skip(1).filter(|p| **p != to) {
        fs::remove_file(extra)?;
    }
    sync_dir(dir)
}

/// Безопасный режим берёт UKI и копию, которые сейчас работают: у новой копии
/// может быть другое ядро, и его модулей в старой нет.
fn point_safe(dir: &Path, running: Slot) -> io::Result<()> {
    let path = dir.join("agos-safe.conf");
    let other = running.other().letter();
    let letter = running.letter();
    let text = fs::read_to_string(&path)?.replace(&format!("/agos-{other}/"), &format!("/agos-{letter}/"));
    replace(&path, &text)?;
    sync_dir(dir)
}

/// Копирует не больше `size` байт и возвращает sha256 того, что записано.
fn copy(from: &mut impl Read, to: &mut impl Write, size: u64) -> io::Result<String> {
    let mut from = from.take(size);
    let mut hash = Sha256::new();
    let mut block = vec![0; 1 << 20];
    let mut left = size;
    while left > 0 {
        let n = from.read(&mut block)?;
        if n == 0 {
            return Err(io::Error::other("файл короче, чем в манифесте"));
        }
        hash.update(&block[..n]);
        to.write_all(&block[..n])?;
        left -= n as u64;
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// Пишет файл пакета и сверяет с манифестом то, что прочитано обратно.
fn put(source: &Path, entry: &Entry, target: &Path, flush: &dyn Fn() -> io::Result<()>) -> Result<(), Refusal> {
    let what = entry.name;
    let mut from = open(source).map_err(broken(what))?;
    let mut to = OpenOptions::new().write(true).create(true).truncate(false).open(target).map_err(broken(what))?;
    copy(&mut from, &mut to, entry.size).map_err(broken(what))?;
    to.sync_all().map_err(broken(what))?;
    drop(to);
    flush().map_err(broken(what))?;
    let mut back = File::open(target).map_err(broken(what))?;
    back.seek(SeekFrom::Start(0)).map_err(broken(what))?;
    let got = copy(&mut back, &mut io::sink(), entry.size).map_err(broken(what))?;
    if got != entry.sha256 {
        return Err(Refusal::Write(format!("{what}: прочитано обратно не то, что в манифесте")));
    }
    Ok(())
}

/// Какой новая копия встаёт в меню.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Первой с одной попыткой. Дошла до экрана — остаётся.
    Main,
    /// Одна пробная загрузка: следующее включение вернёт прежнюю, если не сказать `keep`.
    Trial,
}

/// Проверяет пакет и ставит его в копию, которая сейчас не работает.
pub fn install(
    package: &Path,
    anchor: &Path,
    installed: &Version,
    floor: Option<&Version>,
    target: &Target,
    kind: Kind,
) -> Result<Version, Refusal> {
    let checked = crate::verified(package, anchor, installed, floor)?;
    put_in(package, checked, target, kind)
}

/// Своё ядро: неподписанный пакет из каталога root, и только на пробу. Постоянной
/// копию делает человек командой `keep`, когда увидит, что она работает.
pub fn try_local(
    package: &Path,
    owner: u32,
    installed: &Version,
    floor: Option<&Version>,
    target: &Target,
) -> Result<Version, Refusal> {
    let checked = crate::local(package, owner, installed, floor)?;
    put_in(package, checked, target, Kind::Trial)
}

fn put_in(
    package: &Path,
    (version, files): (Version, Vec<Entry>),
    target: &Target,
    kind: Kind,
) -> Result<Version, Refusal> {
    let file = |name: &str| files.iter().find(|e| e.name == name).expect("манифест называет все файлы");
    let system = file("system.squashfs");

    let capacity = File::open(target.slot)
        .and_then(|mut f| f.seek(SeekFrom::End(0)))
        .map_err(broken("раздел копии"))?;
    if system.size > capacity {
        return Err(Refusal::Write("система не помещается в раздел".into()));
    }

    let running = target.running;
    let new = running.other();
    let menu = target.esp.join("loader/entries");
    drop_trial(&menu).map_err(broken("пробная запись"))?;
    point_safe(&menu, running).map_err(broken("запись безопасного режима"))?;
    arrange(&menu, running, "agos-1", None).map_err(broken("запись работающей копии"))?;
    arrange(&menu, new, "agos-2", Some("+0-1")).map_err(broken("запись новой копии"))?;

    put(&package.join(system.name), system, target.slot, target.flush)?;

    let folder = target.esp.join(format!("agos-{}", new.letter()));
    fs::create_dir_all(&folder).map_err(broken("ESP"))?;
    for (kind, name) in [("", "agos.efi"), ("-safe", "safe.efi")] {
        let source = format!("agos-{}{kind}.efi", new.letter());
        let next = folder.join(format!("{name}.new"));
        let _ = fs::remove_file(&next);
        put(&package.join(&source), file(&source), &next, &|| Ok(()))?;
        fs::rename(&next, folder.join(name)).map_err(broken(name))?;
    }
    sync_dir(&folder).map_err(broken("ESP"))?;

    match kind {
        Kind::Main => {
            arrange(&menu, running, "agos-2", None).map_err(broken("запись работающей копии"))?;
            arrange(&menu, new, "agos-1", Some("+1")).map_err(broken("запись новой копии"))?;
            verify_menu(target.esp, new)?;
        }
        Kind::Trial => trial(target.esp, new)?,
    }
    Ok(version)
}

/// Пробная запись «прежняя версия»: своё имя, поэтому её попытку никто не
/// возвращает, ни `image/init`, ни `agos-health` прежней копии.
fn drop_trial(menu: &Path) -> io::Result<()> {
    for item in fs::read_dir(menu)? {
        let item = item?;
        if item.file_name().to_string_lossy().starts_with("agos-try") {
            fs::remove_file(item.path())?;
        }
    }
    sync_dir(menu)
}

/// Что загрузчик выберет сам: сначала записи с попытками, среди них по
/// `sort-key`, потом по имени. Проверяется до перезагрузки, а не после.
pub fn verify_menu(esp: &Path, expected: Slot) -> Result<(), Refusal> {
    let lost = |why: &str| Refusal::Write(format!("загрузчик поднял бы не ту копию: {why}"));
    let mut all = Vec::new();
    for item in fs::read_dir(esp.join("loader/entries")).map_err(|_| lost("нет меню"))? {
        let item = item.map_err(|_| lost("нет меню"))?;
        let name = item.file_name().to_string_lossy().into_owned();
        let Some(stem) = name.strip_suffix(".conf") else { continue };
        let spent = stem.split_once('+').is_some_and(|(_, tries)| tries.split('-').next() == Some("0"));
        let text = fs::read_to_string(item.path()).map_err(|_| lost("запись не читается"))?;
        let field = |key: &str| {
            text.lines().find_map(|l| l.strip_prefix(key)?.strip_prefix(' ')).unwrap_or_default().to_string()
        };
        all.push((spent, field("sort-key"), name, field("uki")));
    }
    all.sort();
    let Some((spent, _, name, uki)) = all.first() else { return Err(lost("меню пустое")) };
    if *spent {
        return Err(lost(name));
    }
    if uki.is_empty() {
        return Err(lost("в записи нет UKI"));
    }
    let cmdline = uki_cmdline(&esp.join(uki.trim_start_matches('/'))).map_err(|_| lost("UKI не читается"))?;
    if Slot::from_cmdline(&cmdline) != Some(expected) {
        return Err(lost(name));
    }
    Ok(())
}

/// Командная строка из секции `.cmdline` файла PE: копию называет сам UKI, а не запись.
fn uki_cmdline(path: &Path) -> io::Result<String> {
    let bad = || io::Error::other("не UKI");
    let mut file = File::open(path)?;
    let mut at = |offset: u64, into: &mut [u8]| {
        file.seek(SeekFrom::Start(offset))?;
        file.read_exact(into)
    };
    let le = |b: &[u8]| b.iter().rev().fold(0u64, |n, &byte| n << 8 | u64::from(byte));
    let mut dos = [0; 64];
    at(0, &mut dos)?;
    let pe = le(&dos[60..64]);
    let mut head = [0; 24];
    at(pe, &mut head)?;
    if &dos[..2] != b"MZ" || &head[..4] != b"PE\0\0" {
        return Err(bad());
    }
    let table = pe + 24 + le(&head[20..22]);
    for index in 0..le(&head[6..8]) {
        let mut section = [0; 40];
        at(table + index * 40, &mut section)?;
        if &section[..8] == b".cmdline" {
            // VirtualSize это длина строки, SizeOfRawData выровнен вверх.
            let size = le(&section[8..12]).min(le(&section[16..20]));
            if size > 4096 {
                return Err(bad());
            }
            let mut text = vec![0; size as usize];
            at(le(&section[20..24]), &mut text)?;
            let text = String::from_utf8(text).map_err(|_| bad())?;
            return Ok(text.trim_end_matches('\0').to_string());
        }
    }
    Err(bad())
}

/// «Попробовать прежнюю версию»: одна загрузка другой копии. Следующее
/// включение само возвращает эту, если не сказать `keep`. Это не постановка
/// старого пакета, поэтому запрет отката её не касается (ADR 0048).
pub fn previous(target: &Target) -> Result<(), Refusal> {
    let mut magic = [0; 4];
    let read = File::open(target.slot).and_then(|mut f| f.read_exact(&mut magic));
    if read.is_err() || &magic != b"hsqs" {
        return Err(Refusal::Write("во второй копии нет системы".into()));
    }
    trial(target.esp, target.running.other())
}

/// Разовая запись копии `slot` впереди всех: копия записи со своим именем.
fn trial(esp: &Path, slot: Slot) -> Result<(), Refusal> {
    let menu = esp.join("loader/entries");
    let entry = entries(&menu, slot)
        .ok()
        .and_then(|found| found.into_iter().next())
        .and_then(|path| fs::read_to_string(path).ok())
        .ok_or_else(|| Refusal::Write("нет записи загрузчика другой копии".into()))?;
    let trial: String = entry
        .lines()
        .map(|l| match l.split(' ').next() {
            Some("title") => "title AgOS trial\n".into(),
            Some("sort-key") => "sort-key agos-0\n".into(),
            _ => format!("{l}\n"),
        })
        .collect();
    drop_trial(&menu).map_err(broken("пробная запись"))?;
    replace(&menu.join("agos-try+1.conf"), &trial).map_err(broken("пробная запись"))?;
    sync_dir(&menu).map_err(broken("пробная запись"))?;
    if let Err(refusal) = verify_menu(esp, slot) {
        let _ = drop_trial(&menu);
        return Err(refusal);
    }
    Ok(())
}

/// Оставить работающую копию первой.
pub fn keep(esp: &Path, running: Slot) -> Result<(), Refusal> {
    let menu = esp.join("loader/entries");
    point_safe(&menu, running).map_err(broken("запись безопасного режима"))?;
    arrange(&menu, running.other(), "agos-2", None).map_err(broken("запись другой копии"))?;
    arrange(&menu, running, "agos-1", Some("+1")).map_err(broken("запись работающей копии"))?;
    drop_trial(&menu).map_err(broken("пробная запись"))?;
    verify_menu(esp, running)
}

/// Разделы копии: где лежит работающая, там же ищутся вторая копия и ESP.
/// `sys` это `/sys/class/block`. Имена в ответе как в `/dev`.
pub fn partitions(sys: &Path, running: Slot) -> Result<(String, String), Refusal> {
    let lost = || Refusal::Write("не найдены разделы AgOS или дисков AgOS несколько".into());
    let mut all = Vec::new();
    for item in fs::read_dir(sys).map_err(|_| lost())? {
        let item = item.map_err(|_| lost())?;
        let Ok(uevent) = fs::read_to_string(item.path().join("uevent")) else { continue };
        let Some(label) = uevent.lines().find_map(|l| l.strip_prefix("PARTNAME=")) else { continue };
        let disk = fs::canonicalize(item.path()).map_err(|_| lost())?.parent().map(Path::to_path_buf);
        all.push((item.file_name().to_string_lossy().into_owned(), label.to_string(), disk));
    }
    let only = |label: String, disk: Option<&Option<PathBuf>>| {
        let mut found = all.iter().filter(|(_, l, d)| *l == label && disk.is_none_or(|want| want == d));
        match (found.next(), found.next()) {
            (Some(one), None) => Ok(one),
            _ => Err(lost()),
        }
    };
    let (_, _, disk) = only(format!("agos-{}", running.letter()), None)?;
    let other = only(format!("agos-{}", running.other().letter()), Some(disk))?;
    let esp = only("esp".into(), Some(disk))?;
    Ok((other.0.clone(), esp.0.clone()))
}
