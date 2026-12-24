//! Вход на экран человека под другим пользователем.
//!
//! Каталог сеанса открыт только `agos`. Соединение с композитором открывает root, затем
//! процесс навсегда становится `agos-trust` и рисует через уже открытое соединение.

use agos_control::{peer, start};
use std::io::{Error, Result};
use std::os::fd::{AsRawFd, IntoRawFd};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const DISPLAY: &str = "/run/user/1000/wayland-0";

pub fn enter() -> Result<()> {
    if peer::me().uid != 0 {
        // Запуск разработчика: сеанс и пользователь те же.
        return Ok(());
    }
    let (me, human) = (start::user("agos-trust")?, start::user("agos")?);
    let screen = loop {
        match UnixStream::connect(DISPLAY) {
            // Каталог принадлежит человеку, туда можно положить и чужой сокет. Это
            // не страшнее самого сеанса: рисовать нам больше негде.
            Ok(s) if peer::uid_of(&s)? == human.uid => break s,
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
