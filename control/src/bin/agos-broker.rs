//! Служба прав. Модели внутри нет: только правила, вопрос человеку и журнал.

use agos_control::{BROKER_SOCKET, JOURNAL_SOCKET, ROOT_SOCKET, TOOLS_SOCKET, TRUST_SOCKET, service::Service, start};
use std::time::Duration;

fn main() {
    start::main("agos-broker", || {
        let (me, agent, trust) = (start::user("agos-broker")?, start::user("agos-agent")?, start::user("agos-trust")?);
        let asks = start::listen(BROKER_SOCKET, me, agent)?;
        let answers = start::listen(TRUST_SOCKET, me, trust)?;
        start::drop_rights(me)?;
        let service = Service::new(JOURNAL_SOCKET.into(), TOOLS_SOCKET.into(), ROOT_SOCKET.into(), Duration::from_secs(120));
        let human = service.clone();
        std::thread::spawn(move || human.serve_trust(&answers, trust.uid));
        service.serve_agent(&asks, agent.uid);
        Ok(())
    });
}
