//! Локальная модель под этот компьютер (ADR 0032): разговор со службой `agos-models`.

#[path = "../../agent/src/local.rs"]
#[allow(dead_code)]
mod shared;

pub use shared::{Ask, BUILT_IN, Model, NONE, Running, SLOW, View, guess_mb, running};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub fn ask(what: &Ask) -> Result<View, String> {
    let talk = || -> std::io::Result<View> {
        let mut s = UnixStream::connect(shared::SOCKET)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        writeln!(s, "{}", serde_json::to_string(what)?)?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    talk().map_err(|_| "Служба моделей не отвечает".into())
}

/// Гигабайты словами: 5,7 ГБ.
pub fn gb(bytes: u64) -> String {
    format!("{:.1} ГБ", bytes as f64 / 1e9).replace('.', ",")
}

/// Что работает сейчас, одной строкой для панели.
pub fn note(r: &Running) -> String {
    if r.choice == NONE {
        return "Модель выключена".into();
    }
    let name = if r.name.is_empty() { BUILT_IN } else { &r.name };
    let by = if r.gpu.is_empty() { "" } else { " на видеокарте" };
    if r.speed > 0.0 { format!("{name}{by}, {:.0} ток/с", r.speed) } else { format!("{name}, без интернета, бесплатно") }
}

/// Модель сильнее той, что включена, если этому компьютеру она по силам.
pub fn better() -> Option<Model> {
    let now = ask(&Ask::State).ok()?;
    stronger(&now).cloned()
}

fn stronger(now: &View) -> Option<&Model> {
    let place = |id: &str| now.models.iter().position(|m| m.id == id);
    // Выключил человек сам: уговаривать незачем.
    let best = place(&now.best).filter(|_| now.loading.is_none() && now.choice != NONE)?;
    place(&now.choice).is_none_or(|on| on < best).then(|| &now.models[best])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words() {
        assert_eq!(gb(5_680_000_000), "5,7 ГБ");
        assert_eq!(note(&Running::default()), "Qwen3.5 2B, без интернета, бесплатно");
        assert_eq!(note(&Running { name: "Qwen3.5 9B".into(), speed: 6.4, ..Running::default() }), "Qwen3.5 9B, 6 ток/с");
        assert_eq!(note(&Running { speed: 31.0, gpu: "NVIDIA".into(), ..Running::default() }), "Qwen3.5 2B на видеокарте, 31 ток/с");
    }

    #[test]
    fn advice_is_only_upwards() {
        let model = |id: &str| Model { id: id.into(), name: id.into(), about: String::new(), source: String::new(), file: String::new(), size_bytes: 1, sha256: String::new(), license: String::new(), min_ram_mb: 1, min_cores: 1 };
        let view = |choice: &str| View { models: ["4b", "9b", "35b"].map(model).into(), best: "9b".into(), choice: choice.into(), ..View::default() };
        let name = |v: &View| stronger(v).map(|m| m.id.clone());
        assert_eq!(["", "4b", "9b", "35b"].map(|c| name(&view(c))), [Some("9b".into()), Some("9b".into()), None, None]);
        assert_eq!(name(&View { best: String::new(), ..view("") }), None);
        assert_eq!(name(&view(NONE)), None);
        assert_eq!(note(&Running { choice: NONE.into(), ..Running::default() }), "Модель выключена");
    }
}
