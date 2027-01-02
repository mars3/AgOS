//! Обновление AgOS из папки с пакетом (ADR 0006, 0047, 0048): проверка здесь,
//! постановка в другую копию в `install`.
//!
//! Пакет это папка: `manifest`, `manifest.sig` и файлы из `FILES`. Подписан
//! манифест целиком, а файлы связаны с ним размером и sha256. Способа принять
//! пакет без подписи здесь нет.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use sha2::{Digest, Sha256};

mod install;
pub use install::{try_local, Kind, Slot, Target, install, keep, partitions, previous, verify_menu};

pub const FILES: [&str; 5] = ["system.squashfs", "agos-a.efi", "agos-a-safe.efi", "agos-b.efi", "agos-b-safe.efi"];
const MANIFEST: &str = "manifest";
const SIGNATURE: &str = "manifest.sig";
const SMALL: u64 = 64 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    NoAnchor,
    NoSignature,
    BadSignature,
    BadManifest(&'static str),
    WrongFile(String),
    Older,
    BadFloor,
    BadSource,
    Write(String),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Refusal::NoAnchor => write!(f, "в системе нет сертификата подписи, проверять нечем"),
            Refusal::NoSignature => write!(f, "в пакете нет манифеста или подписи"),
            Refusal::BadSignature => write!(f, "подпись не сходится"),
            Refusal::BadManifest(why) => write!(f, "манифест не принят: {why}"),
            Refusal::WrongFile(name) => write!(f, "файл «{name}» не тот, что в манифесте"),
            Refusal::Older => write!(f, "версия старее уже стоявшей"),
            Refusal::BadFloor => write!(f, "испорчена запись о поставленной версии"),
            Refusal::BadSource => write!(f, "источник обновлений не задан системной настройкой"),
            Refusal::Write(what) => write!(f, "поставить не получилось, работающая копия не тронута: {what}"),
        }
    }
}

/// Числа через точку, не больше четырёх. «0.10» новее «0.9», «0.8» равно «0.8.0».
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version([u32; 4]);

impl Version {
    pub fn parse(text: &str) -> Option<Version> {
        let mut out = [0; 4];
        for (i, part) in text.split('.').enumerate() {
            if i >= out.len() || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            out[i] = part.parse().ok()?;
        }
        Some(Version(out))
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let last = self.0.iter().rposition(|&n| n != 0).unwrap_or(0).max(1);
        let parts: Vec<String> = self.0[..=last].iter().map(u32::to_string).collect();
        write!(f, "{}", parts.join("."))
    }
}

/// Версия из /etc/agos-release: последнее слово строки `VERSION=`.
pub fn release_version(text: &str) -> Option<Version> {
    let line = text.lines().find_map(|l| l.strip_prefix("VERSION="))?;
    Version::parse(line.split_whitespace().next_back()?)
}

/// Обычный файл не длиннее `limit`. Ссылки не читаются.
fn small(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() || meta.len() > limit {
        return None;
    }
    let mut body = Vec::new();
    File::open(path).ok()?.take(limit).read_to_end(&mut body).ok()?;
    Some(body)
}

/// Подпись принимается только ключом самого сертификата: вложенные в подпись
/// сертификаты и системный список удостоверяющих центров не смотрятся.
fn signed(manifest: &[u8], signature: &Path, anchor: &Path) -> bool {
    let child = Command::new("/usr/bin/openssl")
        .env_clear()
        .args(["cms", "-verify", "-binary", "-inform", "DER", "-content", "/dev/stdin"])
        .args(["-nointern", "-no-CApath", "-no-CAstore", "-purpose", "any", "-out", "/dev/null"])
        .arg("-in")
        .arg(signature)
        .arg("-certfile")
        .arg(anchor)
        .arg("-CAfile")
        .arg(anchor)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = child else { return false };
    let written = child.stdin.take().is_some_and(|mut pipe| pipe.write_all(manifest).is_ok());
    child.wait().is_ok_and(|status| status.success()) && written
}

pub(crate) struct Entry {
    name: &'static str,
    size: u64,
    sha256: String,
}

fn parse(manifest: &[u8]) -> Result<(Version, Vec<Entry>), Refusal> {
    let bad = Refusal::BadManifest;
    let text = std::str::from_utf8(manifest).map_err(|_| bad("не UTF-8"))?;
    let mut lines = text.strip_suffix('\n').ok_or(bad("обрезан"))?.split('\n');
    if lines.next() != Some("agos-update 1") {
        return Err(bad("другой формат"));
    }
    let version = lines
        .next()
        .and_then(|l| l.strip_prefix("version "))
        .and_then(Version::parse)
        .ok_or(bad("нет версии"))?;
    let mut entries: Vec<Entry> = Vec::new();
    for line in lines {
        let words: Vec<&str> = line.split(' ').collect();
        let ["file", sha256, size, name] = words[..] else {
            return Err(bad("незнакомая строка"));
        };
        let name = FILES.into_iter().find(|&f| f == name).ok_or(bad("незнакомый файл"))?;
        if entries.iter().any(|e| e.name == name) {
            return Err(bad("файл назван дважды"));
        }
        if sha256.len() != 64 || !sha256.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
            return Err(bad("не sha256"));
        }
        let size = size.parse().map_err(|_| bad("нет размера"))?;
        entries.push(Entry { name, size, sha256: sha256.into() });
    }
    if entries.len() != FILES.len() {
        return Err(bad("не все файлы названы"));
    }
    Ok((version, entries))
}

