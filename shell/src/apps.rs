//! Приложения на экране: свои `agos-*.desktop` (формат описан в `style/README.md`) и программы Linux,
//! которые человек поставил сам (ADR 0037).

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

const DIR: &str = "/usr/share/applications";
/// Копия системы без слоя программ. Чего в ней нет, то поставил человек.
const BASE: &str = "/run/agos-base";
/// Значки программ из магазина Ubuntu, их пишет `agos-ubuntu export` (ADR 0067).
const UBUNTU: &str = "/var/agos/ubuntu/apps";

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
    /// Цветной значок чужой программы. У своих вместо него `icon`.
    pub picture: Option<PathBuf>,
}

impl App {
    /// Это окно открыла эта программа? Чужие называют окно то по-своему, то как файл `.desktop`.
    pub fn owns(&self, window: &str) -> bool {
        if self.order < FOREIGN {
            return self.window == window;
        }
        let same = |name: &str| !name.is_empty() && name.eq_ignore_ascii_case(window);
        // У программ внутри терминала и оболочек вроде `env` имя файла ни о чём не говорит.
        let program = self.exec.first().and_then(|e| e.rsplit('/').next()).filter(|p| !matches!(*p, "foot" | "env" | "sh" | "agos-ubuntu"));
        same(&self.window) || same(&self.id) || self.id.rsplit('.').next().is_some_and(same) || program.is_some_and(same)
    }
}

/// Поставленные программы стоят после своих.
const FOREIGN: u32 = 1000;

/// Сайты, заведённые как приложения (`agos-site`, ADR 0046): файл на сайт, адрес и название.
fn sites_dir() -> PathBuf {
    // Путь не из HOME: список читают и службы ИИ, а он у каждой свой.
    std::env::var_os("AGOS_SITES").unwrap_or_else(|| "/home/agos/.local/share/agos/sites".into()).into()
}

/// Когда список менялся: программу или сайт добавили или удалили.
pub fn changed() -> Option<SystemTime> {
    let when = |path: &Path| std::fs::metadata(path).ok()?.modified().ok();
    let apps = std::env::var("AGOS_APPS").unwrap_or_else(|_| DIR.into());
    when(Path::new(&apps)).max(when(&sites_dir())).max(when(Path::new(UBUNTU)))
}

pub fn load() -> Vec<App> {
    // Другой каталог нужен проверке на обычном Linux.
    from(Path::new(&std::env::var("AGOS_APPS").unwrap_or_else(|_| DIR.into())))
}

/// Команду берём не из файла: в нём только данные, запускается всегда браузер.
fn sites(dir: &Path) -> Vec<App> {
    std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let site = f.file_name().into_string().ok()?;
            if site.is_empty() || !site.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-') {
                return None;
            }
            let text = std::fs::read_to_string(f.path()).ok()?;
            let mut lines = text.lines();
            let (url, name) = (lines.next()?, lines.next().filter(|n| !n.is_empty())?);
            let host = url.split_once("://")?.1.split(['/', '?', '#']).next()?;
            let id = format!("agos-site-{site}");
            Some(App {
                window: id.clone(),
                id,
                name: name.into(),
                note: host.into(),
                exec: ["agos-browser", "--site", &site].map(String::from).to_vec(),
                icon: "grid".into(),
                words: vec![host.trim_start_matches("www.").into()],
                order: 200,
                ..App::default()
            })
        })
        .collect()
}

pub fn from(dir: &Path) -> Vec<App> {
    let mut apps = with(dir, Path::new(BASE), Path::new("/usr/share"), Path::new(UBUNTU));
    apps.extend(sites(&sites_dir()));
    apps.sort_by(|a, b| (a.order, &a.name).cmp(&(b.order, &b.name)));
    apps
}

fn with(dir: &Path, base: &Path, share: &Path, ubuntu: &Path) -> Vec<App> {
    // Без слоя программ (безопасный режим, проверка на обычном Linux) чужих нет.
    let built_in = Some(base.join(dir.strip_prefix("/").unwrap_or(dir))).filter(|b| b.is_dir());
    let mut apps: Vec<App> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|f| {
            let (path, name) = (f.path(), f.file_name().into_string().ok()?);
            let id = name.strip_suffix(".desktop")?;
            let text = || std::fs::read_to_string(&path).ok();
            if id.starts_with("agos-") {
                return Some(App { id: id.into(), ..parse(&text()?)? });
            }
            built_in.as_ref().filter(|b| !b.join(&name).exists())?;
            foreign(id, &text()?, share)
        })
        .collect();
    // В безопасном режиме чужих программ нет, и эти тоже не показываются.
    if built_in.is_some() {
        apps.extend(std::fs::read_dir(ubuntu).into_iter().flatten().flatten().filter_map(|f| {
            let id = f.file_name().into_string().ok()?;
            foreign(id.strip_suffix(".desktop")?, &std::fs::read_to_string(f.path()).ok()?, share)
        }));
    }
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

