//! Видеокарта для локальной модели (ADR 0036): какую брать и не уронила ли она компьютер в прошлый раз.
//!
//! `llama-server` видит карту через Vulkan. Процессор годится всегда, поэтому сомнительную карту лучше пропустить.

use std::ffi::CString;
use std::fs::{File, OpenOptions};
use std::io::{Read, Result, Seek, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

/// Меньше этого не войдёт и пара слоёв вместе с рабочей памятью.
const MIN_FREE_MB: u64 = 1200;
/// Два неудачных запуска подряд: карту больше не пробуем.
const TRIES: usize = 2;

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    /// Как её зовёт `llama-server`: `Vulkan0`.
    pub id: String,
    pub name: String,
    pub free_mb: u64,
}

/// Лучшая карта этого компьютера.
pub fn find() -> Option<Gpu> {
    // Сломанный драйвер может и зависнуть.
    let mut c = Command::new("timeout");
    c.args(["-s", "KILL", "60", "/usr/bin/llama-server", "--list-devices"]).env_clear().env("HOME", "/var/empty").env("PATH", "/usr/bin:/bin").current_dir("/").stdin(Stdio::null());
    let out = c.output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    devices(&text).into_iter().inspect(|g| println!("agos-llm: видеокарта {} {}, свободно {} МиБ", g.id, g.name, g.free_mb)).filter(good).max_by_key(|g| g.free_mb)
}

/// Строки вида `Vulkan0: NVIDIA GeForce GTX 1050 (2048 MiB, 1900 MiB free)`.
fn devices(text: &str) -> Vec<Gpu> {
    let one = |l: &str| {
        let (id, rest) = l.trim().split_once(": ")?;
        let (name, memory) = rest.rsplit_once(" (")?;
        let free = memory.strip_suffix(" MiB free)")?.rsplit(' ').next()?.parse().ok()?;
        id.starts_with("Vulkan").then(|| Gpu { id: id.into(), name: name.into(), free_mb: free })
    };
    text.lines().filter_map(one).collect()
}

fn good(g: &Gpu) -> bool {
    let has = |words: &[&str]| words.iter().any(|w| g.name.contains(w));
    // Рисование процессором притворяется картой.
    let fake = has(&["llvmpipe", "SwiftShader"]);
    // Встроенная берёт ту же память, что и процессор, и модель не ускорит.
    let built_in = g.name.starts_with("Intel") && !has(&["Arc"]) || has(&["AMD Radeon Graphics", "Vega"]);
    // До Turing карта с открытым драйвером навсегда остаётся на самых низких частотах: NVIDIA не дала прошивку.
    let slow = has(&["NVK GK", "NVK GM", "NVK GP", "NVK GV"]);
    g.free_mb >= MIN_FREE_MB && !fake && !built_in && !slow
}

/// Группы, которым открыты узлы видеокарт.
pub fn groups() -> Vec<u32> {
    let id = |name: &str| {
        let name = CString::new(name).ok()?;
        // SAFETY: строка с нулём на конце, ответ читается сразу. Поток здесь один.
        unsafe { libc::getgrnam(name.as_ptr()).as_ref().map(|g| g.gr_gid) }
    };
    ["video", "render"].into_iter().filter_map(id).collect()
}

/// Неудачные запуски подряд. Лежат на диске: карта могла повесить весь компьютер.
pub struct Tries(File);

impl Tries {
    /// Каталог принадлежит root, поэтому файл открывается, пока права есть.
    pub fn open(path: PathBuf) -> Result<Tries> {
        OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o644).open(path).map(Tries)
    }

    fn lines(&mut self) -> Vec<String> {
        let mut text = String::new();
        let _ = self.0.rewind().and_then(|()| (&self.0).take(4096).read_to_string(&mut text));
        text.lines().map(Into::into).collect()
    }

    fn write(&mut self, text: &str) {
        let done = self.0.set_len(0).and_then(|()| self.0.rewind()).and_then(|()| self.0.write_all(text.as_bytes())).and_then(|()| self.0.sync_all());
        if let Err(e) = done {
            eprintln!("agos-llm: {e}");
        }
    }

    /// Другой драйвер даёт карте другое имя, и попытки начинаются заново.
    pub fn hopeless(&mut self, card: &str) -> bool {
        self.lines().iter().filter(|l| *l == card).count() >= TRIES
    }

    pub fn begin(&mut self, card: &str) {
        let mut all: Vec<String> = self.lines().into_iter().filter(|l| l == card).collect();
        all.push(card.into());
        self.write(&(all.join("\n") + "\n"));
    }

    /// Карта справилась или была ни при чём.
    pub fn forget(&mut self) {
        self.write("");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list() {
        let text = "Available devices:\n  Vulkan0: Intel(R) HD Graphics 630 (KBL GT2) (17954 MiB, 16000 MiB free)\n  Vulkan1: NVIDIA GeForce GTX 1050 (2048 MiB, 1900 MiB free)\n";
        let all = devices(text);
        assert_eq!(all[0].name, "Intel(R) HD Graphics 630 (KBL GT2)");
        assert_eq!(all[1], Gpu { id: "Vulkan1".into(), name: "NVIDIA GeForce GTX 1050".into(), free_mb: 1900 });
        assert!(devices("  (none)\n").is_empty());
    }

    #[test]
    fn doubtful_cards_are_skipped() {
        let ok = |name: &str, free_mb| good(&Gpu { id: "Vulkan0".into(), name: name.into(), free_mb });
        assert!(ok("NVIDIA GeForce GTX 1050", 1900) && ok("NVIDIA GeForce RTX 3060 (NVK GA106)", 11000) && ok("AMD Radeon RX 6600 (RADV NAVI23)", 8000) && ok("Intel(R) Arc(tm) A770 Graphics (DG2)", 16000));
        assert!(!ok("NVIDIA GeForce GTX 1050 (NVK GP107)", 1900), "открытый драйвер не меняет частоты");
        assert!(!ok("llvmpipe (LLVM 22.1.0, 256 bits)", 9000) && !ok("Intel(R) HD Graphics 630 (KBL GT2)", 16000) && !ok("NVIDIA GeForce GTX 1050", 900));
    }

    #[test]
    fn two_failures_are_enough() {
        let path = std::env::temp_dir().join(format!("agos-gpu-{}", std::process::id()));
        let mut t = Tries::open(path.clone()).unwrap();
        t.begin("A");
        assert!(!t.hopeless("A"));
        t.begin("A");
        let mut t = Tries::open(path.clone()).unwrap();
        assert!(t.hopeless("A") && !t.hopeless("B"), "помнит после перезапуска");
        t.forget();
        assert!(!t.hopeless("A"));
        std::fs::remove_file(path).unwrap();
    }
}
