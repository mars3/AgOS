//! Держит `llama-server` с локальной моделью: без сети, без root, последним в очереди на память.
//! Следит за выбором человека. Если выбранная модель не пошла, запускает встроенную (ADR 0032).
//! Есть подходящая видеокарта: слои модели уходят на неё, сколько войдёт. Не вышло: считает процессор (ADR 0036).

use agos_agent::local::{self, Computer, Measured, Running};
use agos_agent::tier::{Hw, Tier};
use agos_agent::gpu::{self, Gpu, Tries};
use agos_agent::learn::{self, LORA};
use agos_agent::{LLM_DIR, LLM_SOCKET, MODELS, aside, llm, model, peer};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, chown};
use std::os::unix::process::CommandExt;
use serde::Serialize;
use std::fs::File;
use std::os::unix::process::ExitStatusExt;
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, io, thread};

/// Столько видеокарта может загружать модель. Дольше значит, что она зависла.
const GPU_PATIENCE: Duration = Duration::from_secs(900);

/// Компьютер выключают или службу останавливают.
static ENOUGH: AtomicBool = AtomicBool::new(false);

/// Столько ждём после того, как модель закрыли из-за нехватки памяти: сразу запущенная, она вытеснит то же самое.
const AFTER_EVICTION: Duration = Duration::from_secs(60);

extern "C" fn enough(_: libc::c_int) {
    ENOUGH.store(true, Ordering::Relaxed);
}

