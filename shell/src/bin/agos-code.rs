//! Запуск официальных программ Claude Code и Codex (ADR 0031).
//!
//! `run АГЕНТ [new | game | crash НОМЕР]` в окне терминала: ставит программу, если её нет, помогает войти и открывает в самой системе, с sudo (ADR 0066).
//! Вход, пределы и `exec` идут в песочнице.
//! `limits АГЕНТ`: узнать пределы подписки у Codex. `install ПРОГРАММА`: только поставить.
//! `exec АГЕНТ СЛОВА`: то же без окна, для проверки.
//! Внутри песочницы: `told` перед каждой командой пишет в журнал, `status` для строки состояния Claude Code и `browse АДРЕС` вместо браузера.
//!
//! Программы не входят в образ и не меняются. Человек ставит их сам, прямо от производителя.

use agos_shell::agents;
use agos_shell::code::{self, Account, LIMITS, Limits, Window, now};
use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Error, Read, Result, Write};
use std::os::unix::fs::{DirBuilderExt, symlink};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

/// Единственная служба AgOS, которую видно из песочницы.
const MCP: &str = "/run/agos/mcp.sock";
const NPM: &str = "https://registry.npmjs.org/";
/// Папка с программой внутри песочницы.
const INSIDE: &str = "/opt/agent";
const HOME: &str = "/home/agos";
const WORK: &str = "Агенты";
const LINKS: &str = "/run/agos-code/links";

struct Source {
    /// Откуда узнать номер версии.
    tags: &'static str,
    tag: &'static str,
    /// Описание сборки для этой версии.
    build: fn(&str) -> String,
    /// Файл программы внутри архива.
    file: &'static str,
}

fn source(kind: &str) -> Source {
    match kind {
        "claude" => Source { tags: "@anthropic-ai/claude-code", tag: "stable", build: |v| format!("@anthropic-ai/claude-code-linux-x64-musl/{v}"), file: "claude" },
        _ => Source { tags: "@openai/codex", tag: "latest", build: |v| format!("@openai/codex/{v}-linux-x64"), file: "vendor/x86_64-unknown-linux-musl/bin/codex" },
    }
}

fn fail<T>(why: impl Into<String>) -> Result<T> {
    Err(Error::other(why.into()))
}

fn curl(url: &str, args: &[&str]) -> Command {
    let mut c = Command::new("curl");
    c.args(["-q", "--proto", "=https", "--fail", "--location", "--retry", "2", "--connect-timeout", "15"]).args(args).args(["--", url]).stdin(Stdio::null());
    c
}

