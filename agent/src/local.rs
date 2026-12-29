//! Выбор локальной модели под железо (ADR 0032): список, правило подбора и разговор со службой `agos-models`.
//! Файл общий с экраном, поэтому зависит только от serde.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

pub const SOCKET: &str = "/run/agos/models.sock";
/// Список из образа. Менять его может только обновление системы.
pub const CATALOG: &str = "/usr/share/agos/llm-models.json";
/// Скачанные модели: по папке на модель и `choice` с её именем. Пишет только `agos-models`.
pub const EXTRA: &str = "/var/agos/models/extra";
/// Те же папки, но в оперативной памяти: на диске места нет, а память свободна. После выключения пусто.
pub const MEMORY: &str = "/run/agos-models";
/// Что работает сейчас. Пишет `agos-llm`, после перезагрузки файла нет.
pub const RUNNING: &str = "/run/agos/llm.json";
/// Выбор «без модели»: свой ИИ выключен, памяти не занимает.
pub const NONE: &str = "none";
/// Замеры на этом компьютере по моделям. Пишет `agos-llm` (ADR 0053).
pub const MEASURED: &str = "/var/agos/models/measured.json";
/// Медленнее этого разговаривать мучительно: такую модель AgOS сама не советует.
pub const SLOW: f32 = 3.0;
/// Модель из образа.
pub const BUILT_IN: &str = "Qwen3.5 2B";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Model {
    pub id: String,
    pub name: String,
    pub about: String,
    /// Адрес закреплён на версию файла, иначе сумма однажды не сойдётся.
    pub source: String,
    pub file: String,
    pub size_bytes: u64,
    pub sha256: String,
    pub license: String,
    pub min_ram_mb: u64,
    pub min_cores: usize,
}

/// От слабой к сильной. Модель без записанной суммы не предлагается.
pub fn catalog() -> Vec<Model> {
    whole(&fs::read_to_string(CATALOG).unwrap_or_default())
}

fn whole(text: &str) -> Vec<Model> {
    let all: Vec<Model> = serde_json::from_str(text).unwrap_or_default();
    let plain = |s: &str| !s.is_empty() && !s.starts_with('.') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    let good = |m: &Model| plain(&m.id) && plain(&m.file) && m.sha256.len() == 64 && m.size_bytes > 0 && m.source.starts_with("https://");
    all.into_iter().filter(good).collect()
}

/// Место модели в папке `home`: `EXTRA` или `MEMORY`. Проверенный файл носит своё имя, недокачанный кончается на `.partial`.
pub fn place(home: &str, m: &Model) -> PathBuf {
    Path::new(home).join(&m.id).join(&m.file)
}

/// Скачанная и проверенная модель. Та, что на диске, важнее.
pub fn weights(m: &Model) -> Option<PathBuf> {
    [EXTRA, MEMORY].map(|home| place(home, m)).into_iter().find(|p| fs::metadata(p).is_ok_and(|f| f.len() == m.size_bytes))
}

pub fn ready(m: &Model) -> bool {
    weights(m).is_some()
}

/// Что модель заняла и как быстро отвечала здесь на самом деле.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Measured {
    /// Пусто: встроенная.
    pub id: String,
    /// Оперативная память и память видеокарты вместе.
    pub memory_mb: u64,
    /// При каком окне замерено.
    pub context: u32,
    /// Токенов в секунду.
    pub speed: f32,
    /// Пусто: считал процессор.
    pub gpu: String,
}

