//! Диктовка в сеансе человека. `agos-voice` — служба, `agos-voice try` — проверка из консоли.

use agos_voice::session::{self, Config};
use agos_voice::{STT_SOCKET, mic};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::{env, fs, io};

fn main() {
    if let Err(e) = run() {
        eprintln!("agos-voice: {e}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let dir = env::var_os("XDG_RUNTIME_DIR").ok_or_else(|| io::Error::other("нет XDG_RUNTIME_DIR"))?;
    let mut socket = PathBuf::from(dir).join("agos-voice.sock");
    let mut config =
        Config { mic: mic::COMMAND.iter().map(|s| s.to_string()).collect(), stt: STT_SOCKET.into() };
    let mut trial = None;
    let mut args = env::args().skip(1);
    while let Some(a) = args.next() {
        let mut value = || args.next().ok_or_else(|| io::Error::other(format!("после {a} нужно значение")));
        match a.as_str() {
            "--socket" => socket = value()?.into(),
            "--stt" => config.stt = value()?.into(),
            "--mic" => config.mic = value()?.split_whitespace().map(String::from).collect(),
            "try" => trial = Some(args.next().unwrap_or_else(|| "ru".into())),
            _ => return Err(io::Error::other(format!("неизвестный параметр {a}"))),
        }
    }
    if let Some(lang) = trial {
        return try_it(&socket, &lang);
    }
    // Живую службу не вытесняем, а сокет от упавшей убираем.
    if UnixStream::connect(&socket).is_ok() {
        return Err(io::Error::other("уже запущена"));
    }
    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    session::serve(listener, config)
}

fn try_it(socket: &Path, lang: &str) -> io::Result<()> {
    let mut stream = UnixStream::connect(socket)?;
    let mut answers = BufReader::new(stream.try_clone()?).lines();
    writeln!(stream, "start {lang}")?;
    let first = answers.next().transpose()?.unwrap_or_default();
    if first != "listening" {
        return Err(io::Error::other(first));
    }
    println!("Говорите. Enter — закончить.");
    io::stdin().read_line(&mut String::new())?;
    writeln!(stream, "stop")?;
    println!("{}", answers.next().transpose()?.unwrap_or_default());
    Ok(())
}
