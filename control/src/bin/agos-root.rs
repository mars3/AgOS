//! Файлы, команды, система и программы для своего ИИ. Приказы принимает только от agos-broker.

use agos_control::root::{self, Root};
use agos_control::{ROOT_SOCKET, start};

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--as-human") {
        return start::main("agos-root", root::as_human);
    }
    start::main("agos-root", || {
        let (broker, human) = (start::user("agos-broker")?, start::user("agos")?);
        let socket = start::listen(ROOT_SOCKET, start::user("root")?, broker)?;
        root::serve(Root { human: Some(human), ..Root::default() }, &socket, broker.uid);
        Ok(())
    });
}