pub fn measured() -> Vec<Measured> {
    fs::read_to_string(MEASURED).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Сколько памяти модель займёт примерно, пока её здесь не замеряли: файл, окно разговора и сам движок.
pub fn guess_mb(m: &Model) -> u64 {
    (m.size_bytes >> 20) * 23 / 20 + 500
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Computer {
    pub ram_mb: u64,
    pub cores: usize,
    pub free_mb: u64,
}

impl Computer {
    pub fn look() -> Computer {
        let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
        Computer { ram_mb: ram_mb(&read("/proc/meminfo")), cores: cores(&read("/proc/cpuinfo")), free_mb: 0 }
    }

    pub fn fits(&self, m: &Model) -> bool {
        self.ram_mb >= m.min_ram_mb
    }

    /// Можно ли держать файл модели прямо в памяти: он займёт не больше двух пятых.
    /// Движок читает его на месте, второй копии нет. Столько же отведено папке `MEMORY`.
    pub fn holds(&self, m: &Model) -> bool {
        self.fits(m) && m.size_bytes >> 20 <= self.ram_mb * 2 / 5
    }

    /// Окно модели в токенах: сколько разговора она видит сразу.
    pub fn context(&self) -> u32 {
        match self.ram_mb {
            0..7500 => 4096,
            7500..15000 => 16384,
            _ => 32768,
        }
    }

    /// Самая сильная модель, которой хватит и памяти, и ядер. Нет такой: хватит встроенной.
    pub fn best<'a>(&self, all: &'a [Model], measured: &[Measured]) -> Option<&'a Model> {
        let slow = |m: &Model| measured.iter().any(|x| x.id == m.id && x.speed > 0.0 && x.speed < SLOW);
        all.iter().rev().find(|m| self.fits(m) && self.cores >= m.min_cores && !slow(m))
    }
}

fn ram_mb(meminfo: &str) -> u64 {
    let kib = meminfo.lines().find_map(|l| l.strip_prefix("MemTotal:")?.trim().split(' ').next()?.parse::<u64>().ok());
    kib.unwrap_or(0) / 1024
}

/// Память процесса из `/proc/ЧИСЛО/status`.
pub fn resident_mb(status: &str) -> u64 {
    let kib = status.lines().find_map(|l| l.strip_prefix("VmRSS:")?.trim().split(' ').next()?.parse::<u64>().ok());
    kib.unwrap_or(0) / 1024
}

/// Настоящие ядра, а не потоки: второй поток ядра счёт модели почти не ускоряет.
fn cores(cpuinfo: &str) -> usize {
    let value = |block: &str, name: &str| block.lines().find_map(|l| l.strip_prefix(name)?.split_once(':').map(|(_, v)| v.trim().to_string()));
    let blocks: Vec<&str> = cpuinfo.split("\n\n").filter(|b| b.contains("processor")).collect();
    let real: std::collections::BTreeSet<_> = blocks.iter().filter_map(|b| Some((value(b, "physical id")?, value(b, "core id")?))).collect();
    if real.is_empty() { blocks.len() } else { real.len() }
}