fn main() {
    if let Err(e) = run() {
        eprintln!("agos-llm: {e}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let model = model::find(Path::new(MODELS)).map_err(|s| io::Error::other(format!("модель не запускается: {}", s.word())))?;
    let hw = Hw::read();
    if hw.tier == Tier::None {
        return Err(io::Error::other("модель не запускается: мало памяти"));
    }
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

    let mut tries = Tries::open(Path::new(MODELS).with_file_name("gpu"))?;
    let groups = gpu::groups();
    let mut marks = Marks::open(Path::new(local::MEASURED))?;

    // Не хватит памяти: ядро закроет модель, а не экран.
    fs::write("/proc/self/oom_score_adj", "900")?;
    // SAFETY: простые вызовы без указателей. Модель уступает процессор экрану и звуку.
    unsafe {
        libc::signal(libc::SIGTERM, enough as *const () as libc::sighandler_t);
        libc::umask(0o007);
        libc::setpriority(libc::PRIO_PROCESS as _, 0, 10);
    }
    peer::leave_network()?;
    peer::become_member(user, &groups)?;

    let mut card = gpu::find();
    if let Some(g) = card.take_if(|g| tries.hopeless(&g.name)) {
        println!("agos-llm: {} уже дважды не справилась, считает процессор", g.name);
    }
    let mut failed = None;
    let mut broken = String::new();
    loop {
        let choice = local::choice();
        // Человек выбрал «без модели»: движка нет, пока он не передумает.
        if choice == local::NONE {
            tell(&mut note, &Running { choice, ..Running::default() });
            let _ = fs::remove_file(LLM_SOCKET);
            while local::choice() == local::NONE {
                if ENOUGH.load(Ordering::Relaxed) {
                    return Ok(());
                }
                thread::sleep(Duration::from_secs(1));
            }
            continue;
        }
        let chosen = if failed.as_ref() == Some(&choice) { None } else { chosen(&choice) };
        let fell = chosen.is_none() && !choice.is_empty();
        let (name, weights) = chosen.clone().unwrap_or_else(|| (local::BUILT_IN.into(), model.weights.clone()));
        let gpu = card.as_ref().map_or(String::new(), |g| g.name.clone());
        println!("agos-llm: {name}, считает {}", if gpu.is_empty() { "процессор" } else { &gpu });
        let mut now = Running { choice: choice.clone(), name, speed: 0.0, fell, gpu, broken_lora: broken.clone() };
        tell(&mut note, &now);
        let _ = fs::remove_file(LLM_SOCKET);
        if card.is_some() {
            // Драйвер может уронить и весь компьютер, поэтому попытка записана до запуска.
            tries.begin(&now.gpu);
        }
        // Выученное (ADR 0039) прикладывается к модели при запуске, её файл не меняется.
        let learned = learn::active(Path::new(LORA)).unwrap_or_default().file;
        let lora = learn::adapter(Path::new(LORA), &weights).filter(|_| learned != broken);
        let mut server = serve(&weights, card.as_ref(), lora.as_deref())?;
        let (mut asleep, start) = (true, Instant::now());
        loop {
            thread::sleep(Duration::from_secs(1));
            if ENOUGH.load(Ordering::Relaxed) {
                // Остановили человек или система, карта не виновата.
                if card.is_some() {
                    tries.forget();
                }
                return stop(&mut server);
            }
            let stuck = asleep && card.is_some() && start.elapsed() > GPU_PATIENCE;
            if stuck {
                stop(&mut server)?;
            }
            if let Some(how) = server.try_wait()? {
                // Закрыл earlyoom или ядро: карта и модель не виноваты (ADR 0045).
                if evicted(how) {
                    println!("agos-llm: {} закрыта, не хватило памяти ({how})", now.name);
                    if card.is_some() {
                        tries.forget();
                    }
                    let until = Instant::now() + AFTER_EVICTION;
                    while Instant::now() < until && !ENOUGH.load(Ordering::Relaxed) {
                        thread::sleep(Duration::from_secs(1));
                    }
                    if ENOUGH.load(Ordering::Relaxed) {
                        return Ok(());
                    }
                    break;
                }
                // Сначала виновата видеокарта: та же модель пробуется на процессоре.
                if card.take().is_some() {
                    println!("agos-llm: {} на видеокарте {} не работает ({how}), считает процессор", now.name, now.gpu);
                    break;
                }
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
            // Выбор тот же, но модель только сейчас докачалась в память.
            let came = chosen.is_none() && failed.as_ref() != Some(&choice) && self::chosen(&choice).is_some();
            if local::choice() != choice || came || learn::active(Path::new(LORA)).unwrap_or_default().file != learned {
                failed = None;
                if card.is_some() {
                    tries.forget();
                }
                stop(&mut server)?;
                break;
            }
            if asleep && llm::ready(Path::new(LLM_SOCKET)) {
                asleep = false;
                // Встроенную на процессоре не мерим: первый вопрос после включения не должен ждать.
                if chosen.is_some() || card.is_some() {
                    now.speed = llm::speed(Path::new(LLM_SOCKET)).unwrap_or(0.0);
                    tell(&mut note, &now);
                }
                if now.speed > 0.0 {
                    // Сколько заняла: память самого движка и то, что пропало на карте.
                    let id = if chosen.is_some() { choice.clone() } else { String::new() };
                    let on_card = card.as_ref().zip(gpu::find()).map_or(0, |(was, is)| was.free_mb.saturating_sub(is.free_mb));
                    let status = fs::read_to_string(format!("/proc/{}/status", server.id())).unwrap_or_default();
                    marks.record(Measured { id, memory_mb: local::resident_mb(&status) + on_card, context: Computer::look().context(), speed: now.speed, gpu: now.gpu.clone() });
                }
                if card.is_some() && now.speed > 0.0 {
                    tries.forget();
                }
            }
        }
    }
}

/// Файл замеров. Открывается, пока есть права: каталог принадлежит root.
struct Marks(File);

impl Marks {
    fn open(path: &Path) -> io::Result<Marks> {
        fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).mode(0o644).open(path).map(Marks)
    }

    /// Новый замер заменяет прежний замер той же модели.
    fn record(&mut self, one: Measured) {
        let mut text = String::new();
        let _ = self.0.rewind().and_then(|()| (&self.0).take(1 << 16).read_to_string(&mut text));
        let mut all: Vec<Measured> = serde_json::from_str(&text).unwrap_or_default();
        all.retain(|m| m.id != one.id);
        all.push(one);
        tell(&mut self.0, &all);
    }
}

/// Выбранная модель, если она скачана целиком и ей хватит памяти.
fn chosen(id: &str) -> Option<(String, PathBuf)> {
    // На этой ступени только встроенная.
    if Hw::read().tier != Tier::Large {
        return None;
    }
    let m = local::catalog().into_iter().find(|m| m.id == id)?;
    let weights = local::weights(&m).filter(|_| Computer::look().fits(&m))?;
    Some((m.name, weights))
}

/// `llama-server` сам не выходит. Выход по просьбе (earlyoom просит SIGTERM) или SIGKILL ядра
/// при живой службе значит, что память отобрали. Сбой видеокарты это другой сигнал или код ошибки.
fn evicted(how: ExitStatus) -> bool {
    how.success() || matches!(how.signal(), Some(libc::SIGTERM | libc::SIGKILL))
}

fn tell(note: &mut File, what: &impl Serialize) {
    let text = serde_json::to_vec(what).unwrap_or_default();
    if let Err(e) = note.set_len(0).and_then(|()| note.rewind()).and_then(|()| note.write_all(&text)) {
        eprintln!("agos-llm: {e}");
    }
}

fn stop(server: &mut Child) -> io::Result<()> {
    server.kill()?;
    server.wait().map(drop)
}

fn serve(weights: &Path, card: Option<&Gpu>, lora: Option<&Path>) -> io::Result<Child> {
    let computer = Computer::look();
    // Прошлые разговоры в памяти: вернуться к ним можно без повторного чтения.
    let kept = if computer.ram_mb >= 15000 { "2048" } else { "0" };
    let mut c = Command::new("/usr/bin/llama-server");
    c.env_clear()
        .env("HOME", "/var/empty")
        .arg("--model")
        .arg(weights)
        .args(["--host", LLM_SOCKET])
        // Один разговор и окно известного размера: память не растёт со временем.
        .args(["--parallel", "1", "--ctx-size", &computer.context().to_string(), "--cache-ram", kept, "--ctx-checkpoints", "4"])
        // Веса целиком в памяти, а не читаются с флешки по мере надобности. Если файл и так в памяти, копия не нужна.
        .args(["--load-mode", if weights.starts_with(local::MEMORY) { "mmap" } else { "none" }])
        .args(["--reasoning", "off", "--offline", "--no-ui", "--no-slots"])
        .current_dir("/");
    // Без просьб модель и разговор уходят из памяти, следующая просьба возвращает их (ADR 0045).
    // `/health` при этом отвечает и модель не будит.
    let idle = Hw::read().idle_s;
    if idle > 0 {
        c.args(["--sleep-idle-seconds", &idle.to_string()]);
    }
    match card {
        // Сколько слоёв войдёт, движок считает сам. Экрану на той же карте остаётся 400 МиБ.
        Some(g) => c.args(["--device", &g.id, "--gpu-layers", "auto", "--fit", "on", "--fit-target", "400"]),
        None => c.args(["--device", "none"]),
    };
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_taken_is_not_a_crash() {
        // Как отдаёт ядро: сигнал в младшем байте, код выхода в следующем.
        assert!(evicted(ExitStatus::from_raw(0)));
        assert!(evicted(ExitStatus::from_raw(libc::SIGTERM)) && evicted(ExitStatus::from_raw(libc::SIGKILL)));
        assert!(!evicted(ExitStatus::from_raw(libc::SIGSEGV)) && !evicted(ExitStatus::from_raw(1 << 8)));
    }
}
