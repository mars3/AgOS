//! Журнал для человека: `agos-log` последние записи, `agos-log проверить` целость цепочки.

use agos_control::journal::{Ask, Reply};
use agos_control::{JOURNAL_SOCKET, wire};
use std::path::Path;
use std::time::Duration;

fn main() {
    let ask = match std::env::args().nth(1).as_deref() {
        None => Ask::Tail(30),
        Some("проверить" | "verify") => Ask::Verify,
        Some(_) => {
            eprintln!("agos-log [проверить]");
            std::process::exit(2);
        }
    };
    match wire::call(Path::new(JOURNAL_SOCKET), &ask, Duration::from_secs(10)) {
        Ok(Reply::Entries(all)) => {
            for e in all {
                println!("{}", serde_json::to_string(&e).unwrap_or_default());
            }
        }
        Ok(Reply::Whole(n)) => println!("журнал цел, записей: {n}"),
        Ok(Reply::Error(e)) => {
            println!("{e}");
            std::process::exit(1);
        }
        Ok(Reply::Written(_)) => {}
        Err(e) => {
            eprintln!("agos-log: {e}");
            std::process::exit(1);
        }
    }
}
