//! Держит `llama-server` с локальной моделью: без сети, без root, последним в очереди на память.
//! Следит за выбором человека. Если выбранная модель не пошла, запускает встроенную (ADR 0032).

use agos_agent::local::{self, Computer, Running};
use agos_agent::learn::{self, LORA};
use agos_agent::{LLM_DIR, LLM_SOCKET, MODELS, aside, llm, model, peer};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use std::fs::File;
use std::io::{Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::time::Duration;
use std::{env, fs, io, thread};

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
    // Каталог /run/agos принадлежит root, поэтому файл открывается, пока права есть.
    let mut note = File::create(local::RUNNING)?;
    note.set_permissions(fs::Permissions::from_mode(0o644))?;

    // Не хватит памяти: ядро закроет модель, а не экран.
    fs::write("/proc/self/oom_score_adj", "900")?;
    // SAFETY: простые вызовы без указателей. Модель уступает процессор экрану и звуку.
    unsafe {
        libc::umask(0o007);
        libc::setpriority(libc::PRIO_PROCESS as _, 0, 10);
    }
    peer::leave_network()?;
    peer::become_user(user)?;

    let mut failed = None;
    let mut broken = String::new();
    loop {
        let choice = local::choice();
        let chosen = if failed.as_ref() == Some(&choice) { None } else { chosen(&choice) };
        let fell = chosen.is_none() && !choice.is_empty();
        let (name, weights) = chosen.clone().unwrap_or_else(|| (local::BUILT_IN.into(), model.weights.clone()));
        println!("agos-llm: {name}");
        let mut now = Running { choice: choice.clone(), name, speed: 0.0, fell, broken_lora: broken.clone() };
        tell(&mut note, &now);
        let _ = fs::remove_file(LLM_SOCKET);
        // Выученное (ADR 0039) прикладывается к модели при запуске, её файл не меняется.
        let learned = learn::active(Path::new(LORA)).unwrap_or_default().file;
        let lora = learn::adapter(Path::new(LORA), &weights).filter(|_| learned != broken);
        let mut server = serve(&weights, lora.as_deref())?;
        let mut asleep = true;
        loop {
            thread::sleep(Duration::from_secs(1));
            if let Some(how) = server.try_wait()? {
                // Не поднялась с выученным: пробуем ту же модель без него.
                if asleep && lora.is_some() {
                    println!("agos-llm: с надстройкой {learned} модель не запустилась ({how})");
                    broken = learned;
                    break;
                }
                // Встроенную поднимет заново OpenRC, он же считает попытки.
                if chosen.is_none() {
                    return Err(io::Error::other(format!("llama-server остановился: {how}")));
                }
                println!("agos-llm: {} не работает ({how}), включаю встроенную", now.name);
                failed = Some(choice);
                break;
            }
            if local::choice() != choice || learn::active(Path::new(LORA)).unwrap_or_default().file != learned {
                failed = None;
                stop(&mut server)?;
                break;
            }
            if asleep && llm::ready(Path::new(LLM_SOCKET)) {
                asleep = false;
                // Встроенную не мерим: первый вопрос после включения не должен ждать.
                if chosen.is_some() {
                    now.speed = llm::speed(Path::new(LLM_SOCKET)).unwrap_or(0.0);
                    tell(&mut note, &now);
                }
            }
        }
    }
}

/// Выбранная модель, если она скачана целиком и ей хватит памяти.
fn chosen(id: &str) -> Option<(String, PathBuf)> {
    let m = local::catalog().into_iter().find(|m| m.id == id)?;
    (local::ready(&m) && Computer::look().fits(&m)).then(|| (m.name.clone(), local::weights(&m)))
}

fn tell(note: &mut File, what: &Running) {
    let text = serde_json::to_vec(what).unwrap_or_default();
    if let Err(e) = note.set_len(0).and_then(|()| note.rewind()).and_then(|()| note.write_all(&text)) {
        eprintln!("agos-llm: {e}");
    }
}

fn stop(server: &mut Child) -> io::Result<()> {
    server.kill()?;
    server.wait().map(drop)
}

fn serve(weights: &Path, lora: Option<&Path>) -> io::Result<Child> {
    let mut c = Command::new("/usr/bin/llama-server");
    c.env_clear()
        .env("HOME", "/var/empty")
        .arg("--model")
        .arg(weights)
        .args(["--host", LLM_SOCKET])
        // Один разговор и короткое окно: память не растёт со временем.
        .args(["--parallel", "1", "--ctx-size", "4096", "--cache-ram", "0", "--ctx-checkpoints", "4"])
        // Веса целиком в памяти, а не читаются с флешки по мере надобности.
        .args(["--load-mode", "none", "--device", "none"])
        .args(["--reasoning", "off", "--offline", "--no-ui", "--no-slots"])
        .current_dir("/");
    if let Some(lora) = lora {
        c.arg("--lora").arg(lora);
    }
    // SAFETY: между fork и exec один простой вызов. Служба остановилась: модель уходит вместе с ней.
    unsafe {
        c.pre_exec(|| {
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    let server = c.spawn()?;
    // Пока модель читается, она уступает диск программам (ADR 0035).
    let pid = server.id();
    thread::spawn(move || aside::watch(pid));
    Ok(server)
}