pub(crate) fn open(path: &Path) -> io::Result<File> {
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("не обычный файл"));
    }
    File::open(path)
}

fn matches(path: &Path, entry: &Entry) -> bool {
    let read = || -> io::Result<bool> {
        let meta = fs::symlink_metadata(path)?;
        if !meta.is_file() || meta.len() != entry.size {
            return Ok(false);
        }
        let mut file = open(path)?;
        let mut hash = Sha256::new();
        let mut block = vec![0; 1 << 16];
        loop {
            let n = file.read(&mut block)?;
            if n == 0 {
                break;
            }
            hash.update(&block[..n]);
        }
        let hex: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
        Ok(hex == entry.sha256)
    };
    read().unwrap_or(false)
}

/// Можно ли ставить пакет. `floor` это высшая версия, которая уже стояла:
/// она не уменьшается, когда система возвращается на другую копию (M3).
pub fn check(package: &Path, anchor: &Path, installed: &Version, floor: Option<&Version>) -> Result<Version, Refusal> {
    verified(package, anchor, installed, floor).map(|(version, _)| version)
}

/// Между этой проверкой и записью файл на флешке могли подменить, поэтому
/// `install` сверяет с манифестом то, что прочитано обратно с диска.
fn verified(
    package: &Path,
    anchor: &Path,
    installed: &Version,
    floor: Option<&Version>,
) -> Result<(Version, Vec<Entry>), Refusal> {
    if small(anchor, SMALL).is_none() {
        return Err(Refusal::NoAnchor);
    }
    let manifest = small(&package.join(MANIFEST), SMALL).ok_or(Refusal::NoSignature)?;
    let signature = package.join(SIGNATURE);
    if small(&signature, SMALL).is_none() {
        return Err(Refusal::NoSignature);
    }
    if !signed(&manifest, &signature, anchor) {
        return Err(Refusal::BadSignature);
    }
    // Дальше читается только то, что подписано.
    listed(package, &manifest, installed, floor)
}

/// Пакет со своим ядром собран на этой машине и не подписан (ADR 0072). Вместо
/// подписи требуется каталог, куда пишет только `owner` (root).
fn local(
    package: &Path,
    owner: u32,
    installed: &Version,
    floor: Option<&Version>,
) -> Result<(Version, Vec<Entry>), Refusal> {
    let meta = fs::symlink_metadata(package).map_err(|_| Refusal::BadSource)?;
    if !meta.is_dir() || meta.uid() != owner || meta.mode() & 0o022 != 0 {
        return Err(Refusal::BadSource);
    }
    let manifest = small(&package.join(MANIFEST), SMALL).ok_or(Refusal::BadManifest("нет манифеста"))?;
    listed(package, &manifest, installed, floor)
}

/// Версия не ниже уже стоявшей, и в пакете ровно те файлы, что названы.
fn listed(
    package: &Path,
    manifest: &[u8],
    installed: &Version,
    floor: Option<&Version>,
) -> Result<(Version, Vec<Entry>), Refusal> {
    let (version, entries) = parse(manifest)?;
    if version < *floor.unwrap_or(installed).max(installed) {
        return Err(Refusal::Older);
    }
    let found = fs::read_dir(package).map_err(|_| Refusal::NoSignature)?;
    for item in found {
        let name = item.map_err(|_| Refusal::NoSignature)?.file_name().to_string_lossy().into_owned();
        if name != MANIFEST && name != SIGNATURE && !FILES.contains(&name.as_str()) {
            return Err(Refusal::WrongFile(name));
        }
    }
    for entry in &entries {
        if !matches(&package.join(entry.name), entry) {
            return Err(Refusal::WrongFile(entry.name.into()));
        }
    }
    Ok((version, entries))
}

pub fn read_floor(path: &Path) -> Result<Option<Version>, Refusal> {
    match fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(Refusal::BadFloor),
        Ok(text) => Version::parse(text.trim()).map(Some).ok_or(Refusal::BadFloor),
    }
}

/// Запомнить поставленную версию. Вниз запись не идёт.
pub fn raise_floor(path: &Path, version: &Version) -> Result<(), Refusal> {
    if read_floor(path)?.is_some_and(|old| old >= *version) {
        return Ok(());
    }
    let next = path.with_extension("new");
    let write = || -> io::Result<()> {
        let mut file = File::create(&next)?;
        writeln!(file, "{version}")?;
        file.sync_all()?;
        fs::rename(&next, path)?;
        File::open(path.parent().unwrap_or(Path::new(".")))?.sync_all()
    };
    write().map_err(|_| Refusal::BadFloor)
}

/// Папка с пакетом из системной настройки. Файл должен принадлежать `owner`
/// (в системе это root) и не быть открытым на запись остальным.
pub fn source(config: &Path, owner: u32) -> Result<PathBuf, Refusal> {
    let meta = fs::symlink_metadata(config).map_err(|_| Refusal::BadSource)?;
    if meta.uid() != owner || meta.mode() & 0o022 != 0 {
        return Err(Refusal::BadSource);
    }
    let text = small(config, SMALL).and_then(|b| String::from_utf8(b).ok()).ok_or(Refusal::BadSource)?;
    let mut lines = text.lines().filter(|l| !l.is_empty() && !l.starts_with('#'));
    match (lines.next().and_then(|l| l.strip_prefix("source=")), lines.next()) {
        (Some(dir), None) if dir.starts_with('/') => Ok(PathBuf::from(dir)),
        _ => Err(Refusal::BadSource),
    }
}