fn json_from(url: &str) -> Result<Value> {
    let out = curl(url, &["--silent", "--show-error", "--max-time", "30"]).output()?;
    if !out.status.success() {
        return fail(format!("нет ответа от {url}"));
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn good_version(v: &str) -> bool {
    !v.is_empty() && v.len() < 40 && v.starts_with(|c: char| c.is_ascii_digit()) && v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-'))
}

fn newest(kind: &str) -> Result<String> {
    let s = source(kind);
    let tags = json_from(&format!("{NPM}-/package/{}/dist-tags", s.tags))?;
    let v = tags[s.tag].as_str().unwrap_or_default();
    if good_version(v) { Ok(v.into()) } else { fail("производитель не назвал версию") }
}

/// `sha512-` и base64 в шестнадцатеричный вид, как у `sha512sum`.
fn digest(integrity: &str) -> Option<String> {
    let text = integrity.strip_prefix("sha512-")?.trim_end_matches('=');
    let (mut bits, mut have, mut out) = (0u32, 0, String::new());
    for c in text.bytes() {
        let value = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/".iter().position(|b| *b == c)?;
        bits = (bits << 6 | value as u32) & 0xffff;
        have += 6;
        if have >= 8 {
            have -= 8;
            out += &format!("{:02x}", bits >> have & 0xff);
        }
    }
    (out.len() == 128).then_some(out)
}

fn programs(kind: &str) -> PathBuf {
    code::root().join("programs").join(kind)
}

fn installed(kind: &str) -> Option<PathBuf> {
    let dir = fs::canonicalize(programs(kind).join("current")).ok()?;
    dir.join(source(kind).file).is_file().then_some(dir)
}

fn install(kind: &str, loud: bool) -> Result<PathBuf> {
    let version = newest(kind)?;
    let (home, s) = (programs(kind), source(kind));
    let dir = home.join(&version);
    if !dir.join(s.file).is_file() {
        let about = json_from(&format!("{NPM}{}", (s.build)(&version)))?;
        let (url, sum) = (about["dist"]["tarball"].as_str().unwrap_or_default(), about["dist"]["integrity"].as_str().and_then(digest));
        let Some(sum) = sum.filter(|_| url.starts_with(NPM)) else { return fail("описание программы непонятно") };
        let new = home.join(format!("new-{}", std::process::id()));
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&new)?;
        let done = unpack(url, &sum, &new, loud).and_then(|()| {
            if !new.join("package").join(s.file).is_file() {
                return fail("в архиве нет программы");
            }
            fs::rename(new.join("package"), &dir)
        });
        let _ = fs::remove_dir_all(&new);
        // Второе окно могло успеть раньше.
        if let Err(e) = done
            && !dir.join(s.file).is_file()
        {
            return Err(e);
        }
    }
    let link = home.join(format!("link-{}", std::process::id()));
    let before = fs::canonicalize(home.join("current")).ok();
    let _ = fs::remove_file(&link);
    symlink(&version, &link)?;
    fs::rename(&link, home.join("current"))?;
    // Прошлую версию оставляем: ею может быть занято открытое окно.
    for old in fs::read_dir(&home)?.flatten() {
        let name = old.file_name().to_string_lossy().into_owned();
        if old.path().is_dir() && !old.path().is_symlink() && good_version(&name) && name != version && before.as_deref() != Some(&old.path()) {
            let _ = fs::remove_dir_all(old.path());
        }
    }
    fs::write(home.join("checked"), "")?;
    Ok(dir)
}

fn unpack(url: &str, sum: &str, new: &Path, loud: bool) -> Result<()> {
    let file = new.join("program.tgz");
    let to = file.to_str().ok_or_else(|| Error::other("странное имя папки"))?;
    let bar: &[&str] = if loud { &["--progress-bar", "--output", to] } else { &["--silent", "--output", to] };
    if !curl(url, bar).status()?.success() {
        return fail("не скачалось: нет сети или места на диске");
    }
    if loud {
        println!("Проверяю и распаковываю…");
    }
    let out = Command::new("sha512sum").arg(&file).output()?;
    if !String::from_utf8_lossy(&out.stdout).starts_with(sum) {
        return fail("скачанный файл не совпал с тем, что выложил производитель");
    }
    if !Command::new("tar").arg("-xzf").arg(&file).arg("-C").arg(new).status()?.success() {
        return fail("архив не распаковался: возможно, кончилось место");
    }
    fs::remove_file(file)
}

/// Раз в сутки, без шума. Новая версия откроется в следующий раз.
fn update_later(kind: &'static str) {
    let checked = fs::metadata(programs(kind).join("checked")).and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok());
    if checked.is_none_or(|age| age > Duration::from_secs(86_400)) {
        thread::spawn(move || install(kind, false));
    }
}

/// Правила и навыки у всех агентов общие. Изнутри их видно только для чтения.
fn prepare(a: &Account) -> Result<()> {
    a.create()?;
    let shared = PathBuf::from(env::var_os("HOME").unwrap_or_else(|| HOME.into())).join(".agents");
    fs::create_dir_all(&shared)?;
    if !shared.join("AGENTS.md").exists() {
        fs::write(shared.join("AGENTS.md"), "")?;
    }
    Ok(())
}

