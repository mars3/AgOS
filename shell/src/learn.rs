//! Самообучение модели (ADR 0036): разговор со службой `agos-learn` и слова для человека.

#[path = "../../agent/src/learn.rs"]
#[allow(dead_code)]
mod shared;

pub use shared::{Ask, Phase, View};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub fn ask(what: Ask) -> Result<View, String> {
    let talk = || -> std::io::Result<View> {
        let mut s = UnixStream::connect(shared::SOCKET)?;
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        writeln!(s, "{}", serde_json::to_string(&what)?)?;
        let mut line = String::new();
        BufReader::new(s).read_line(&mut line)?;
        Ok(serde_json::from_str(&line)?)
    };
    talk().map_err(|_| "Служба самообучения не отвечает".into())
}

pub fn headline(s: &View) -> String {
    match s.phase {
        _ if s.paused => format!("Обучение ждёт, готово {}%", s.percent),
        Phase::Prepare => "Собираю примеры".into(),
        Phase::Train => format!("Учусь, готово {}%", s.percent),
        Phase::Exam => "Проверяю, стала ли модель лучше".into(),
        Phase::Rest if s.learned_at > 0 => format!("Модель выучила ваши примеры: {}", s.lessons),
        Phase::Rest if s.on => "Модель копит примеры".into(),
        Phase::Rest => "Модель не учится на ваших разговорах".into(),
    }
}

pub fn details(s: &View) -> String {
    match () {
        () if s.paused => "Продолжу, когда компьютер освободится и будет на зарядке".into(),
        () if s.phase != Phase::Rest => "Компьютером можно пользоваться, обучение уступает".into(),
        () if !s.on => "Если включить, модель будет учиться на удачных ответах и ваших поправках. Всё остаётся на этом компьютере".into(),
        () if s.ready < s.need => format!("Примеров {} из {}. Учится сама, когда компьютер свободен и на зарядке", s.ready, s.need),
        () => format!("Примеров {}. Учится сама, когда компьютер свободен и на зарядке", s.ready),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_a_person() {
        let mut s = View { need: 40, ready: 12, ..View::default() };
        assert_eq!(headline(&s), "Модель не учится на ваших разговорах");
        s.on = true;
        assert!(details(&s).starts_with("Примеров 12 из 40"));
        (s.phase, s.percent) = (Phase::Train, 30);
        assert_eq!(headline(&s), "Учусь, готово 30%");
        s.paused = true;
        assert_eq!(headline(&s), "Обучение ждёт, готово 30%");
        assert_eq!(serde_json::to_string(&Ask::On(true)).unwrap(), r#"{"on":true}"#);
    }
}