/// Программа Linux из Alpine, freedesktop Desktop Entry.
fn foreign(id: &str, text: &str, share: &Path) -> Option<App> {
    let mut app = App { id: id.into(), icon: "grid".into(), order: FOREIGN, ..App::default() };
    let (mut inside, mut terminal, mut picture) = (false, false, "");
    let (mut name, mut note) = (None, None);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[Desktop Entry]";
            continue;
        }
        let Some((key, value)) = line.split_once('=').filter(|_| inside) else { continue };
        let value = value.trim();
        match key.trim() {
            "Name" => app.name = value.into(),
            "Name[ru]" => name = Some(value.to_string()),
            "Comment" => app.note = value.into(),
            "Comment[ru]" => note = Some(value.to_string()),
            "Exec" => app.exec = split(value),
            "StartupWMClass" => app.window = value.into(),
            "Icon" => picture = value,
            "Terminal" => terminal = value == "true",
            // Настройки чужих рабочих столов и службы вроде автозапуска.
            "NoDisplay" | "Hidden" if value == "true" => return None,
            "OnlyShowIn" if !value.is_empty() => return None,
            "Type" if value != "Application" => return None,
            _ => {}
        }
    }
    // Как называют программу в других странах, тоже слово для ИИ.
    if let Some(ru) = name {
        app.words = vec![std::mem::replace(&mut app.name, ru)];
    }
    app.note = note.unwrap_or(app.note);
    if app.name.is_empty() || app.exec.is_empty() {
        return None;
    }
    if terminal {
        let open = ["foot", "--config=/usr/share/agos/foot.ini", &format!("--app-id={id}"), &format!("--title={}", app.name)].map(String::from);
        app.exec.splice(0..0, open);
        app.window = id.into();
    } else if app.window.is_empty() {
        app.window = id.into();
    }
    app.picture = find_picture(picture, share);
    Some(app)
}

/// Слова команды: кавычки и `\` из описания, `%f` и другие подстановки выброшены.
fn split(exec: &str) -> Vec<String> {
    let (mut words, mut word, mut open, mut quoted) = (vec![], String::new(), false, false);
    let mut letters = exec.chars();
    while let Some(c) = letters.next() {
        match c {
            '"' => (open, quoted) = (!open, true),
            '\\' if open => word.extend(letters.next()),
            '%' => word.extend(letters.next().filter(|c| *c == '%')),
            c if c.is_whitespace() && !open => {
                if !word.is_empty() || quoted {
                    words.push(std::mem::take(&mut word));
                }
                quoted = false;
            }
            c => word.push(c),
        }
    }
    if !word.is_empty() || quoted {
        words.push(word);
    }
    words
}

fn find_picture(name: &str, share: &Path) -> Option<PathBuf> {
    if name.starts_with('/') {
        return Some(PathBuf::from(name)).filter(|p| p.is_file());
    }
    if name.is_empty() || name.contains('/') {
        return None;
    }
    let themed = ["scalable", "256x256", "128x128", "96x96", "64x64", "512x512", "48x48", "32x32"];
    let hicolor = themed.iter().map(|size| (share.join("icons/hicolor").join(size).join("apps"), if *size == "scalable" { "svg" } else { "png" }));
    let plain = [("pixmaps", "png"), ("pixmaps", "svg")].map(|(dir, kind)| (share.join(dir), kind));
    // Имя бывает с точками внутри, поэтому расширение приписывается, а не меняется.
    let name = name.strip_suffix(".png").or_else(|| name.strip_suffix(".svg")).unwrap_or(name);
    hicolor.chain(plain).map(|(dir, kind)| dir.join(format!("{name}.{kind}"))).find(|p| p.is_file())
}

/// Программа человека, без прав экрана: закрытый каталог сеанса ей не виден (`guard.rs`).
/// Из уже запущенной программы или у разработчика `AGOS_RUN` пуст, и обёртка не нужна.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    let Some(run) = std::env::var_os("AGOS_RUN") else { return Command::new(program) };
    let mut c = Command::new(run);
    c.arg(program);
    c
}