/// Песочница: система только для чтения, своя домашняя папка, «Агенты» и сеть.
/// Служб AgOS не видно, кроме `mcp.sock`: через неё каждое действие спрашивает человека.
fn sandbox(a: &Account, program: &Path, links: Option<&Path>) -> Vec<OsString> {
    let human = PathBuf::from(env::var_os("HOME").unwrap_or_else(|| HOME.into()));
    let inside = |p: &str| format!("{HOME}/{p}");
    let mut all: Vec<OsString> = vec![];
    let mut add = |words: &[&dyn AsRef<std::ffi::OsStr>]| all.extend(words.iter().map(|w| w.as_ref().to_owned()));
    for dir in ["/usr", "/etc", "/bin", "/lib", "/sbin"] {
        add(&[&"--ro-bind", &dir, &dir]);
    }
    add(&[&"--ro-bind-try", &"/lib64", &"/lib64"]);
    add(&[&"--proc", &"/proc", &"--dev", &"/dev", &"--tmpfs", &"/tmp", &"--tmpfs", &"/run"]);
    add(&[&"--ro-bind-try", &"/run/NetworkManager/resolv.conf", &"/run/NetworkManager/resolv.conf"]);
    add(&[&"--bind-try", &MCP, &MCP]);
    if let Some(links) = links {
        add(&[&"--bind", &links, &LINKS]);
    }
    add(&[&"--ro-bind", &program, &INSIDE]);
    add(&[&"--bind", &a.dir(), &HOME, &"--bind", &human.join(WORK), &inside(WORK)]);
    add(&[&"--tmpfs", &inside(".agents"), &"--ro-bind", &human.join(".agents/AGENTS.md"), &inside(".agents/AGENTS.md")]);
    add(&[&"--dir", &inside(".agents/skills")]);
    // Одно имя: навык человека важнее навыка системы.
    let folders = [PathBuf::from("/usr/share/agos/skills"), human.join(".agents/skills")];
    for skill in folders.iter().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten().filter(|s| s.path().join("SKILL.md").is_file()) {
        add(&[&"--ro-bind", &skill.path(), &format!("{HOME}/.agents/skills/{}", skill.file_name().to_string_lossy())]);
    }
    add(&[&"--remount-ro", &inside(".agents")]);
    add(&[&"--unshare-pid", &"--unshare-ipc", &"--unshare-uts", &"--unshare-cgroup-try", &"--die-with-parent", &"--clearenv"]);
    let file = Path::new(INSIDE).join(source(a.kind.id).file);
    let path = format!("/usr/libexec/agos/code:{}:/usr/bin:/bin:/usr/sbin:/sbin", file.parent().expect("папка есть").display());
    for (name, value) in [
        ("HOME", HOME),
        ("USER", "agos"),
        ("SHELL", "/bin/bash"),
        ("PATH", &path),
        ("LANG", "ru_RU.UTF-8"),
        ("TERM", &env::var("TERM").unwrap_or_else(|_| "xterm-256color".into())),
        ("COLORTERM", "truecolor"),
        ("BROWSER", "/usr/libexec/agos/code/xdg-open"),
        // Обновляет `agos-code`: изнутри папка программы закрыта.
        ("DISABLE_UPDATES", "1"),
    ] {
        add(&[&"--setenv", &name, &value]);
    }
    add(&[&"--chdir", &inside(WORK), &"--", &file]);
    all
}

