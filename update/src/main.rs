//! `agos-update check|install|try|try-local|previous|keep|booted`. Путь, сертификат и отказ от проверки в
//! командной строке не задаются (ADR 0047).
//!
//! `install` и `try` это явная команда человека в консоли root (ADR 0006). Компьютер
//! она не перезагружает.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode};

use agos_update::{
    Kind, Refusal, Slot, Target, Version, check, install, keep, partitions, previous, raise_floor, read_floor,
    release_version, source, try_local,
};

const CONFIG: &str = "/etc/agos/update.conf";
const ANCHOR: &str = "/usr/share/agos/agos-update.crt";
const RELEASE: &str = "/etc/agos-release";
const FLOOR: &str = "/var/agos/update/floor";
const ESP: &str = "/run/agos-update-esp";
const LOCK: &str = "/run/agos-update.lock";
/// Сюда кладёт пакет тот, кто собирает своё ядро. Путь не задаётся в команде.
const LOCAL: &str = "/var/agos/kernel/package";

fn installed() -> Result<Version, Refusal> {
    fs::read_to_string(RELEASE).ok().and_then(|t| release_version(&t)).ok_or(Refusal::BadFloor)
}

fn run(command: &str, args: &[&str]) -> std::io::Result<()> {
    let status = Command::new(command).env_clear().args(args).status()?;
    if status.success() { Ok(()) } else { Err(std::io::Error::other(format!("{command}: {status}"))) }
}

/// Одно дело с ESP и второй копией: под замком и только после удачной загрузки.
fn on_disk<T>(work: impl FnOnce(&Target) -> Result<T, Refusal>) -> Result<T, Refusal> {
    let stop = |why: &str| Refusal::Write(why.into());
    let cmdline = fs::read_to_string("/proc/cmdline").map_err(|_| stop("не читается строка ядра"))?;
    let running = Slot::from_cmdline(&cmdline).ok_or(stop("неизвестно, какая копия работает"))?;
    // Пока загрузка не засчитана, вторая копия может быть единственной исправной.
    if !Path::new("/run/agos-boot-ok").exists() {
        return Err(stop("эта загрузка ещё не отмечена удачной, повторите через минуту"));
    }
    let (slot, esp) = partitions(Path::new("/sys/class/block"), running)?;
    let (slot, esp) = (format!("/dev/{slot}"), format!("/dev/{esp}"));

    fs::create_dir(LOCK).map_err(|_| stop("другое обновление уже идёт"))?;
    let result = (|| {
        fs::create_dir_all(ESP).map_err(|_| stop("нет папки для ESP"))?;
        run("/bin/mount", &["-t", "vfat", "-o", "rw,noatime", &esp, ESP]).map_err(|_| stop("не открылся ESP"))?;
        let flush = || run("/sbin/blockdev", &["--flushbufs", &slot]);
        let done = work(&Target { running, slot: Path::new(&slot), esp: Path::new(ESP), flush: &flush });
        let closed = run("/bin/umount", &[ESP]).map_err(|_| stop("не закрылся ESP"));
        done.and_then(|v| closed.map(|()| v))
    })();
    let _ = fs::remove_dir(LOCK);
    result
}

fn put_in(kind: Kind) -> Result<Version, Refusal> {
    let package = source(Path::new(CONFIG), 0)?;
    let (installed, floor) = (installed()?, read_floor(Path::new(FLOOR))?);
    on_disk(|target| install(&package, Path::new(ANCHOR), &installed, floor.as_ref(), target, kind))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match words[..] {
        ["check"] => (|| {
            let package = source(Path::new(CONFIG), 0)?;
            let floor = read_floor(Path::new(FLOOR))?;
            let version = check(&package, Path::new(ANCHOR), &installed()?, floor.as_ref())?;
            Ok(format!("Обновление {version} подписано и подходит."))
        })(),
        ["install"] => {
            put_in(Kind::Main).map(|v| format!("Версия {v} записана во вторую копию. Перезагрузите компьютер."))
        }
        ["try"] => put_in(Kind::Trial).map(|v| {
            format!("Версия {v} записана во вторую копию на пробу: одно включение. Чтобы оставить её: agos-update keep.")
        }),
        ["try-local"] => (|| {
            // Со своего ядра другая копия — единственная с заводским: её не затирать.
            let kernel = fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
            if kernel.trim_end().ends_with("-agos") {
                return Err(Refusal::Write(
                    "сейчас работает своё ядро: вернитесь на заводскую копию (agos-update previous)".into(),
                ));
            }
            let (installed, floor) = (installed()?, read_floor(Path::new(FLOOR))?);
            on_disk(|target| try_local(Path::new(LOCAL), 0, &installed, floor.as_ref(), target))
        })()
        .map(|v| {
            format!(
                "Своя сборка {v} без подписи записана во вторую копию на одно включение. Заработала: agos-update keep.\n\
                 При включённом Secure Boot она не запустится, вернётся прежняя."
            )
        }),
        ["previous"] => on_disk(previous).map(|()| {
            "Следующее включение запустит прежнюю версию, один раз. Чтобы оставить её: agos-update keep.".into()
        }),
        ["keep"] => on_disk(|t| keep(t.esp, t.running)).map(|()| "Эта версия оставлена основной.".into()),
        // Зовёт agos-health после удачной загрузки: ниже этой версии ставить больше нельзя.
        ["booted"] => (|| {
            let version = installed()?;
            fs::create_dir_all(Path::new(FLOOR).parent().expect("путь с папкой")).map_err(|_| Refusal::BadFloor)?;
            raise_floor(Path::new(FLOOR), &version)?;
            Ok(String::new())
        })(),
        _ => {
            eprintln!("agos-update check | install | try | try-local | previous | keep | booted");
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(message) => {
            if !message.is_empty() {
                println!("{message}");
            }
            ExitCode::SUCCESS
        }
        Err(refusal) => {
            eprintln!("agos-update: {refusal}");
            let _ = run("/usr/bin/logger", &["-t", "agos-update", &refusal.to_string()]);
            ExitCode::FAILURE
        }
    }
}
