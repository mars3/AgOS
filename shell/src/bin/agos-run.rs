//! Граница между экраном и программами человека (ADR 0039).
//!
//! Файл принадлежит группе `agos` и имеет setgid: запущенный экраном, он навсегда выходит из группы
//! `agos-desk` и превращается в программу человека. Отдать кому-то лишнее он не может: группа `agos`
//! у человека и так своя, а вернуться назад нечем.
//!
//!   agos-run ПРОГРАММА АРГУМЕНТЫ…      программа человека
//!   agos-run --session ПРОГРАММА…      от root: сеанс человека в группе `agos-desk`

use std::ffi::{CStr, CString};
use std::io::{Error, Result};
use std::os::unix::process::CommandExt;
use std::process::Command;

fn check(code: libc::c_int) -> Result<()> {
    if code == 0 { Ok(()) } else { Err(Error::last_os_error()) }
}

fn group(name: &CStr) -> Result<libc::gid_t> {
    // SAFETY: имя кончается нулём, ответ читаем сразу, поток один.
    let found = unsafe { libc::getgrnam(name.as_ptr()) };
    if found.is_null() { Err(Error::other(format!("нет группы {}", name.to_string_lossy()))) } else { Ok(unsafe { (*found).gr_gid }) }
}

fn session(desk: libc::gid_t) -> Result<()> {
    let name = CString::new("agos")?;
    // SAFETY: как выше.
    let user = unsafe { libc::getpwnam(name.as_ptr()) };
    if user.is_null() {
        return Err(Error::other("нет пользователя agos"));
    }
    // SAFETY: обычные вызовы, порядок важен: после смены пользователя группу уже не сменить.
    unsafe {
        let (uid, gid) = ((*user).pw_uid, (*user).pw_gid);
        check(libc::initgroups(name.as_ptr(), gid))?;
        check(libc::setresgid(desk, desk, desk))?;
        check(libc::setresuid(uid, uid, uid))
    }
}

fn program(command: &mut Command) -> Result<()> {
    // SAFETY: своя группа действует благодаря setgid, остальные две приводим к ней.
    unsafe {
        let own = libc::getegid();
        check(libc::setresgid(own, own, own))?;
    }
    command.env("WAYLAND_DISPLAY", "wayland-0");
    for name in ["AGOS_RUN", "AGOS_UI", "AGOS_BACKDROP", "HYPRLAND_INSTANCE_SIGNATURE", "HYPRLAND_CMD", "QT_QUICK_BACKEND"] {
        command.env_remove(name);
    }
    Ok(())
}

fn main() {
    let mut words = std::env::args_os().skip(1).peekable();
    let desk = words.next_if(|w| w == "--session").is_some();
    let Some(name) = words.next() else {
        eprintln!("agos-run: что запустить?");
        std::process::exit(2);
    };
    let mut command = Command::new(&name);
    command.args(words);
    let ready = if desk { group(c"agos-desk").and_then(session) } else { program(&mut command) };
    let error = match ready {
        Ok(()) => command.exec(),
        Err(e) => e,
    };
    eprintln!("agos-run: {}: {error}", name.to_string_lossy());
    std::process::exit(127);
}
