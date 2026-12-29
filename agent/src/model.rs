//! Какая модель стоит и хватает ли ей памяти. Описание лежит рядом с весами.

use crate::wire::State;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Deserialize)]
struct Manifest {
    name: String,
    file: String,
    size_bytes: u64,
    min_ram_mb: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Model {
    pub name: String,
    pub weights: PathBuf,
}

fn total_ram_mb(meminfo: &str) -> u64 {
    let kib = meminfo.lines().find_map(|l| l.strip_prefix("MemTotal:")?.trim().split(' ').next()?.parse::<u64>().ok());
    kib.unwrap_or(0) / 1024
}

fn check(dir: &Path, ram_mb: u64) -> Result<Model, State> {
    let text = fs::read(dir.join("model.json")).map_err(|_| State::NoModel)?;
    let m: Manifest = serde_json::from_slice(&text).map_err(|_| State::NoModel)?;
    // Имя без папок: описание не должно увести за пределы каталога моделей.
    if Path::new(&m.file).file_name() != Some(m.file.as_ref()) {
        return Err(State::NoModel);
    }
    let weights = dir.join(&m.file);
    // Хеш сверяет тот, кто ставит модель. Здесь хватает размера: он ловит недокачанный файл.
    if fs::metadata(&weights).map(|f| f.len()).unwrap_or(0) != m.size_bytes {
        return Err(State::NoModel);
    }
    if ram_mb < m.min_ram_mb {
        return Err(State::LowMemory);
    }
    Ok(Model { name: m.name, weights })
}

pub fn find(dir: &Path) -> Result<Model, State> {
    check(dir, total_ram_mb(&fs::read_to_string("/proc/meminfo").unwrap_or_default()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str, manifest: &str, weights: &[u8]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("agos-model-{}-{name}", std::process::id()));
        fs::create_dir_all(&d).unwrap();
        fs::write(d.join("model.json"), manifest).unwrap();
        fs::write(d.join("w.gguf"), weights).unwrap();
        d
    }

    const GOOD: &str = r#"{"name":"M","file":"w.gguf","size_bytes":3,"min_ram_mb":1000}"#;

    #[test]
    fn finds_model() {
        let d = dir("ok", GOOD, b"abc");
        assert_eq!(check(&d, 1000), Ok(Model { name: "M".into(), weights: d.join("w.gguf") }));
        assert_eq!(check(&d, 999), Err(State::LowMemory));
    }

    #[test]
    fn half_downloaded_or_missing_is_no_model() {
        assert_eq!(check(&dir("half", GOOD, b"ab"), 9999), Err(State::NoModel));
        assert_eq!(check(Path::new("/nonexistent"), 9999), Err(State::NoModel));
    }

    #[test]
    fn weights_stay_in_their_directory() {
        for file in ["../w.gguf", "/etc/passwd", "..", ""] {
            let m = GOOD.replace("w.gguf", file);
            assert_eq!(check(&dir("path", &m, b"abc"), 9999), Err(State::NoModel), "{file}");
        }
    }

    #[test]
    fn shipped_manifest_is_readable() {
        let m: Manifest = serde_json::from_str(include_str!("../model.json")).unwrap();
        assert!(m.file.ends_with(".gguf") && m.size_bytes > 1 << 30);
    }

    #[test]
    fn reads_meminfo() {
        assert_eq!(total_ram_mb("MemTotal:        4096000 kB\nMemFree: 1 kB\n"), 4000);
        assert_eq!(total_ram_mb(""), 0);
    }
}
