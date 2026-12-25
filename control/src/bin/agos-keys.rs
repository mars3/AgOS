//! Несколько безопасных клавиш для agos-tools (ADR 0024).

use agos_control::{KEYS_SOCKET, keys, start};

fn main() {
    start::main("agos-keys", || {
        let (me, tools) = (start::user("agos-keys")?, start::user("agos-tools")?);
        let socket = start::listen(KEYS_SOCKET, me, tools)?;
        let keyboard = keys::Keyboard::plug()?;
        start::drop_rights(me)?;
        keys::serve(&socket, keyboard, tools.uid);
        Ok(())
    });
}
