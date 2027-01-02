//! Проверка «готово» (ADR 0069). Что сделано, говорит система, а не модель.
//!
//! Маленькая модель пишет «выполнено», не вызвав ни одной функции, и выдумывает вывод команд.
//! Поэтому после ответа AgOS сверяет просьбу с тем, что на самом деле случилось, и дописывает
//! расхождение. Слова модели при этом не переписываются.

/// Команды, которые человек называет по имени: их вывод из головы не берётся.
pub const COMMANDS: &[&str] = &["uname", "uptime", "dmesg", "lsblk", "lsusb", "lspci", "lsmod", "whoami", "hostname", "ifconfig", "boot_id", "df", "ps"];

fn words(question: &str) -> Vec<String> {
    question.to_lowercase().replace('ё', "е").split(|c: char| !c.is_alphanumeric() && c != '_').filter(|w| !w.is_empty()).map(Into::into).collect()
}

fn about(words: &[String], stems: &[&str]) -> bool {
    words.iter().any(|w| stems.iter().any(|s| w.starts_with(s)))
}

/// Просят выполнить команду или показать её вывод.
pub fn wants_command(question: &str) -> bool {
    let w = words(question);
    w.iter().any(|x| COMMANDS.contains(&x.as_str())) || about(&w, &["команд"]) && about(&w, &["выполни", "запуст", "вывод", "через", "запиш", "запис"])
}

const WRITE: &[&str] = &["запиш", "запис", "созда", "сохран", "напиш", "допиш"];

/// Просят что-то изменить, а не только посмотреть.
pub fn changes(question: &str) -> bool {
    let w = words(question);
    about(&w, WRITE) || about(&w, &["сделай", "сделать", "удали", "убери", "перенес", "перемест", "переимен", "установи", "постав", "добав", "измени", "поменя", "включи", "выключи", "отключи", "перезапуст", "почин", "исправ", "выполни"])
}

/// Файлы, названные по имени в просьбе что-то записать.
pub fn files(question: &str) -> Vec<String> {
    if !about(&words(question), WRITE) {
        return vec![];
    }
    let edge = |c: char| !c.is_alphanumeric() && c != '_';
    let mut all: Vec<String> = vec![];
    for token in question.split_whitespace() {
        let name = token.trim_matches(edge).rsplit('/').next().unwrap_or("");
        let Some((stem, end)) = name.rsplit_once('.') else { continue };
        // Расширение латиницей и с буквой: «3.5» и «mail.kz» не файлы.
        let known = ["txt", "md", "py", "sh", "json", "csv", "log", "html", "js", "rs", "c", "conf", "yaml", "toml", "xml", "ini"].contains(&end.to_lowercase().as_str());
        if !stem.is_empty() && known && !all.iter().any(|n| n == name) {
            all.push(name.into());
        }
    }
    all.truncate(3);
    all
}

/// Что дописать к ответу. `claims`: модель пишет, что сделала. `changed`: был удачный шаг, который
/// что-то меняет. `ran`: команда запускалась. `missing`: названные файлы, которых на диске нет.
pub fn note(question: &str, claims: bool, changed: bool, ran: bool, missing: &[String]) -> Option<String> {
    let mut lines: Vec<String> = vec![];
    if claims && !changed && changes(question) {
        lines.push("за эту просьбу ничего не создано и не изменено, что бы ни говорил ответ выше".into());
    }
    if wants_command(question) && !ran {
        lines.push("команда не запускалась, вывод в ответе это слова модели".into());
    }
    for name in missing {
        lines.push(format!("файла «{name}» на диске нет"));
    }
    (!lines.is_empty()).then(|| format!("Проверка AgOS: {}.", lines.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_from_the_laptop() {
        let asked = "Запиши через команду вывод uname -r и boot_id в проверка-2.txt";
        assert!(wants_command(asked) && changes(asked));
        assert_eq!(files(asked), ["проверка-2.txt"]);
        let said = note(asked, true, false, false, &files(asked)).unwrap();
        assert!(said.contains("не создано") && said.contains("не запускалась") && said.contains("«проверка-2.txt»"), "{said}");
        assert_eq!(note(asked, true, true, true, &[]), None);
        assert!(wants_command("Что выведет uname -r?"));
    }

    #[test]
    fn ordinary_talk_gets_no_note() {
        for q in ["Кто создал Linux?", "Проверь, сколько заряда", "Расскажи про команду Барселоны", "Напиши стих", "Какая версия 3.5 лучше"] {
            assert_eq!(note(q, false, false, false, &[]), None, "{q}");
        }
        assert_eq!(note("Покажи заряд", true, false, false, &[]), None);
        assert!(files("запиши про mail.kz и версию 3.5").is_empty());
    }
}
