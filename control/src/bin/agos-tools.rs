//! Инструменты. Команды принимает только от agos-broker.

use agos_control::{DESK_SOCKET, PILOT_SOCKET, TOOLS_SOCKET, start, tools};
use std::sync::Arc;

fn main() {
    start::main("agos-tools", || {
        let (me, broker, human) = (start::user("agos-tools")?, start::user("agos-broker")?, start::user("agos")?);
        let socket = start::listen(TOOLS_SOCKET, me, broker)?;
        let desk = start::listen(DESK_SOCKET, me, human)?;
        // Стола агента на машине может не быть, тогда остальные инструменты работают как раньше.
        let pilot = match start::user("agos-pilot") {
            Ok(user) => Some((start::listen(PILOT_SOCKET, me, user)?, user.uid)),
            Err(_) => None,
        };
        start::drop_rights(me)?;
        let tools = Arc::new(tools::Tools::default());
        let (screen, alarms) = (tools.clone(), tools.clone());
        std::thread::spawn(move || screen.desk.serve(&desk, human.uid));
        std::thread::spawn(move || alarms.watch_alarms());
        if let Some((door, uid)) = pilot {
            let own = tools.clone();
            std::thread::spawn(move || own.pilot.serve(&door, uid));
        }
        tools::serve(&socket, &tools, broker.uid);
        Ok(())
    });
}
