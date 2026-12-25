//! Инструменты. Команды принимает только от agos-broker.

use agos_control::{DESK_SOCKET, TOOLS_SOCKET, start, tools};
use std::sync::Arc;

fn main() {
    start::main("agos-tools", || {
        let (me, broker, human) = (start::user("agos-tools")?, start::user("agos-broker")?, start::user("agos")?);
        let socket = start::listen(TOOLS_SOCKET, me, broker)?;
        let desk = start::listen(DESK_SOCKET, me, human)?;
        start::drop_rights(me)?;
        let tools = Arc::new(tools::Tools::default());
        let (screen, alarms) = (tools.clone(), tools.clone());
        std::thread::spawn(move || screen.desk.serve(&desk, human.uid));
        std::thread::spawn(move || alarms.watch_alarms());
        tools::serve(&socket, &tools, broker.uid);
        Ok(())
    });
}
