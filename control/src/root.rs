//! `agos-root`: руки своего ИИ (ADR 0038). Единственная служба прав, которая работает от root.
//!
//! Слушает только брокера и сама ничего не решает: что можно и о чём спросить, решено до неё.
//! Файлы и команды человека выполняет отдельный процесс от его имени (`--as-human`), от root идут
//! только системная команда и установка программ.

use crate::command::{self, Shell, hidden, limit};
use crate::disk::Disk;
use crate::doctor::Doctor;
use crate::kernel::{self, Change, Kernel, Look};
use crate::peer::{self, User};
use crate::tools::{Ask, Job, Reply};
use crate::trouble::Logs;
use crate::wire;
use std::io::{BufReader, Result, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

type Res<T> = std::result::Result<T, String>;

/// Всё, что умеет эта служба. Остальные просьбы брокер относит в `agos-tools`.
pub fn ours(tool: &str) -> bool {
    tool.starts_with("disk.") || tool.starts_with("shell.") || tool.starts_with("program.") || tool.starts_with("site.") || tool.starts_with("system.doctor.") || tool.starts_with("kernel.") || ["system.run", "log.read", "system.repair", "system.focus"].contains(&tool)
}

/// Сколько ждать дела. Скачать большую программу на медленной сети это минуты.
pub fn patience(tool: &str) -> Duration {
    Duration::from_secs(match tool {
        "program.install" | "program.remove" => 3600,
        "system.run" | "shell.change" | "kernel.build" => 600,
        "system.repair" => 180,
        "system.doctor.services" => 150,
        "system.doctor.check" => 40,
        "shell.run" => 120,
        _ => 30,
    })
}

pub struct Root {
    pub home: PathBuf,
    pub bwrap: PathBuf,
    /// Установка программ: проверяет место, держит замок, говорит по-русски.
    pub program: PathBuf,
    /// Починка Wi‑Fi и браузера.
    pub fix: PathBuf,
    /// Режим фокуса: замораживает фоновые программы.
    pub focus: PathBuf,
    /// Сайты как приложения (`agos-site`), запускается от человека.
    pub site: PathBuf,
    /// Сборка своего ядра (`agos-kernel`).
    pub builder: PathBuf,
    /// Где доктор и команды ядра ищут систему: `/`, в тестах временная папка.
    pub system: PathBuf,
    /// Кто такой человек. `None`: служба уже работает от него, так в тестах и в `--as-human`.
    pub human: Option<User>,
}

impl Default for Root {
    fn default() -> Root {
        Root { home: "/home/agos".into(), bwrap: "/usr/bin/bwrap".into(), program: "/usr/sbin/agos-program".into(), fix: "/usr/sbin/agos-fix".into(), focus: "/usr/libexec/agos-focus".into(), site: "/usr/bin/agos-site".into(), builder: "/usr/sbin/agos-kernel".into(), system: "/".into(), human: None }
    }
}

/// Имена пакетов Alpine: ключи apk сюда не пройдут.
fn packages(said: &str) -> Res<Vec<&str>> {
    let names: Vec<&str> = said.split_whitespace().collect();
    let plain = |n: &&str| n.len() <= 80 && n.starts_with(|c: char| c.is_ascii_alphanumeric()) && n.chars().all(|c| c.is_ascii_alphanumeric() || "+-_.".contains(c));
    if names.is_empty() || names.len() > 20 || !names.iter().all(plain) {
        return Err("Нужно точное имя программы латиницей. Сначала найдите его".into());
    }
    Ok(names)
}

impl Root {
    pub fn logs(&self) -> Logs {
        Logs { home: self.home.clone(), human: self.human.map(|u| u.uid), ..Logs::default() }
    }

    fn doctor(&self) -> Doctor {
        Doctor::at(&self.system, self.logs())
    }

    fn kernel(&self) -> Kernel {
        Kernel { system: self.system.clone() }
    }

    fn look(&self, what: Look, gone: &dyn Fn() -> bool) -> Res<String> {
        let kernel = self.kernel();
        match what {
            Look::Info => Ok(kernel.info()),
            Look::Log(find) => Ok(Kernel::log(&Kernel::program("/bin/dmesg".as_ref(), &[])?, &find)),
            Look::Param(name) => kernel.param(&name),
            Look::Module(name) => Kernel::program("/sbin/modinfo".as_ref(), &[&name]),
            Look::Build => {
                let mut c = Command::new(&self.builder);
                c.arg("status");
                self.shell(c, false, "kernel.read", gone)
            }
        }
    }

    fn change_kernel(&self, what: Change) -> Res<String> {
        match what {
            Change::Set(name, value) => self.kernel().set(&name, &value),
            Change::Load(m) => Kernel::program("/sbin/modprobe".as_ref(), &["--", &m]).map(|_| format!("Модуль {m} загружен")),
            Change::Unload(m) => Kernel::program("/sbin/modprobe".as_ref(), &["-r", "--", &m]).map(|_| format!("Модуль {m} выгружен")),
        }
    }

    fn disk(&self) -> Disk {
        Disk { home: self.home.clone() }
    }

    fn site_command(&self, args: &[&str]) -> Res<String> {
        let mut c = Command::new(&self.site);
        c.args(args);
        let said = self.shell(c, true, "site", &|| false)?;
        match said.strip_prefix("Код ошибки ") {
            Some(why) => Err(why.trim().lines().last().unwrap_or("").trim_start_matches("agos-site: ").to_string()),
            None => Ok(said),
        }
    }

    /// Что произойдёт, словами для человека. Ничего не меняет.
    pub fn prepare(&self, job: &Job) -> Res<Reply> {
        let ready = |object: String, text: String, details: &str| Ok(Reply::Ready { job: Job { tool: job.tool.clone(), object, text }, details: details.into(), reversible: false });
        match job.tool.as_str() {
            "shell.run" | "shell.change" | "system.run" => {
                let (object, text, _) = Shell::default().prepare(&job.text)?;
                ready(object, text, match job.tool.as_str() {
                    "shell.run" => "",
                    "shell.change" => "Команда может изменить любой ваш файл. Отменить это AgOS не сможет",
                    _ => "Это открывает ИИ команды от root до выключения: дальше спрашивать не буду. Отменить сделанное AgOS не сможет",
                })
            }
            "log.read" => {
                let name = job.object.trim();
                if name.chars().count() > 60 || name.chars().any(|c| hidden(c) || c == '\n') {
                    return Err("Непонятно, чьи записи читать".into());
                }
                ready(name.into(), String::new(), "")
            }
            "system.repair" => match job.object.as_str() {
                "wifi" => ready("wifi".into(), String::new(), "Запустить модуль Wi‑Fi и сеть заново. Интернет на минуту пропадёт"),
                "browser" => ready("browser".into(), String::new(), "Закрыть браузер и до выключения компьютера открывать его без видеокарты. Несохранённое на сайтах пропадёт"),
                _ => Err("Это AgOS чинить не умеет".into()),
            },
            "system.focus" => {
                let front = job.text.trim();
                let plain = front.len() <= 64 && front.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c));
                if !["on", "off"].contains(&job.object.as_str()) || !plain {
                    return Err("Непонятно, включить или выключить тишину".into());
                }
                ready(job.object.clone(), front.into(), "")
            }
            "kernel.read" => {
                kernel::look(&job.object)?;
                ready(job.object.trim().into(), String::new(), "")
            }
            "kernel.change" => {
                let details = kernel::change(&job.object)?.details();
                ready(job.object.trim().into(), String::new(), &details)
            }
            "kernel.build" => {
                let details = match job.object.trim() {
                    "start" => "Скачать исходники ядра и собрать своё. Это долго и занимает несколько гигабайт",
                    "package" => "Собрать пакет для пробной установки своего ядра",
                    "install" => "Записать своё ядро во вторую копию системы. Оно запустится на одну пробу, дальше вернётся заводское",
                    "stop" => "Остановить сборку ядра",
                    "clean" => "Удалить исходники и сборку ядра",
                    _ => return Err("Можно: start, package, install, stop, clean".into()),
                };
                ready(job.object.trim().into(), String::new(), details)
            }
            "system.doctor.check" => ready(String::new(), String::new(), ""),
            "system.doctor.sound" => {
                if self.doctor().silent().is_empty() {
                    return Err("Звук не выключен, чинить нечего".into());
                }
                ready(String::new(), String::new(), "Снять выключение в микшере, поставить 50 % там, где громкость на нуле, и запомнить это")
            }
            "system.doctor.services" => {
                let names = self.doctor().stopped();
                if names.is_empty() {
                    return Err("Все службы AgOS, которые можно запустить, работают".into());
                }
                let details = format!("Запустить: {}", names.join(", "));
                ready(names.join(" "), String::new(), &details)
            }
            "program.find" => {
                let words = job.object.trim();
                if words.is_empty() || words.len() > 100 || words.starts_with('-') || words.chars().any(|c| hidden(c) || c == '\n') {
                    return Err("Непонятно, какую программу искать".into());
                }
                ready(words.into(), String::new(), "")
            }
            "program.install" | "program.remove" => {
                let names = packages(&job.object)?.join(" ");
                let details = if job.tool == "program.install" { format!("Установить: {names}") } else { format!("Удалить: {names}") };
                ready(names, String::new(), &details)
            }
            "site.add" => {
                let (url, title) = (job.object.trim(), job.text.trim());
                let plain = |s: &str| s.chars().count() <= 200 && !s.starts_with('-') && !s.chars().any(|c| hidden(c) || c == '\n');
                if url.is_empty() || !url.contains('.') || url.contains(char::is_whitespace) || !plain(url) || !plain(title) {
                    return Err("Нужен адрес сайта, например mail.kz".into());
                }
                ready(url.into(), title.into(), &format!("Добавить сайт {url} как приложение"))
            }
            "site.remove" => {
                // Человек называет сайт своим именем, а удаляется запись.
                let said = job.object.trim().to_lowercase();
                let list = self.site_command(&["list"])?;
                let found = list.lines().filter_map(|l| l.split_once('\t')).find(|(id, rest)| *id == said || rest.split('\t').next().is_some_and(|n| n.to_lowercase() == said));
                let Some((id, rest)) = found else { return Err("Такого сайта среди приложений нет".into()) };
                let name = rest.split('\t').next().unwrap_or(id);
                ready(id.into(), String::new(), &format!("Удалить приложение «{name}» вместе с сохранённым входом на сайт. Отменить это AgOS не сможет"))
            }
            _ => self.as_human(&Ask::Prepare(job.clone())),
        }
    }

    pub fn run(&self, job: &Job, gone: &dyn Fn() -> bool) -> Res<Reply> {
        let done = |said: String| Ok(Reply::Done { said, undo: None });
        match job.tool.as_str() {
            "shell.run" => done(self.shell(self.sealed(&job.text), true, "shell.run", gone)?),
            "shell.change" => done(self.shell(self.guarded(&job.text), true, "shell.change", gone)?),
            "system.run" => done(self.shell(self.plain(&job.text), false, "system.run", gone)?),
            "log.read" => done(serde_json::to_string(&self.logs().read(&job.object)).map_err(|e| e.to_string())?),
            "system.repair" => {
                let mut c = Command::new(&self.fix);
                c.arg(&job.object);
                // Брошенная посередине починка оставила бы человека без сети.
                let said = self.shell(c, false, "system.repair", &|| false)?;
                let last = said.trim().lines().last().unwrap_or("").to_string();
                if said.starts_with("Код ошибки ") || said.starts_with("Остановлено") { Err(last) } else { done(last) }
            }
            "system.focus" => {
                let mut c = Command::new(&self.focus);
                c.arg(&job.object).arg(&job.text);
                // Брошенная посередине заморозка оставила бы программы спящими без сторожа.
                let said = self.shell(c, false, "system.focus", &|| false)?;
                let last = said.trim().lines().last().unwrap_or("").to_string();
                if said.starts_with("Код ошибки ") || said.starts_with("Остановлено") { Err(last) } else { done(last) }
            }
            "site.add" => {
                let mut args = vec!["add", &job.object];
                args.extend(Some(job.text.as_str()).filter(|t| !t.is_empty()));
                let id = self.site_command(&args)?;
                done(format!("Сайт {} теперь приложение на экране ({})", job.object, id.trim()))
            }
            "site.remove" => {
                self.site_command(&["remove", &job.object])?;
                done("Приложение удалено".into())
            }
            "kernel.read" => done(self.look(kernel::look(&job.object)?, gone)?),
            "kernel.change" => done(self.change_kernel(kernel::change(&job.object)?)?),
            "kernel.build" => {
                let word = job.object.trim();
                if !["start", "package", "install", "stop", "clean"].contains(&word) {
                    return Err("Можно: start, package, install, stop, clean".into());
                }
                let mut c = Command::new(&self.builder);
                c.arg(word);
                let said = self.shell(c, false, "kernel.build", &|| false)?;
                match said.strip_prefix("Код ошибки ") {
                    Some(why) => Err(why.trim().to_string()),
                    None => done(said.trim().to_string()),
                }
            }
            "system.doctor.check" => done(self.doctor().check()),
            "system.doctor.sound" => done(self.doctor().unmute()?),
            "system.doctor.services" => done(self.doctor().start(&job.object)?),
            "program.find" => {
                let mut c = Command::new(&self.program);
                c.arg("find").args(job.object.split_whitespace());
                done(found(&self.shell(c, true, "program.find", gone)?))
            }
            "program.install" | "program.remove" => {
                let mut c = Command::new(&self.program);
                c.arg(if job.tool == "program.install" { "add" } else { "del" }).args(packages(&job.object)?);
                // Прерванная установка хуже законченной, поэтому ушёл ли человек, не смотрим.
                let said = self.shell(c, false, &job.tool, &|| false)?;
                // Ход установки длинный, итог в последних строках.
                let tail = |s: &str| s.trim().lines().rev().take(3).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
                match said.strip_prefix("Код ошибки ").or_else(|| said.strip_prefix("Остановлено: ")) {
                    Some(why) => Err(tail(why)),
                    None => done(tail(&said)),
                }
            }
            _ => self.as_human(&Ask::Run(job.clone())),
        }
    }

    /// Команда, которой не нужен вопрос: система и файлы видны, запись только в папку «ИИ»,
    /// сети, служб AgOS и чужих процессов нет.
    fn sealed(&self, command: &str) -> Command {
        let mut c = Command::new(&self.bwrap);
        let work = self.disk().work();
        c.args(["--unshare-all", "--die-with-parent", "--new-session", "--ro-bind", "/", "/", "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--tmpfs", "/run", "--bind"]);
        c.arg(&work).arg(&work).arg("--chdir").arg(&work).args(["--", "/bin/sh", "-c", command]);
        c
    }

    /// Команда с файлами человека после «да»: пишет везде, куда может человек, но не в правила и навыки
    /// агентов (ADR 0052). Их меняют только `disk.write_rules` и `disk.trash_rules`, каждый раз с вопросом.
    fn guarded(&self, command: &str) -> Command {
        let mut c = Command::new(&self.bwrap);
        c.args(["--die-with-parent", "--dev-bind", "/", "/"]);
        let shared = self.home.join(".agents");
        // Чтобы правила не подменили, переименовав папку над ними, каждая такая папка сама становится
        // точкой монтирования: её тогда не переименовать.
        let rules = self.disk().rules();
        let mut above: Vec<&Path> = rules.iter().flat_map(|r| r.ancestors().skip(1)).filter(|a| a.starts_with(&self.home) && *a != self.home).collect();
        above.sort();
        above.dedup();
        for dir in above.into_iter().filter(|d| d.is_dir()) {
            c.arg("--bind").arg(dir).arg(dir);
        }
        for r in rules.iter().filter(|r| r.exists()) {
            c.arg("--ro-bind").arg(r).arg(r);
        }
        // Папки ещё нет: на её месте пустая и только для чтения, иначе команда завела бы свои правила.
        if !shared.exists() {
            c.arg("--tmpfs").arg(&shared).arg("--remount-ro").arg(&shared);
        }
        c.args(["--", "/bin/sh", "-c", command]);
        c
    }

    fn plain(&self, command: &str) -> Command {
        let mut c = Command::new("/bin/sh");
        c.args(["-c", command]);
        c
    }

    fn shell(&self, mut c: Command, human: bool, tool: &str, gone: &dyn Fn() -> bool) -> Res<String> {
        let odd = |e: std::io::Error| format!("Команда не запустилась: {e}");
        if human {
            self.become_human(&mut c);
        }
        let sealed = tool == "shell.run";
        let work = self.disk().work();
        let (out, into) = std::io::pipe().map_err(odd)?;
        c.env_clear().env("PATH", "/usr/local/bin:/usr/bin:/bin:/usr/local/sbin:/usr/sbin:/sbin").env("LANG", "C.UTF-8").env("PYTHONDONTWRITEBYTECODE", "1");
        c.env("HOME", if human { self.home.as_os_str() } else { "/root".as_ref() });
        c.current_dir(if work.is_dir() { &work } else { &self.home });
        c.stdin(Stdio::null()).stdout(into.try_clone().map_err(odd)?).stderr(into);
        // SAFETY: между fork и exec только системные вызовы без памяти.
        unsafe {
            c.pre_exec(move || {
                libc::umask(0o022);
                if sealed {
                    limit(libc::RLIMIT_AS as _, 8 << 30);
                    limit(libc::RLIMIT_FSIZE as _, 1 << 30);
                    limit(libc::RLIMIT_NPROC as _, 4096);
                    limit(libc::RLIMIT_CORE as _, 0);
                    // Долгий счёт не должен отнимать процессор у экрана.
                    libc::setpriority(libc::PRIO_PROCESS as _, 0, 10);
                }
                Ok(())
            });
        }
        // По замку в этой папке `agos-site` видит, что окно сайта открыто.
        if human && let Some(u) = self.human {
            c.env("XDG_RUNTIME_DIR", format!("/run/user/{}", u.uid));
        }
        command::finish(c, out, patience(tool), gone)
    }

    fn become_human(&self, c: &mut Command) {
        let Some(u) = self.human else { return };
        // Дополнительные группы root библиотека снимает сама, когда задан uid.
        c.uid(u.uid).gid(u.gid);
        // SAFETY: один системный вызов без памяти.
        unsafe {
            c.pre_exec(|| if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0 { Ok(()) } else { Err(std::io::Error::last_os_error()) });
        }
    }

    /// Файлы трогает процесс с правами человека: ссылка в чужое место ему ничего не даст.
    fn as_human(&self, ask: &Ask) -> Res<Reply> {
        if self.human.is_none() {
            let disk = self.disk();
            return match ask {
                Ask::Prepare(j) => disk.prepare(j),
                Ask::Run(j) => disk.run(j),
            };
        }
        let odd = |e: std::io::Error| {
            eprintln!("agos-root: {e}");
            "Служба файлов не запустилась".to_string()
        };
        let mut c = Command::new("/proc/self/exe");
        self.become_human(&mut c);
        c.arg("--as-human").env_clear().current_dir("/").stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = c.spawn().map_err(odd)?;
        let line = serde_json::to_vec(ask).map_err(|e| e.to_string())?;
        // Ответ приходит только после конца просьбы, поэтому трубы друг друга не ждут.
        child.stdin.take().ok_or("Служба файлов не запустилась")?.write_all(&line).map_err(odd)?;
        let out = child.wait_with_output().map_err(odd)?;
        match serde_json::from_slice(&out.stdout) {
            Ok(Reply::Error(why)) => Err(why),
            Ok(reply) => Ok(reply),
            Err(e) => Err(odd(std::io::Error::other(e))),
        }
    }
}

