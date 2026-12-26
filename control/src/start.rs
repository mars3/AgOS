//! Общий запуск служб: открыть сокеты от root, уйти из сети, стать своим пользователем.

use crate::peer::{self, User};
use std::io::{Error, Result};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::net::UnixListener;
use std::path::Path;
use std::fs;

pub fn user(name: &str) -> Result<User> {
    peer::find(name).ok_or_else(|| Error::other(format!("нет пользователя {name}")))
}

/// Сокет, который открывает группа `client`. Кто именно пришёл, служба сверяет ещё раз по uid.
pub fn listen(path: &str, owner: User, client: User) -> Result<UnixListener> {
    let _ = fs::remove_file(path);
    let listener = UnixListener::bind(path)?;
    chown(Path::new(path), Some(owner.uid), Some(client.gid))?;
    fs::set_permissions(path, fs::Permissions::from_mode(0o660))?;
    Ok(listener)
}

pub fn drop_rights(to: User) -> Result<()> {
    if to.uid == 0 {
        return Err(Error::other("служба не работает от root"));
    }
    peer::leave_network()?;
    peer::become_user(to)
}

pub fn main(name: &str, run: fn() -> Result<()>) {
    if let Err(e) = run() {
        eprintln!("{name}: {e}");
        std::process::exit(1);
    }
}
