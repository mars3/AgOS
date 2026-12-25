//! Несколько безопасных клавиш для agos-tools (ADR 0026).

use agos_control::{KEYS_SOCKET, keys, start};

fn main() {
    start::main("agos-keys", || {
        let (me, tools) = (start::user("agos-keys")?, start::user("agos-tools")?);
        // У инструментов группа audio, в ней же и человек. Поэтому сокет их собственный, а не группы.
        let socket = start::listen(KEYS_SOCKET, tools, me)?;
        let keyboard = keys::Keyboard::plug()?;
        start::drop_rights(me)?;
        keys::serve(&socket, keyboard, tools.uid);
        Ok(())
    });
}