/// Строки `имя, версия, байты, installed, system или -, описание, русское название` через табуляцию.
fn found(tsv: &str) -> String {
    let line = |l: &str| {
        let [name, _, _, state, about, ref title @ ..] = l.split('\t').collect::<Vec<_>>()[..] else { return None };
        let title = title.first().filter(|t| !t.is_empty()).map(|t| format!(" ({t})")).unwrap_or_default();
        Some(format!("{name}{title}{}: {about}", match state { "installed" => ", уже установлена", "system" => ", уже есть в системе", _ => "" }))
    };
    let all: Vec<String> = tsv.lines().filter_map(line).take(15).collect();
    if all.is_empty() { if tsv.trim().is_empty() { "Такой программы не нашлось".into() } else { tsv.trim().into() } } else { all.join("\n") }
}

/// Второе лицо службы: одна просьба на входе, один ответ на выходе.
pub fn as_human() -> Result<()> {
    if peer::me().uid == 0 {
        return Err(std::io::Error::other("файлы человека не трогают от root"));
    }
    let ask: Ask = serde_json::from_reader(std::io::stdin())?;
    let reply = Root::default().as_human(&ask).unwrap_or_else(Reply::Error);
    serde_json::to_writer(std::io::stdout(), &reply)?;
    Ok(())
}

