//! `agos-update check`: проверить пакет из системного источника. Путь, якорь и
//! отказ от проверки в командной строке не задаются.

use std::path::Path;
use std::process::ExitCode;

use agos_update::{Refusal, check, read_floor, release_version, source};

const CONFIG: &str = "/etc/agos/update.conf";
const ANCHOR: &str = "/usr/share/agos/agos-update.crt";
const RELEASE: &str = "/etc/agos-release";
const FLOOR: &str = "/var/agos/update/floor";

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if args.len() != 1 || args[0] != "check" {
        eprintln!("agos-update check");
        return ExitCode::from(2);
    }
    let run = || -> Result<_, Refusal> {
        let package = source(Path::new(CONFIG), 0)?;
        let installed = std::fs::read_to_string(RELEASE)
            .ok()
            .and_then(|t| release_version(&t))
            .ok_or(Refusal::BadFloor)?;
        let floor = read_floor(Path::new(FLOOR))?;
        check(&package, Path::new(ANCHOR), &installed, floor.as_ref())
    };
    match run() {
        Ok(version) => {
            println!("Обновление {version} подписано и подходит.");
            ExitCode::SUCCESS
        }
        Err(refusal) => {
            eprintln!("agos-update: {refusal}");
            ExitCode::FAILURE
        }
    }
}
