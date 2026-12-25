//! Приложения AgOS: файлы `agos-*.desktop` и их запуск. Формат описан в `style/README.md`.

use std::path::Path;
use std::process::{Command, Stdio};

const DIR: &str = "/usr/share/applications";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    pub name: String,
    pub note: String,
    pub exec: Vec<String>,
    /// `app_id` окна.
    pub window: String,
    pub icon: String,
    /// Своей плитки нет: программу открывает файл. Полоса такое окно узнаёт.
    pub hidden: bool,
    order: u32,
}

pub fn load() -> Vec<App> {
    // Другой каталог нужен проверке на обычном Linux.
    from(Path::new(&std::env::var("AGOS_APPS").unwrap_or_else(|_| DIR.into())))
}

/// Плитки домашнего экрана.
pub fn tiles() -> Vec<App> {
    load().into_iter().filter(|a| !a.hidden).collect()
}

fn from(dir: &Path) -> Vec<App> {
    let mut apps: Vec<App> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|f| f.file_name().to_str().is_some_and(|n| n.starts_with("agos-") && n.ends_with(".desktop")))
        .filter_map(|f| parse(&std::fs::read_to_string(f.path()).ok()?))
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
            "NoDisplay" => app.hidden = value == "true",
            "Hidden" if value == "true" => return None,
            _ => {}
        }
    }
    (!app.name.is_empty() && !app.exec.is_empty() && !app.window.is_empty()).then_some(app)
}

/// Запускает и ждёт конца. `false`: программа не запустилась или завершилась с ошибкой.
pub fn run(app: &App) -> bool {
    Command::new(&app.exec[0]).args(&app.exec[1..]).stdin(Stdio::null()).status().is_ok_and(|s| s.success())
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