pub fn serve(root: Root, listener: &UnixListener, client: u32) {
    let root = Arc::new(root);
    for s in listener.incoming().flatten() {
        if peer::uid_of(&s).ok() != Some(client) {
            continue;
        }
        let root = root.clone();
        // Установка идёт минутами, файлы в это время должны открываться.
        std::thread::spawn(move || {
            if let Err(e) = answer(&s, &root) {
                eprintln!("agos-root: {e}");
            }
        });
    }
}

fn answer(s: &UnixStream, root: &Root) -> Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let reply = match wire::receive(&mut BufReader::new(s))? {
        Ask::Prepare(j) if ours(&j.tool) => root.prepare(&j),
        Ask::Run(j) if ours(&j.tool) => root.run(&j, &|| peer::gone(s)),
        _ => Err("Этого AgOS пока не умеет".into()),
    };
    wire::send(s, &reply.unwrap_or_else(Reply::Error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn root(name: &str) -> Root {
        let home = std::env::temp_dir().join(format!("agos-root-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("ИИ")).unwrap();
        fs::write(home.join("тайна.txt"), "письмо\n").unwrap();
        let program = home.join("program");
        fs::write(&program, "#!/bin/sh\n[ $1 = find ] && printf 'gimp\\t3.0\\t5\\tinstalled\\tРедактор картинок\\tГИМП\\nkrita\\t5\\t5\\t-\\tРисование\\n' && exit\n[ $2 = bad ] && echo Нет места && exit 1\necho Качаю\necho Готово: $*\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        Root { home, program, ..Root::default() }
    }
    fn act(r: &Root, tool: &str, object: &str, text: &str) -> Res<String> {
        let Reply::Ready { job, .. } = r.prepare(&Job { tool: tool.into(), object: object.into(), text: text.into() })? else { panic!() };
        let Reply::Done { said, .. } = r.run(&job, &|| false)? else { panic!() };
        Ok(said)
    }

    #[test]
    fn quiet_runs_the_focus_script() {
        let mut r = root("focus");
        r.focus = r.home.join("focus");
        fs::write(&r.focus, "#!/bin/sh\necho \"$1 $2\"\n").unwrap();
        fs::set_permissions(&r.focus, fs::Permissions::from_mode(0o755)).unwrap();
        let job = |object: &str, text: &str| Job { tool: "system.focus".into(), object: object.into(), text: text.into() };
        assert!(r.prepare(&job("stop", "")).is_err());
        assert!(r.prepare(&job("on", "a; reboot")).is_err());
        let Ok(Reply::Ready { job, .. }) = r.prepare(&job("on", "agos-browser")) else { panic!("не готово") };
        assert!(matches!(r.run(&job, &|| false), Ok(Reply::Done { said, .. }) if said == "on agos-browser"));
    }

    #[test]
    fn programs_are_found_and_installed() {
        let r = root("program");
        assert_eq!(act(&r, "program.find", "картинки", "").unwrap(), "gimp (ГИМП), уже установлена: Редактор картинок\nkrita: Рисование");
        assert_eq!(act(&r, "program.install", " krita  mpv", "").unwrap(), "Качаю\nГотово: add krita mpv");
        assert_eq!(act(&r, "program.remove", "krita", "").unwrap(), "Качаю\nГотово: del krita");
        assert!(act(&r, "program.install", "bad", "").unwrap_err().ends_with("Нет места"));
        for bad in ["", "--root=/x", "a;b", "../x", "крита"] {
            assert!(act(&r, "program.install", bad, "").is_err(), "{bad}");
        }
    }

    #[test]
    fn sites_become_apps() {
        let r = root("site");
        let site = r.home.join("site");
        fs::write(&site, "#!/bin/sh\n[ $1 = add ] && echo agos-site-mail-kz && exit\n[ $1 = list ] && printf 'agos-site-mail-kz\\tПочта\\thttps://mail.kz\\n' && exit\n[ $2 = agos-site-mail-kz ]\n").unwrap();
        fs::set_permissions(&site, fs::Permissions::from_mode(0o755)).unwrap();
        let r = Root { site, ..r };
        assert_eq!(act(&r, "site.add", "mail.kz", "Почта").unwrap(), "Сайт mail.kz теперь приложение на экране (agos-site-mail-kz)");
        assert_eq!(act(&r, "site.remove", "почта", "").unwrap(), "Приложение удалено");
        for bad in [("site.add", "--x.kz"), ("site.add", "два слова.kz"), ("site.remove", "нет такого")] {
            assert!(act(&r, bad.0, bad.1, "").is_err(), "{bad:?}");
        }
    }

    #[test]
    fn repair_says_what_came_out() {
        let r = root("repair");
        let fix = r.home.join("fix");
        fs::write(&fix, "#!/bin/sh\necho лишнее\n[ $1 = wifi ] && echo Модуль не ответил && exit 1\necho Браузер закрыт\n").unwrap();
        fs::set_permissions(&fix, fs::Permissions::from_mode(0o755)).unwrap();
        let r = Root { fix, ..r };
        assert_eq!(act(&r, "system.repair", "browser", "").unwrap(), "Браузер закрыт");
        assert_eq!(act(&r, "system.repair", "wifi", "").unwrap_err(), "Модуль не ответил");
        assert!(act(&r, "system.repair", "rm -rf /", "").is_err());
        assert!(act(&r, "log.read", "browser", "").unwrap().contains("\"how\":"));
        assert!(act(&r, "log.read", "a\nb", "").is_err());
    }

    #[test]
    fn open_command_cannot_touch_the_rules() {
        let r = root("rules");
        if !Command::new(&r.bwrap).args(["--dev-bind", "/", "/", "true"]).status().is_ok_and(|s| s.success()) {
            return eprintln!("пропущено: bwrap здесь не работает");
        }
        let run = |c: &str| act(&r, "shell.change", "", c).unwrap_or_else(|e| e);
        // Правил ещё нет: завести их команда тоже не может.
        run("mkdir -p $HOME/.agents/skills/x; echo y > $HOME/.agents/AGENTS.md");
        assert!(!r.home.join(".agents/AGENTS.md").exists() && !r.home.join(".agents/skills").exists());
        fs::create_dir_all(r.home.join(".agents/skills")).unwrap();
        fs::create_dir_all(r.home.join("Мои/цены")).unwrap();
        fs::write(r.home.join(".agents/AGENTS.md"), "правило\n").unwrap();
        fs::write(r.home.join("Мои/цены/SKILL.md"), "навык\n").unwrap();
        std::os::unix::fs::symlink(r.home.join("Мои/цены"), r.home.join(".agents/skills/цены")).unwrap();
        run("cd $HOME; echo чужое > .agents/AGENTS.md; echo чужое > Мои/цены/SKILL.md; rm -rf .agents Мои; mv .agents a; mv Мои b");
        assert_eq!(fs::read_to_string(r.home.join(".agents/AGENTS.md")).unwrap(), "правило\n");
        assert_eq!(fs::read_to_string(r.home.join("Мои/цены/SKILL.md")).unwrap(), "навык\n");
        // Остальное рядом команда меняет как раньше.
        run("cd $HOME; echo x > Мои/рядом.txt");
        assert!(r.home.join("Мои/рядом.txt").exists());
    }

    #[test]
    fn open_command_does_not_wait_for_what_it_left_behind() {
        let r = root("change");
        let began = std::time::Instant::now();
        assert_eq!(act(&r, "shell.change", "", "echo x > ../тайна.txt; sleep 30 & echo раз").unwrap(), "раз\n");
        assert!(began.elapsed() < Duration::from_secs(5));
        assert_eq!(fs::read_to_string(r.home.join("тайна.txt")).unwrap(), "x\n");
        // Человек ушёл: команда остановлена.
        let job = Job { tool: "shell.change".into(), object: "sleep".into(), text: "sleep 30".into() };
        assert!(matches!(r.run(&job, &|| true), Ok(Reply::Done { said, .. }) if said.starts_with("Остановлено")));
    }

    #[test]
    fn sealed_command_sees_everything_and_changes_only_its_folder() {
        if !Command::new("/usr/bin/bwrap").args(["--unshare-all", "--ro-bind", "/", "/", "--proc", "/proc", "true"]).status().is_ok_and(|s| s.success()) {
            return eprintln!("пропущено: bwrap здесь не работает");
        }
        let r = root("sealed");
        // Папка теста лежит в /tmp, а внутри /tmp свой: проверяем там, где он не мешает.
        let home = PathBuf::from(format!("/var/tmp/agos-root-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        fs::create_dir_all(home.join("ИИ")).unwrap();
        fs::write(home.join("тайна.txt"), "письмо\n").unwrap();
        let r = Root { home: home.clone(), ..r };
        assert_eq!(act(&r, "shell.run", "", "echo 'print(6*7)' > a.py; cat ../тайна.txt a.py").unwrap(), "письмо\nprint(6*7)\n");
        assert!(home.join("ИИ/a.py").exists());
        for bad in ["echo x > ../тайна.txt", "rm ../тайна.txt", "touch /etc/agos-test"] {
            assert!(act(&r, "shell.run", "", bad).unwrap().starts_with("Код ошибки"), "{bad}");
        }
        assert_eq!(act(&r, "shell.run", "", "ls /run | wc -l; tail -n +3 /proc/net/dev | cut -d: -f1 | tr -d ' '").unwrap(), "0\nlo\n");
        fs::remove_dir_all(home).unwrap();
    }
}
