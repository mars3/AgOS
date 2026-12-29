//! Обучение модели (ADR 0043): разговор со службой `agos-learn` и слова для человека.

#[path = "../../agent/src/learn.rs"]
#[allow(dead_code)]
mod shared;

#[path = "../../agent/src/harness.rs"]
#[allow(dead_code)]
pub mod harness;

pub use shared::{Ask, PACKED, Pair, View, bring, folder, pack};

pub fn ask(what: &Ask) -> Result<View, String> {
    shared::call(what, &[]).map_err(|_| shared::SILENT.into())
}

pub fn headline(s: &View) -> String {
    match (s.exam, s.learned_at > 0, s.on) {
        (true, ..) => "Проверяю, стала ли модель лучше".into(),
        (_, false, _) => "Модель ещё ничему у вас не училась".into(),
        (_, _, true) => format!("Модель выучила ваши примеры: {}", s.lessons),
        _ => "Выученное выключено, работает прежняя модель".into(),
    }
}

pub fn details(s: &View) -> String {
    match s.pairs.len() {
        _ if s.exam => "Несколько минут. Компьютером можно пользоваться".into(),
        n if n < s.need => format!("Верных пар {n} из {}. Пара появляется, когда вы говорите ИИ «верно» после ответа", s.need),
        n => format!("Верных пар {n}. Обучение начинаете только вы"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_for_a_person() {
        let mut s = View { need: 40, pairs: vec![Pair::default(); 12], ..View::default() };
        assert_eq!(headline(&s), "Модель ещё ничему у вас не училась");
        assert!(details(&s).starts_with("Верных пар 12 из 40"));
        (s.learned_at, s.lessons) = (1, 50);
        assert_eq!(headline(&s), "Выученное выключено, работает прежняя модель");
        s.on = true;
        assert_eq!(headline(&s), "Модель выучила ваши примеры: 50");
        s.exam = true;
        assert!(details(&s).starts_with("Несколько минут"));
        assert_eq!(serde_json::to_string(&Ask::On(true)).unwrap(), r#"{"on":true}"#);
    }
}