/// Что работает на самом деле.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Running {
    /// Что было выбрано при запуске. Пусто: встроенная.
    pub choice: String,
    pub name: String,
    /// Токенов в секунду. Ноль: ещё не измерено.
    pub speed: f32,
    /// Выбранная не запустилась, работает встроенная.
    pub fell: bool,
    /// Имя видеокарты, если считает она. Пусто: процессор.
    pub gpu: String,
    /// Выученная надстройка, с которой модель не запустилась (ADR 0039).
    pub broken_lora: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    State,
    /// Скачать, проверить и включить.
    Get { id: String },
    /// Бросить скачивание. Скачанная часть остаётся и пригодится.
    Stop,
    /// Пусто: встроенная.
    Use { id: String },
    Remove { id: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Loading {
    pub id: String,
    pub got: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub computer: Computer,
    pub models: Vec<Model>,
    pub measured: Vec<Measured>,
    /// Уже скачаны и проверены.
    pub ready: Vec<String>,
    /// Для них на диске нет места, но хватит памяти: до выключения.
    pub memory: Vec<String>,
    /// Для них нет места ни на диске, ни в памяти.
    pub homeless: Vec<String>,
    /// Пусто: лучше встроенной здесь ничего нет.
    pub best: String,
    pub choice: String,
    pub running: Running,
    pub loading: Option<Loading>,
    /// Что не вышло, словами для человека.
    pub trouble: String,
}

/// Пусто: встроенная.
pub fn choice() -> String {
    fs::read_to_string(Path::new(EXTRA).join("choice")).unwrap_or_default().trim().into()
}

/// Файл могли застать недописанным, тогда ответ пустой.
pub fn running() -> Running {
    fs::read_to_string(RUNNING).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(id: &str, ram: u64, cores: usize) -> Model {
        Model { id: id.into(), name: id.into(), about: String::new(), source: "https://x/".into(), file: "w.gguf".into(), size_bytes: 1, sha256: "0".repeat(64), license: String::new(), min_ram_mb: ram, min_cores: cores }
    }

    #[test]
    fn best_for_the_computer() {
        let all = [model("4b", 7000, 2), model("9b", 14000, 6), model("35b", 30000, 6)];
        let best = |ram_mb, cores| Computer { ram_mb, cores, ..Computer::default() }.best(&all, &[]).map(|m| m.id.clone());
        assert_eq!(best(4000, 8), None);
        assert_eq!(best(7800, 4).as_deref(), Some("4b"));
        assert_eq!(best(15800, 4).as_deref(), Some("4b"), "на четырёх ядрах 9B слишком медленная");
        assert_eq!(best(15800, 8).as_deref(), Some("9b"));
        assert_eq!(best(31800, 8).as_deref(), Some("35b"));
    }

    #[test]
    fn measured_speed_and_memory() {
        let all = [model("4b", 7000, 2), model("9b", 14000, 6)];
        let here = Computer { ram_mb: 23900, cores: 8, ..Computer::default() };
        let nine = |speed| [Measured { id: "9b".into(), speed, ..Measured::default() }];
        assert_eq!(here.best(&all, &nine(12.0)).map(|m| m.id.as_str()), Some("9b"));
        assert_eq!(here.best(&all, &nine(1.5)).map(|m| m.id.as_str()), Some("4b"), "слишком медленную не советуем");
        assert_eq!(here.best(&all, &nine(0.0)).map(|m| m.id.as_str()), Some("9b"), "ещё не замерена");
        assert_eq!(guess_mb(&Model { size_bytes: 5_966_095_584, ..model("9b", 14000, 6) }), 7042);
    }

    #[test]
    fn big_memory_works() {
        let c = |ram_mb| Computer { ram_mb, ..Computer::default() };
        assert_eq!([3900, 7800, 15800, 23900].map(|m| c(m).context()), [4096, 16384, 32768, 32768]);
        let nine = Model { size_bytes: 5_966_095_584, ..model("9b", 14000, 6) };
        assert!(c(23900).holds(&nine) && c(15800).holds(&nine));
        assert!(!c(13900).holds(&nine), "самой модели мало памяти");
        assert!(!c(23900).holds(&Model { size_bytes: 16_800_000_000, ..nine }), "системе не останется");
    }

    #[test]
    fn counts_real_cores() {
        let cpu = "processor\t: 0\nphysical id\t: 0\ncore id\t\t: 0\n\nprocessor\t: 1\nphysical id\t: 0\ncore id\t\t: 0\n\nprocessor\t: 2\nphysical id\t: 0\ncore id\t\t: 1\n";
        assert_eq!(cores(cpu), 2);
        assert_eq!(cores("processor\t: 0\n\nprocessor\t: 1\n"), 2);
        assert_eq!(ram_mb("MemTotal:       16000000 kB\n"), 15625);
    }

    #[test]
    fn only_checked_models_are_offered() {
        let line = |m: &Model| serde_json::to_string(&[m]).unwrap();
        let good = model("4b", 1, 1);
        assert_eq!(whole(&line(&good)).len(), 1);
        let bad: [fn(&mut Model); 5] = [|m| m.sha256.clear(), |m| m.source = "http://x/".into(), |m| m.file = "../w.gguf".into(), |m| m.id = "..".into(), |m| m.size_bytes = 0];
        for spoil in bad {
            let mut m = good.clone();
            spoil(&mut m);
            assert!(whole(&line(&m)).is_empty(), "{m:?}");
        }
        assert!(whole("мусор").is_empty());
    }

    #[test]
    fn shipped_list() {
        let all: Vec<Model> = serde_json::from_str(include_str!("../models.json")).unwrap();
        assert!(all.windows(2).all(|w| w[0].min_ram_mb < w[1].min_ram_mb));
        for m in &all {
            assert_eq!(m.sha256.is_empty(), m.source.is_empty(), "{}: сумма и адрес записываются вместе", m.id);
        }
    }
}
