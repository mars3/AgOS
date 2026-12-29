//! Журнал действий ИИ. Пишет только agos-broker, читает ещё человек.

use agos_control::{JOURNAL_DIR, JOURNAL_SOCKET, journal, peer, start};
use std::fs;
use std::os::unix::fs::{PermissionsExt, chown};
use std::path::Path;

fn main() {
    start::main("agos-journal", || {
        let (me, broker, human) = (start::user("agos-journal")?, start::user("agos-broker")?, start::user("agos")?);
        fs::create_dir_all(JOURNAL_DIR)?;
        chown(JOURNAL_DIR, Some(me.uid), Some(me.gid))?;
        fs::set_permissions(JOURNAL_DIR, fs::Permissions::from_mode(0o700))?;
        let socket = start::listen(JOURNAL_SOCKET, me, broker)?;
        // Двум разным пользователям группы мало. Кто пришёл, решает uid.
        fs::set_permissions(JOURNAL_SOCKET, fs::Permissions::from_mode(0o666))?;
        start::drop_rights(me)?;
        debug_assert_eq!(peer::me(), me);
        let store = journal::Store::open(Path::new(JOURNAL_DIR))?;
        journal::serve(&socket, store, broker.uid, human.uid);
        Ok(())
    });
}
