//! Приложения AgOS: файлы `agos-*.desktop` и их запуск. Формат описан в `style/README.md`.

use std::path::Path;
use std::process::{Command, Stdio};

const DIR: &str = "/usr/share/applications";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// Имя файла без `.desktop`.
    pub id: String,
    pub name: String,
    pub note: String,
    pub exec: Vec<String>,
    /// `app_id` окна.
    pub window: String,
    pub icon: String,
    /// Как ещё человек может назвать программу.
    pub words: Vec<String>,
    /// Без плитки на домашнем экране: программе нужен файл. Полоса и ИИ её знают.
    pub hidden: bool,
    pub order: u32,
}

pub fn load() -> Vec<App> {
    // Другой каталог нужен проверке на обычном Linux.
    from(Path::new(&std::env::var("AGOS_APPS").unwrap_or_else(|_| DIR.into())))
}

pub fn from(dir: &Path) -> Vec<App> {
    let mut apps: Vec<App> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.file_name().to_str().is_some_and(|n| n.starts_with("agos-") && n.ends_with(".desktop")))
        .filter_map(|f| Some(App { id: f.path().file_stem()?.to_str()?.into(), ..parse(&std::fs::read_to_string(f.path()).ok()?)? }))
        .collect();
    apps.sort_by(|a, b| (a.order, &a.name).cmp(&(b.order, &b.name)));
    apps
}

fn parse(text: &str) -> Option<App> {
    let mut app = App { order: 100, icon: "grid".into(), ..App::default() };
    let mut inside = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| inside) else { continue };
        let value = value.trim();
        match key.trim() {
            "Name" => app.name = value.into(),
            "Comment" => app.note = value.into(),
            // Подстановки вида %U означают «сюда файлы»: с экрана их не передаём.
            "Exec" => app.exec = value.split_whitespace().filter(|w| !w.starts_with('%')).map(Into::into).collect(),
            "StartupWMClass" => app.window = value.into(),
            "X-AgOS-Icon" => app.icon = value.into(),
            "X-AgOS-Order" => app.order = value.parse().unwrap_or(100),
            "Keywords" => app.words = value.split(';').map(str::trim).filter(|w| !w.is_empty()).map(Into::into).collect(),
            "NoDisplay" => app.hidden = value == "true",
            "Hidden" if value == "true" => return None,
            _ => {}
        }
    }
    (!app.name.is_empty() && !app.exec.is_empty() && !app.window.is_empty()).then_some(app)
}

/// Запускает и ждёт конца. `false`: программа не запустилась или завершилась с ошибкой.
pub fn run(app: &App, what: Option<&str>) -> bool {
    Command::new(&app.exec[0]).args(&app.exec[1..]).args(what).stdin(Stdio::null()).status().is_ok_and(|s| s.success())
}

pub fn plain(s: &str) -> Vec<String> {
    s.to_lowercase().replace('ё', "е").split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
}

/// Одно слово в разных падежах: «проигрыватель» и «проигрывателя», «файлы» и «файлов».
pub fn same(a: &str, b: &str) -> bool {
    let (long, short) = (a.chars().count().max(b.chars().count()), a.chars().count().min(b.chars().count()));
    let common = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    a == b || short >= 4 && common + 2 >= short && common >= 4 && long - common <= 3 || short == 4 && common == 3 && long <= 5
}

/// Программа, которую человек назвал словами. Все его слова должны подойти.
pub fn named<'a>(apps: &'a [App], said: &str) -> Option<&'a App> {
    if let Some(app) = apps.iter().find(|a| a.id == said) {
        return Some(app);
    }
    let said = plain(said);
    if said.is_empty() {
        return None;
    }
    let all = |names: &[String]| said.iter().all(|w| names.iter().any(|n| same(n, w)));
    let exact = |a: &&App| plain(&a.name) == said || a.words.iter().any(|w| plain(w) == said) || a.id.strip_prefix("agos-") == Some(&said.join("-"));
    apps.iter().find(exact).or_else(|| apps.iter().find(|a| all(&plain(&a.name)))).or_else(|| {
        apps.iter().find(|a| all(&a.words.iter().flat_map(|w| plain(w)).collect::<Vec<_>>()))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: &str = "[Desktop Entry]\nType=Application\nName=Файлы\nComment=Документы\nExec=/usr/bin/agos-files --new %U\nStartupWMClass=files\nX-AgOS-Icon=files\nX-AgOS-Order=20\n\n[Desktop Action new]\nName=Другое\nExec=/bin/false\n";

    #[test]
    fn reads_only_the_main_section() {
        let app = parse(FILES).unwrap();
        assert_eq!((app.name.as_str(), app.window.as_str(), app.icon.as_str(), app.order), ("Файлы", "files", "files", 20));
        assert_eq!(app.exec, ["/usr/bin/agos-files", "--new"]);
    }

    #[test]
    fn hidden_or_incomplete_is_skipped() {
        assert_eq!(parse(&FILES.replace("Type=", "Hidden=true\nType=")), None);
        assert!(parse(&FILES.replace("Type=", "NoDisplay=true\nType=")).unwrap().hidden);
        assert_eq!(parse(&FILES.replace("StartupWMClass=files\n", "")), None);
    }

    #[test]
    fn people_call_programs_in_their_own_words() {
        let app = |id: &str, name: &str, words: &[&str]| App { id: id.into(), name: name.into(), words: words.iter().map(|w| w.to_string()).collect(), ..App::default() };
        let apps = [
            app("agos-browser", "Браузер", &["интернет", "веб", "firefox"]),
            app("agos-files", "Файлы", &["файловый менеджер", "папки", "проводник"]),
            app("agos-player", "Проигрыватель", &["плеер", "видео", "музыка"]),
            app("agos-editor", "Редактор", &["текст", "блокнот", "текстовый редактор"]),
        ];
        let find = |said| named(&apps, said).map(|a| a.id.as_str());
        assert_eq!(find("agos-browser"), Some("agos-browser"));
        for (said, id) in [
            ("браузер", "browser"), ("Браузера", "browser"), ("файлы", "files"), ("файлов", "files"), ("файловый менеджер", "files"), ("папку", "files"),
            ("плеер", "player"), ("проигрывателя", "player"), ("музыку", "player"), ("текстовый редактор", "editor"), ("блокнот", "editor"), ("firefox", "browser"), ("browser", "browser"),
        ] {
            assert_eq!(find(said), Some(format!("agos-{id}").as_str()), "{said}");
        }
        for said in ["", "календарь", "окно", "файл с отчётом", "бра", "браузер и музыку", "тест"] {
            assert_eq!(find(said), None, "{said}");
        }
    }

    #[test]
    fn directory_is_sorted_and_foreign_files_are_ignored() {
        let dir = std::env::temp_dir().join(format!("agos-apps-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("agos-files.desktop"), FILES).unwrap();
        std::fs::write(dir.join("agos-browser.desktop"), FILES.replace("Файлы", "Браузер").replace("=20", "=10")).unwrap();
        std::fs::write(dir.join("vim.desktop"), FILES).unwrap();
        let names: Vec<_> = from(&dir).into_iter().map(|a| a.name).collect();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(names, ["Браузер", "Файлы"]);
    }
}
