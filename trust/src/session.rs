//! Вход на экран человека под другим пользователем.
//!
//! Полный вход в композитор лежит в каталоге, куда программы человека не заходят (ADR 0039). Соединение с композитором открывает root, затем
//! процесс навсегда становится `agos-trust` и рисует через уже открытое соединение.

use agos_control::{peer, start};
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixStream;
use std::time::Duration;

/// Готовит root в `agos-session`.
const DESK: &str = "/run/user/1000/hypr";
/// Сюда экран переносит настоящий сокет композитора.
const DISPLAY: &str = "/run/user/1000/hypr/wayland";

pub fn enter() -> Result<()> {
    if peer::me().uid != 0 {
        // Запуск разработчика: сеанс и пользователь те же.
        return Ok(());
    }
    let (me, human) = (start::user("agos-trust")?, start::user("agos")?);
    let screen = loop {
        match UnixStream::connect(DISPLAY) {
            // Внешний каталог принадлежит человеку, но этот внутри него создал root.
            Ok(s) if peer::uid_of(&s)? == human.uid && std::fs::symlink_metadata(DESK)?.uid() == 0 => break s,
            Ok(_) => return Err(Error::other("на экране чужой композитор")),
            Err(_) => std::thread::sleep(Duration::from_millis(500)),
        }
    };
    start::drop_rights(me)?;
    // SAFETY: потоков ещё нет, дескриптор открыт. Соединение забирает wayland-client.
    unsafe {
        if libc::fcntl(screen.as_raw_fd(), libc::F_SETFD, 0) != 0 {
            return Err(Error::last_os_error());
        }
        std::env::remove_var("WAYLAND_DISPLAY");
        std::env::set_var("WAYLAND_SOCKET", screen.into_raw_fd().to_string());
    }
    Ok(())
}