/// Запускает и ждёт конца. `false`: программа не запустилась или завершилась с ошибкой.
pub fn run(app: &App, what: Option<&str>) -> bool {
    let mut command = command(&app.exec[0]);
    command.args(&app.exec[1..]).args(what).stdin(Stdio::null());
    if app.order >= FOREIGN {
        // Чужие программы спрашивают язык и тёмный вид здесь, свои знают их и так.
        command.env("LANG", "ru_RU.UTF-8").env("GTK_THEME", "Adwaita:dark");
    }
    command.status().is_ok_and(|s| s.success())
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

    const GIMP: &str = "[Desktop Entry]\nType=Application\nName=GNU Image Manipulation Program\nName[ru]=Редактор изображений GIMP\nComment=Create images\nExec=env X=\"a b\" gimp-3.2 %U --x=100%%\nTerminal=false\nIcon=gimp\n";

    #[test]
    fn installed_linux_programs_join_the_list() {
        let top = std::env::temp_dir().join(format!("agos-foreign-{}", std::process::id()));
        let (dir, base, share) = (top.join("applications"), top.join("base"), top.join("share"));
        let built_in = base.join(dir.strip_prefix("/").unwrap());
        let ubuntu = top.join("ubuntu");
        let png = share.join("icons/hicolor/64x64/apps");
        for d in [&dir, &built_in, &png, &ubuntu] {
            std::fs::create_dir_all(d).unwrap();
        }
        std::fs::write(png.join("gimp.png"), "").unwrap();
        std::fs::write(dir.join("agos-files.desktop"), FILES).unwrap();
        // Есть и в самой копии системы: человек её не ставил.
        std::fs::write(dir.join("mpv.desktop"), GIMP).unwrap();
        std::fs::write(built_in.join("mpv.desktop"), "").unwrap();
        std::fs::write(dir.join("org.gimp.GIMP.desktop"), GIMP).unwrap();
        std::fs::write(dir.join("htop.desktop"), "[Desktop Entry]\nType=Application\nName=Htop\nExec=htop\nTerminal=true\n").unwrap();
        for (name, line) in [("a", "NoDisplay=true"), ("b", "OnlyShowIn=KDE;"), ("c", "Exec=")] {
            std::fs::write(dir.join(format!("{name}.desktop")), format!("{GIMP}{line}\n")).unwrap();
        }
        let calc = "[Desktop Entry]\nName=Calc\nExec=/usr/sbin/agos-ubuntu run galculator %U\nIcon=/nowhere.svg\n";
        std::fs::write(ubuntu.join("galculator.desktop"), calc).unwrap();
        let all = with(&dir, &base, &share, &ubuntu);
        let alone = with(&dir, &top.join("нет"), &share, &ubuntu);
        std::fs::remove_dir_all(&top).unwrap();
        assert_eq!(all.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["agos-files", "galculator", "htop", "org.gimp.GIMP"]);
        let calc = &all[1];
        assert_eq!(calc.exec, ["/usr/sbin/agos-ubuntu", "run", "galculator"]);
        assert!(calc.owns("galculator") && !calc.owns("agos-ubuntu"));
        assert_eq!(alone.len(), 1);
        let gimp = &all[3];
        assert_eq!((gimp.name.as_str(), gimp.words[0].as_str()), ("Редактор изображений GIMP", "GNU Image Manipulation Program"));
        assert_eq!(gimp.exec, ["env", "X=a b", "gimp-3.2", "--x=100%"]);
        assert_eq!(gimp.picture, Some(png.join("gimp.png")));
        assert!(gimp.owns("gimp") && gimp.owns("org.gimp.GIMP") && !gimp.owns("files") && !gimp.owns("env") && !gimp.owns(""));
        assert_eq!(all[2].exec.last().unwrap(), "htop");
        assert!(all[2].owns("htop") && !all[2].owns("foot") && !all[2].owns("agos-code"));
        assert!(all[0].owns("files") && !all[0].owns("Files"));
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

    #[test]
    fn sites_are_apps() {
        let dir = std::env::temp_dir().join(format!("agos-sites-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("mail-kz"), "https://www.mail.kz/in\nПочта\n").unwrap();
        std::fs::write(dir.join(".new"), "https://x.kz\nнедописанный\n").unwrap();
        std::fs::write(dir.join("bad"), "не адрес\nимя\n").unwrap();
        let apps = sites(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!((apps[0].id.as_str(), apps[0].name.as_str()), ("agos-site-mail-kz", "Почта"));
        assert_eq!(apps[0].exec, ["agos-browser", "--site", "mail-kz"]);
        assert_eq!(apps[0].words, ["mail.kz"]);
        assert!(apps[0].owns("agos-site-mail-kz") && !apps[0].owns("agos-browser"));
    }
}
