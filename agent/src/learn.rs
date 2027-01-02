//! Самообучение модели (ADR 0043): что служба `agos-learn` говорит экрану и какую надстройку берёт `agos-llm`.
//! Файл общий с экраном, поэтому зависит только от serde.

use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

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

/// Обученный слой больше этого не бывает: ранг 8 у 2B занимает около мегабайта.
pub const MAX_LAYER: u64 = 64 << 20;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    State,
    /// Прикладывать слой к модели или нет. Файл остаётся.
    On(bool),
    /// Пара, которую человек написал сам.
    Add { ask: String, answer: String },
    /// Убрать пару из списка. Разговор остаётся.
    Skip(u64),
    /// Подключённый ИИ предлагает пару. Учить на ней будут, только когда человек примет.
    Offer { ask: String, answer: String, by: String },
    /// Человек принимает предложенную пару. Ноль: все.
    Accept(u64),
    /// Изменить указания, навыки, температуру и длину ответа.
    Harness(super::harness::Change),
    /// Вернуть прежние указания и навыки.
    HarnessBack,
    /// Отдать примеры для программы обучения.
    Pack,
    /// Принять слой: следом идёт столько байтов файла.
    Bring(u64),
    /// Прервать проверку принесённого слоя.
    Stop,
    /// Поменять местами слой и предыдущий.
    Back,
    /// Стереть всё выученное.
    Reset,
}

/// Просьба и ответ, который человек признал верным.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pair {
    pub id: u64,
    pub ask: String,
    pub answer: String,
    /// На этой паре не учат, а проверяют.
    pub check: bool,
    /// Кто предложил. Пусто: сам человек.
    pub by: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    /// Слой приложен к модели.
    pub on: bool,
    /// Слой есть на диске, включён он или нет.
    pub learned_at: u64,
    pub lessons: usize,
    /// Есть предыдущий слой.
    pub back: bool,
    pub pairs: Vec<Pair>,
    /// Пары от подключённых ИИ, которые человек ещё не принял.
    pub offered: Vec<Pair>,
    pub harness: super::harness::Harness,
    pub need: usize,
    /// Идёт проверка принесённого слоя.
    pub exam: bool,
    /// Чем кончилось последнее дело, словами для человека.
    pub last: String,
    pub trouble: String,
    /// Ответ на `Pack`: содержимое файла с примерами.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub pack: String,
}

/// Вопрос службе от человека: команды `agos` или окна. `file`: байты слоя для `Bring`.
pub fn call(ask: &Ask, file: &[u8]) -> io::Result<View> {
    call_at(SOCKET.as_ref(), ask, file)
}

pub fn call_at(socket: &Path, ask: &Ask, file: &[u8]) -> io::Result<View> {
    let mut s = UnixStream::connect(socket)?;
    // Набор примеров складывает сама модель, это не мгновенно.
    s.set_read_timeout(Some(Duration::from_secs(if matches!(ask, Ask::Pack) { 180 } else { 20 })))?;
    writeln!(s, "{}", serde_json::to_string(ask)?)?;
    // Отказ приходит раньше, чем служба дочитает файл: он важнее ошибки записи.
    let sent = s.write_all(file);
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line)?;
    sent?;
    Ok(serde_json::from_str(&line)?)
}

/// Папка обучения в домашней папке человека.
pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_else(|| "/home/agos".into())).join("Обучение")
}

/// Складывает в папку примеры и программу обучения. Дальше её запускает человек, здесь или на другом компьютере.
pub fn pack(dir: &Path) -> Result<View, String> {
    let mut v = call(&Ask::Pack, &[]).map_err(|_| SILENT)?;
    let text = std::mem::take(&mut v.pack);
    if text.is_empty() {
        return Ok(v);
    }
    let put = || {
        fs::create_dir_all(dir)?;
        // Слой от прошлого набора больше не подойдёт.
        let _ = fs::remove_file(dir.join("layer.gguf"));
        fs::copy("/usr/share/agos/learn.py", dir.join("learn.py"))?;
        fs::write(dir.join("pairs.jsonl"), text)
    };
    put().map_err(|e: io::Error| format!("Папка «Обучение» не записалась: {e}"))?;
    Ok(v)
}

pub fn bring(file: &Path) -> Result<View, String> {
    let size = fs::metadata(file).map_err(|_| format!("Нет файла {}", file.display()))?.len();
    if size > MAX_LAYER {
        return Err("Это не слой: файл слоя весит около мегабайта".into());
    }
    let bytes = fs::read(file).map_err(|e| format!("Файл не прочитался: {e}"))?;
    call(&Ask::Bring(bytes.len() as u64), &bytes).map_err(|_| SILENT.into())
}

pub const PACKED: &str = "Папка «Обучение» готова. Перенесите её на компьютер с Windows, Linux или macOS, где свободно 14 ГБ памяти, и запустите там: uv run learn.py. Появится layer.gguf, верните его в эту же папку";
pub const SILENT: &str = "Служба обучения не отвечает";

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
