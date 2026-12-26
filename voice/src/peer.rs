//! Кто на другом конце сокета и как отказаться от лишних прав. Весь `unsafe` вокруг libc здесь.

use std::ffi::CString;
use std::io::{Error, Result};
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct User {
    pub uid: u32,
    pub gid: u32,
}

pub fn me() -> User {
    // SAFETY: вызовы без аргументов и без ошибок.
    unsafe { User { uid: libc::geteuid(), gid: libc::getegid() } }
}

/// uid собеседника со слов ядра, а не самого собеседника.
pub fn uid_of(stream: &UnixStream) -> Result<u32> {
    let mut cred = libc::ucred { pid: 0, uid: 0, gid: 0 };
    let mut len = size_of::<libc::ucred>() as libc::socklen_t;
    // SAFETY: буфер и его длина соответствуют SO_PEERCRED, дескриптор жив.
    let rc = unsafe {
        libc::getsockopt(stream.as_raw_fd(), libc::SOL_SOCKET, libc::SO_PEERCRED, (&raw mut cred).cast(), &mut len)
    };
    if rc == 0 { Ok(cred.uid) } else { Err(Error::last_os_error()) }
}

/// Собеседник закрыл соединение целиком. Конец одной только записи не считается.
pub fn gone(stream: &UnixStream) -> bool {
    let mut p = libc::pollfd { fd: stream.as_raw_fd(), events: 0, revents: 0 };
    // SAFETY: одна структура, дескриптор жив, вызов не ждёт.
    unsafe { libc::poll(&mut p, 1, 0) > 0 && p.revents & (libc::POLLHUP | libc::POLLERR) != 0 }
}

pub fn find(name: &str) -> Option<User> {
    let name = CString::new(name).ok()?;
    // SAFETY: вызывается до запуска потоков, результат сразу копируется.
    unsafe {
        let p = libc::getpwnam(name.as_ptr());
        if p.is_null() { None } else { Some(User { uid: (*p).pw_uid, gid: (*p).pw_gid }) }
    }
}

fn check(rc: libc::c_int) -> Result<()> {
    if rc == 0 { Ok(()) } else { Err(Error::last_os_error()) }
}

/// Уходит в пустую сеть. Нужен root, вызывается до `become_user`.
pub fn leave_network() -> Result<()> {
    // SAFETY: меняет только сетевое пространство этого процесса.
    check(unsafe { libc::unshare(libc::CLONE_NEWNET) })
}

/// Навсегда становится обычным пользователем.
pub fn become_user(user: User) -> Result<()> {
    become_member(user, &[])
}

/// То же, но с дополнительными группами: например, `video` для видеокарты.
pub fn become_member(user: User, groups: &[u32]) -> Result<()> {
    // SAFETY: простые системные вызовы, список групп живёт весь вызов. Порядок важен: группы раньше uid.
    unsafe {
        check(libc::setgroups(groups.len() as _, groups.as_ptr()))?;
        check(libc::setresgid(user.gid, user.gid, user.gid))?;
        check(libc::setresuid(user.uid, user.uid, user.uid))?;
        check(libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0))
    }
}
