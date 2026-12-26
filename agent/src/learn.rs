//! Самообучение модели (ADR 0039): что служба `agos-learn` говорит экрану и какую надстройку берёт `agos-llm`.
//! Файл общий с экраном, поэтому зависит только от serde.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const SOCKET: &str = "/run/agos/learn.sock";
/// Надстройки (LoRA). Пишет `agos-learn`, читает `agos-llm`, остальным папка закрыта.
pub const LORA: &str = "/var/agos/models/lora";

/// Включённая надстройка. Сама модель на диске не меняется никогда.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Active {
    pub file: String,
    /// Файл модели, для которого надстройка выучена. К другой она не подходит.
    pub base: String,
    /// Когда выучена, секунды с 1970 года.
    pub at: u64,
    /// Номера разговоров, на которых выучена: забыл человек, забывает и модель.
    pub lessons: Vec<u64>,
}

fn plain(name: &str) -> bool {
    name.ends_with(".gguf") && !name.starts_with('.') && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

pub fn active(dir: &Path) -> Option<Active> {
    let a: Active = serde_json::from_slice(&fs::read(dir.join("active.json")).ok()?).ok()?;
    plain(&a.file).then_some(a)
}

/// Надстройка к этой модели, если она включена и файл на месте.
pub fn adapter(dir: &Path, weights: &Path) -> Option<PathBuf> {
    let a = active(dir)?;
    let file = dir.join(&a.file);
    (weights.file_name()? == a.base.as_str() && file.is_file()).then_some(file)
}

/// Включает надстройку или, без неё, возвращает модель, какой она пришла с AgOS.
pub fn switch(dir: &Path, to: Option<&Active>) -> io::Result<()> {
    let path = dir.join("active.json");
    let Some(to) = to else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    let new = dir.join("active.new");
    fs::write(&new, serde_json::to_vec(to)?)?;
    fs::File::open(&new)?.sync_all()?;
    fs::rename(new, path)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    State,
    /// Разрешить или запретить учиться на разговорах.
    On(bool),
    /// Учиться сейчас, не дожидаясь простоя.
    Now,
    /// Прервать начатое обучение. Включённая надстройка остаётся.
    Stop,
    /// Вернуть предыдущую надстройку, а если её не было, исходную модель.
    Back,
    /// Стереть всё выученное.
    Reset,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    #[default]
    Rest,
    Prepare,
    Train,
    Exam,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub on: bool,
    /// Сколько примеров годится сейчас и сколько их нужно для первого обучения.
    pub ready: usize,
    pub need: usize,
    pub phase: Phase,
    /// Обучение стоит: компьютер занят или работает от батареи.
    pub paused: bool,
    pub percent: u8,
    /// Когда выучена включённая надстройка. Ноль: работает исходная модель.
    pub learned_at: u64,
    pub lessons: usize,
    /// Есть куда возвращаться.
    pub back: bool,
    /// Чем кончилось последнее обучение, словами для человека.
    pub last: String,
    pub trouble: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adapter_fits_only_its_model() {
        let dir = std::env::temp_dir().join(format!("agos-lora-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let weights = Path::new("/m/qwen.gguf");
        assert_eq!(adapter(&dir, weights), None);
        let mut a = Active { file: "a1.gguf".into(), base: "qwen.gguf".into(), at: 1, lessons: vec![5] };
        switch(&dir, Some(&a)).unwrap();
        assert_eq!(adapter(&dir, weights), None, "файла ещё нет");
        fs::write(dir.join("a1.gguf"), "x").unwrap();
        assert_eq!(adapter(&dir, weights), Some(dir.join("a1.gguf")));
        assert_eq!(adapter(&dir, Path::new("/m/other.gguf")), None);
        for file in ["../a1.gguf", ".gguf", "a1", "/etc/a.gguf"] {
            a.file = file.into();
            switch(&dir, Some(&a)).unwrap();
            assert_eq!(active(&dir), None, "{file}");
        }
        switch(&dir, None).unwrap();
        switch(&dir, None).unwrap();
        assert_eq!(active(&dir), None);
    }
}
