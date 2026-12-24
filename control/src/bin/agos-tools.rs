//! Инструменты. Команды принимает только от agos-broker.

use agos_control::{TOOLS_SOCKET, start, tools};

fn main() {
    start::main("agos-tools", || {
        let (me, broker) = (start::user("agos-tools")?, start::user("agos-broker")?);
        let socket = start::listen(TOOLS_SOCKET, me, broker)?;
        start::drop_rights(me)?;
        tools::serve(&socket, &tools::Tools::default(), broker.uid);
        Ok(())
    });
}
