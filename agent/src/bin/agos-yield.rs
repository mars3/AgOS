//! `agos-yield <программа> [слова…]`: служба, которая читает большую модель и уступает диск человеку.
//! Само правило в `aside.rs`. `agos-llm` запускает движок сам и следит за ним тем же кодом.

use agos_agent::aside;
use std::os::unix::process::ExitStatusExt;
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicI32, Ordering};
use std::env;

static CHILD: AtomicI32 = AtomicI32::new(0);

/// Службу останавливают: ребёнок получает тот же сигнал, даже если он стоит.
extern "C" fn stop(signal: libc::c_int) {
    let child = CHILD.load(Ordering::SeqCst);
    if child > 0 {
        // SAFETY: kill разрешён внутри обработчика сигнала.
        unsafe {
            libc::kill(child, signal);
            libc::kill(child, libc::SIGCONT);
        }
    }
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let Some(program) = args.next() else {
        eprintln!("agos-yield: какую программу запустить?");
        return ExitCode::from(2);
    };
    // SAFETY: обработчик только передаёт сигнал дальше.
    unsafe {
        for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
            libc::signal(signal, stop as *const () as libc::sighandler_t);
        }
    }
    let mut child = match Command::new(&program).args(args).spawn() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("agos-yield: {}: {e}", program.display());
            return ExitCode::FAILURE;
        }
    };
    CHILD.store(child.id() as i32, Ordering::SeqCst);
    aside::watch(child.id());
    match child.wait() {
        Ok(s) => ExitCode::from(s.code().unwrap_or(128 + s.signal().unwrap_or(0)) as u8),
        Err(_) => ExitCode::FAILURE,
    }
}