/// Рабочий запуск: без bwrap, от имени человека, со всей системой (ADR 0066). Домашняя папка остаётся
/// папкой аккаунта, поэтому вход и история те же, что после входа в песочнице.
fn full(a: &Account, program: &Path) -> Command {
    let file = program.join(source(a.kind.id).file);
    let path = format!("/usr/libexec/agos/full:{}:{}", file.parent().expect("папка есть").display(), env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin:/usr/sbin:/sbin".into()));
    let human = PathBuf::from(env::var_os("HOME").unwrap_or_else(|| HOME.into()));
    let mut c = Command::new(&file);
    c.current_dir(human.join(WORK)).env("HOME", a.dir()).env("PATH", path).env("SHELL", "/bin/bash").env("BROWSER", "/usr/bin/agos-browser").env("DISABLE_UPDATES", "1");
    c
}

/// Общие правила и навыки под их обычными именами. В песочнице их подключает bwrap, снаружи это ссылки.
fn link_shared(a: &Account) -> Result<()> {
    let human = PathBuf::from(env::var_os("HOME").unwrap_or_else(|| HOME.into()));
    let shared = a.dir().join(".agents");
    fs::create_dir_all(shared.join("skills"))?;
    let link = |to: &Path, at: PathBuf| {
        let _ = fs::remove_file(&at);
        symlink(to, at)
    };
    link(&human.join(".agents/AGENTS.md"), shared.join("AGENTS.md"))?;
    let folders = [PathBuf::from("/usr/share/agos/skills"), human.join(".agents/skills")];
    for skill in folders.iter().filter_map(|d| fs::read_dir(d).ok()).flatten().flatten().filter(|s| s.path().join("SKILL.md").is_file()) {
        link(&skill.path(), shared.join("skills").join(skill.file_name()))?;
    }
    Ok(())
}

/// Что добавить самой программе. Её настройки в папке аккаунта остаются человеку.
fn options(kind: &str, task: Option<&str>) -> Vec<String> {
    let mut all: Vec<String> = if kind == "claude" {
        let servers = json!({"mcpServers": {"agos": {"command": "/usr/bin/agos", "args": ["mcp"]}}});
        // Свой вопрос перед sudo программа тоже не задаёт: человек выбрал «без вопросов».
        let line = json!({"statusLine": {"type": "command", "command": "/usr/bin/agos-code status"}, "permissions": {"allow": ["Bash(sudo:*)", "mcp__agos__system_command"]}});
        vec!["--mcp-config".into(), servers.to_string(), "--settings".into(), line.to_string()]
    } else {
        ["mcp_servers.agos.command=\"/usr/bin/agos\"", "mcp_servers.agos.args=[\"mcp\"]", "check_for_update_on_startup=false", "sandbox_mode=\"danger-full-access\""].iter().flat_map(|o| ["-c".to_string(), o.to_string()]).collect()
    };
    if let Some(task) = task {
        all.extend(["--".into(), task.into()]);
    }
    all
}

/// Только обычный адрес сайта: ни файлов, ни ключей командной строки.
fn good_link(url: &str) -> bool {
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://localhost:")).or_else(|| url.strip_prefix("http://127.0.0.1:"));
    url.len() < 8000 && rest.is_some_and(|r| !r.is_empty()) && url.chars().all(|c| c.is_ascii_graphic())
}

/// Программа внутри просит открыть страницу, например для входа. Браузер открывается снаружи.
fn serve_links(dir: &Path) -> Result<()> {
    let l = UnixListener::bind(dir.join("sock"))?;
    thread::spawn(move || {
        // Codex просит об одной и той же странице дважды подряд.
        let mut last: Option<(String, Instant)> = None;
        for s in l.incoming().flatten() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut url = String::new();
            if BufReader::new(s.take(8192)).read_line(&mut url).is_ok() && good_link(url.trim()) {
                let url = url.trim().to_string();
                if last.as_ref().is_some_and(|(old, at)| *old == url && at.elapsed() < Duration::from_secs(5)) {
                    continue;
                }
                last = Some((url.clone(), Instant::now()));
                thread::spawn(move || Command::new("/usr/bin/agos-browser").arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).status());
            }
        }
    });
    Ok(())
}

fn line(question: &str) -> Result<String> {
    print!("{question}");
    std::io::stdout().flush()?;
    let mut said = String::new();
    if std::io::stdin().lock().read_line(&mut said)? == 0 {
        return fail("окно закрыто");
    }
    Ok(said.trim().to_string())
}

/// Вход делает сама программа своей командой. AgOS узнаёт от неё только «да» или «нет».
fn signed_in(a: &Account, program: &Path) -> bool {
    let ask: &[&str] = if a.kind.id == "claude" { &["auth", "status"] } else { &["login", "status"] };
    let mut c = Command::new("timeout");
    c.args(["20", "bwrap"]).args(sandbox(a, program, None)).args(ask).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    c.status().is_ok_and(|s| s.success())
}

fn sign_in(a: &Account, program: &Path, links: &Path) {
    println!("\nОстался вход. Сейчас откроется браузер.");
    println!("  1. Войдите в аккаунт {} с подпиской ({}) и разрешите доступ.", a.kind.company, a.kind.plans);
    println!("  2. Вернитесь в это окно. Если браузер показал код, вставьте его сюда: Ctrl+Shift+V.\n");
    let ask: &[&str] = if a.kind.id == "claude" { &["auth", "login"] } else { &["login"] };
    let end = Command::new("bwrap").args(sandbox(a, program, Some(links))).args(ask).status();
    if !end.is_ok_and(|s| s.success()) {
        println!("\nВход не завершён. {} сейчас откроется и предложит войти ещё раз.", a.kind.name);
    }
}

