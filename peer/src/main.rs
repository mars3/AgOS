//! `agos-link serve [адрес]:порт сокет-модели` и `agos-link borrow [адрес]:порт свой-сокет`.

use std::io;
use std::net::TcpListener;
use std::path::Path;
use std::time::Duration;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done: io::Result<()> = match args[..] {
        ["serve", listen, model] => TcpListener::bind(listen).and_then(|l| agos_link::serve(l, Path::new(model))),
        ["borrow", remote, socket] => agos_link::borrow(remote, Path::new(socket), Duration::from_secs(5)),
        _ => {
            eprintln!("Вызов: agos-link serve|borrow <адрес>:<порт> <сокет>");
            std::process::exit(2);
        }
    };
    if let Err(e) = done {
        eprintln!("agos-link: {e}");
        std::process::exit(1);
    }
}
