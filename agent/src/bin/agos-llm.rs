//! Запускает `llama-server` с локальной моделью: без сети, без root, последним в очереди на память.

use agos_agent::{LLM_DIR, LLM_SOCKET, MODELS, model, peer};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::{env, fs, io};

fn main() {
    if let Err(e) = run() {
        eprintln!("agos-llm: {e}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let model = model::find(Path::new(MODELS)).map_err(|s| io::Error::other(format!("модель не запускается: {}", s.word())))?;
    if env::args().nth(1).as_deref() == Some("--check") {
        return Ok(());
    }
    let find = |name: &str| peer::find(name).ok_or_else(|| io::Error::other(format!("нет пользователя {name}")));
    let (user, agent) = (find("agos-llm")?, find("agos-agent")?);
    if user.uid == 0 {
        return Err(io::Error::other("модель не работает от root"));
    }

    // Войти в каталог может только agos-agent. Группу каталога наследует и сокет.
    fs::create_dir_all(LLM_DIR)?;
    chown(LLM_DIR, Some(user.uid), Some(agent.gid))?;
    fs::set_permissions(LLM_DIR, fs::Permissions::from_mode(0o2750))?;
    let _ = fs::remove_file(LLM_SOCKET);

    // Не хватит памяти: ядро закроет модель, а не экран.
    fs::write("/proc/self/oom_score_adj", "900")?;
    // SAFETY: простые вызовы без указателей. Модель уступает процессор экрану и звуку.
    unsafe {
        libc::umask(0o007);
        libc::setpriority(libc::PRIO_PROCESS as _, 0, 10);
    }
    peer::leave_network()?;
    peer::become_user(user)?;

    println!("agos-llm: {}", model.name);
    Err(Command::new("/usr/bin/llama-server")
        .env_clear()
        .env("HOME", "/var/empty")
        .arg("--model")
        .arg(&model.weights)
        .args(["--host", LLM_SOCKET])
        // Один разговор и короткое окно: память не растёт со временем.
        .args(["--parallel", "1", "--ctx-size", "4096", "--cache-ram", "0", "--ctx-checkpoints", "4"])
        // Веса целиком в памяти, а не читаются с флешки по мере надобности.
        .args(["--load-mode", "none", "--device", "none"])
        .args(["--reasoning", "off", "--offline", "--no-ui", "--no-slots"])
        .current_dir("/")
        .exec())
}