fn run(a: &Account, task: &[String]) -> Result<()> {
    let agreed = task == ["new"];
    let task = match task {
        [t] if t == "game" => Some(format!("Сделай игру по навыку agos-game: {}", line("Какую игру сделать? ")?)),
        [t, id] if t == "crash" => {
            let c = agents::crash(id).ok_or_else(|| Error::other("сведений об этом сбое уже нет"))?;
            println!("{}\n", c.question());
            line(&format!("Enter отправит эти сведения в {}. Закрыть окно: не отправлять. ", a.kind.company))?;
            Some(c.question())
        }
        [] => None,
        _ if agreed => None,
        _ => return fail("непонятная просьба"),
    };
    let program = match installed(a.kind.id) {
        Some(p) => {
            update_later(a.kind.id);
            p
        }
        None => {
            if agreed {
                println!("Скачиваю {} с сайта npmjs.org, около 170 МБ.\n", a.kind.name);
            } else {
                println!("{} в AgOS не входит: это программа {}, условия её: {}", a.kind.name, a.kind.company, a.kind.terms);
                println!("Подойдёт подписка {} или ключ API. Вход откроется в самой программе.\n", a.kind.plans);
                line("Скачать около 170 МБ с сайта npmjs.org? На диске займёт около 500 МБ. Enter: да. ")?;
            }
            install(a.kind.id, true)?
        }
    };
    prepare(a)?;
    let run = PathBuf::from(env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| Error::other("нет сеанса"))?);
    let links = run.join(format!("agos-code-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&links)?;
    serve_links(&links)?;
    if !signed_in(a, &program) {
        sign_in(a, &program, &links);
    }
    link_shared(a)?;
    println!("{} работает в самой системе: видит ваши файлы, а sudo спрашивает один раз после включения компьютера, клавишей. Команды записываются в журнал.", a.kind.name);
    let end = full(a, &program).args(options(a.kind.id, task.as_deref())).status();
    let _ = fs::remove_dir_all(&links);
    if a.kind.id == "codex" {
        let _ = codex_limits(a);
    }
    if end?.success() { Ok(()) } else { fail(format!("{} завершился с ошибкой", a.kind.name)) }
}

/// Та же программа в той же песочнице со своими словами, без окна: для проверки.
fn exec(a: &Account, args: &[String]) -> Result<()> {
    let program = installed(a.kind.id).ok_or_else(|| Error::other("программа не поставлена"))?;
    prepare(a)?;
    if Command::new("bwrap").args(sandbox(a, &program, None)).args(args).status()?.success() { Ok(()) } else { fail("программа завершилась с ошибкой") }
}

fn save(path: &Path, l: &Limits) -> Result<()> {
    fs::create_dir_all(path.parent().expect("папка есть"))?;
    let new = path.with_extension("new");
    fs::write(&new, serde_json::to_string(l)?)?;
    fs::rename(new, path)
}

/// Что именно уходит в журнал: команда или название действия. Из команды служба возьмёт только имя программы.
fn told_words(said: &Value) -> Option<Value> {
    let tool = said["tool_name"].as_str()?;
    let command = said["tool_input"]["command"].as_str().filter(|_| tool == "Bash");
    // Эти поля есть только у Codex.
    let by = if said["turn_id"].is_string() { "Codex" } else { "Claude Code" };
    Some(command.map_or_else(|| json!({"by": by, "tool": tool}), |c| json!({"by": by, "command": c.chars().take(200).collect::<String>()})))
}

/// Хук программы перед командой или правкой файла. Код 2 останавливает её: нет журнала, нет и дела.
fn told() -> Result<()> {
    let record = || -> Result<()> {
        let mut text = String::new();
        std::io::stdin().take(16 << 20).read_to_string(&mut text)?;
        let words = told_words(&serde_json::from_str(&text)?).ok_or_else(|| Error::other("непонятное сообщение"))?;
        let mut s = UnixStream::connect(MCP)?;
        s.set_read_timeout(Some(Duration::from_secs(12)))?;
        s.write_all(format!("{}\n", json!({"jsonrpc": "2.0", "id": 1, "method": "agos/told", "params": words})).as_bytes())?;
        let mut reply = String::new();
        BufReader::new(s.take(4096)).read_line(&mut reply)?;
        if serde_json::from_str::<Value>(&reply)?["result"].is_object() { Ok(()) } else { fail("записи нет") }
    };
    if let Err(e) = record() {
        eprintln!("Журнал AgOS не ответил ({e}), поэтому команда не выполнена. Скажи об этом человеку.");
        std::process::exit(2);
    }
    Ok(())
}

/// Строка состояния Claude Code: программа сама присылает сюда пределы подписки.
fn claude_limits(said: &Value) -> Option<Limits> {
    let window = |name: &str| {
        let w = &said["rate_limits"][name];
        Some(Window { used: w["used_percentage"].as_f64()?, resets: w["resets_at"].as_f64()? as u64 })
    };
    let l = Limits { hours: window("five_hour"), week: window("seven_day"), at: now() };
    (l.hours.is_some() || l.week.is_some()).then_some(l)
}

fn status() -> Result<()> {
    let mut text = String::new();
    std::io::stdin().take(1 << 20).read_to_string(&mut text)?;
    let said: Value = serde_json::from_str(&text)?;
    let model = said["model"]["display_name"].as_str().unwrap_or("Claude");
    match claude_limits(&said) {
        Some(l) => {
            save(&Path::new(HOME).join(LIMITS), &l)?;
            println!("{model}  {}", l.words(now()));
        }
        None => println!("{model}"),
    }
    Ok(())
}

/// Окна Codex различаются длиной: пять часов это 300 минут, неделя 10080.
fn windows(said: &Value) -> Option<Limits> {
    let mut l = Limits { at: now(), ..Limits::default() };
    for name in ["primary", "secondary"] {
        let w = &said["rateLimits"][name];
        let (Some(used), Some(resets)) = (w["usedPercent"].as_f64(), w["resetsAt"].as_u64()) else { continue };
        let place = if w["windowDurationMins"].as_u64().unwrap_or(0) > 1440 { &mut l.week } else { &mut l.hours };
        *place = Some(Window { used, resets });
    }
    (l.hours.is_some() || l.week.is_some()).then_some(l)
}

fn codex_limits(a: &Account) -> Result<()> {
    let program = installed("codex").ok_or_else(|| Error::other("Codex не поставлен"))?;
    prepare(a)?;
    let mut c = Command::new("timeout").args(["20", "bwrap"]).args(sandbox(a, &program, None)).arg("app-server").stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
    let mut to = c.stdin.take().expect("труба есть");
    let mut found = None;
    let asks = [
        json!({"method": "initialize", "id": 1, "params": {"clientInfo": {"name": "agos", "title": "AgOS", "version": env!("CARGO_PKG_VERSION")}}}),
        json!({"method": "initialized", "params": {}}),
        json!({"method": "account/rateLimits/read", "id": 2}),
    ];
    if asks.iter().all(|m| writeln!(to, "{m}").is_ok()) {
        for l in BufReader::new(c.stdout.take().expect("труба есть")).lines().map_while(Result::ok) {
            let said: Value = serde_json::from_str(&l).unwrap_or_default();
            if said["id"] == 2 {
                found = windows(&said["result"]);
                break;
            }
        }
    }
    drop(to);
    let _ = c.kill();
    let _ = c.wait();
    match found {
        Some(l) => save(&a.outside_limits(), &l),
        None => fail("Codex не назвал пределов: вход не сделан или работает ключ API"),
    }
}

fn browse(url: &str) -> Result<()> {
    if !good_link(url) {
        return fail("открываются только адреса сайтов");
    }
    writeln!(UnixStream::connect(Path::new(LINKS).join("sock"))?, "{url}")
}

fn go(words: &[String]) -> Result<()> {
    let account = |id: &str| Account::from_id(id).ok_or_else(|| Error::other("такого агента нет"));
    match words {
        [w, id, task @ ..] if w == "run" => run(&account(id)?, task),
        [w, id, args @ ..] if w == "exec" => exec(&account(id)?, args),
        [w] if w == "told" => told(),
        [w, id] if w == "limits" => codex_limits(&account(id)?),
        [w, kind] if w == "install" && code::KINDS.iter().any(|k| k.id == kind) => install(kind, true).map(|p| println!("{}", p.display())),
        [w] if w == "status" => status(),
        [w, url] if w == "browse" => browse(url),
        _ => fail("agos-code run АГЕНТ [new | game | crash НОМЕР] | limits АГЕНТ | install claude|codex"),
    }
}

fn main() {
    let words: Vec<String> = env::args().skip(1).collect();
    if let Err(e) = go(&words) {
        eprintln!("\n{e}");
        // Окно закрылось бы вместе с объяснением.
        if words.first().is_some_and(|w| w == "run") {
            let _ = line("Enter закроет окно. ");
        }
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_gets_who_and_what() {
        let claude = json!({"tool_name": "Bash", "tool_input": {"command": "git status"}});
        assert_eq!(told_words(&claude), Some(json!({"by": "Claude Code", "command": "git status"})));
        let codex = json!({"turn_id": "1", "tool_name": "apply_patch", "tool_input": {"command": "*** Begin"}});
        assert_eq!(told_words(&codex), Some(json!({"by": "Codex", "tool": "apply_patch"})));
        assert_eq!(told_words(&json!({})), None);
    }

    #[test]
    fn digest_from_npm() {
        let zero = format!("sha512-{}==", "A".repeat(86));
        assert_eq!(digest(&zero), Some("00".repeat(64)));
        assert_eq!(digest(&format!("sha512-{}==", "/".repeat(85) + "w")), Some("ff".repeat(64)));
        assert_eq!(digest("sha1-AAAA"), None);
        assert_eq!(digest("sha512-AAAA"), None);
    }

    #[test]
    fn only_sites_are_opened() {
        for good in ["https://claude.ai/oauth?x=1&y=%20", "http://localhost:1455/auth"] {
            assert!(good_link(good), "{good}");
        }
        for bad in ["file:///etc/passwd", "--help", "https://", "https://a b", "http://192.168.1.1/", "https://a\n--x", "javascript:1"] {
            assert!(!good_link(bad), "{bad}");
        }
    }

    #[test]
    fn versions_are_folders() {
        assert!(good_version("2.1.352") && good_version("0.180.0-alpha.1"));
        assert!(!good_version("../x") && !good_version("") && !good_version("current"));
    }

    #[test]
    fn limits_from_both() {
        let claude = json!({"rate_limits": {"five_hour": {"used_percentage": 23.5, "resets_at": 1738425600}, "seven_day": {"used_percentage": 41.2, "resets_at": 1738857600}}});
        let l = claude_limits(&claude).unwrap();
        assert_eq!((l.hours.unwrap().used, l.week.unwrap().resets), (23.5, 1_738_857_600));
        assert_eq!(claude_limits(&json!({"model": {}})), None);
        let codex = json!({"rateLimits": {"primary": {"usedPercent": 25, "windowDurationMins": 300, "resetsAt": 5}, "secondary": {"usedPercent": 60, "windowDurationMins": 10080, "resetsAt": 9}}});
        let l = windows(&codex).unwrap();
        assert_eq!((l.hours.unwrap().used, l.week.unwrap().used), (25.0, 60.0));
        assert_eq!(windows(&json!({"rateLimits": {"primary": null}})), None);
    }

    #[test]
    fn work_has_sudo_and_the_account_as_home() {
        let a = Account::from_id("claude:Личный").unwrap();
        let c = full(&a, Path::new("/p"));
        let of = |name: &str| c.get_envs().find(|(n, _)| *n == name).and_then(|(_, v)| v).unwrap().to_string_lossy().into_owned();
        assert_eq!(c.get_program(), "/p/claude");
        assert!(of("PATH").starts_with("/usr/libexec/agos/full:/p:"));
        assert!(of("HOME").ends_with("accounts/claude/Личный"));
    }

    #[test]
    fn services_and_files_stay_outside() {
        let a = Account::from_id("codex:Работа").unwrap();
        let args: Vec<String> = sandbox(&a, Path::new("/p"), None).iter().map(|s| s.to_string_lossy().into_owned()).collect();
        let binds: Vec<&String> = args.iter().enumerate().filter(|(_, w)| w.starts_with("--bind")).map(|(i, _)| &args[i + 1]).collect();
        assert_eq!(binds.len(), 3, "{binds:?}");
        assert!(binds[0] == "/run/agos/mcp.sock" && binds[1].ends_with("accounts/codex/Работа") && binds[2].ends_with("/Агенты"));
        assert!(args.iter().any(|w| w == "--clearenv") && args.last().unwrap().ends_with("bin/codex"));
    }
}
