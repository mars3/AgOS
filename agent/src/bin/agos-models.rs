//! Скачивает модели сильнее встроенной и помнит, какую выбрал человек (ADR 0032).
//!
//! Сеть есть, root нет. Качает только то, что записано в списке из образа, и сверяет sha256:
//! подменённый или битый файл до `agos-llm` не дойдёт.
//! На диске нет места, а памяти много: модель живёт в памяти и после включения качается заново (ADR 0036).

use agos_agent::local::{self, Ask, Computer, EXTRA, Loading, MEMORY, Model, SOCKET, View};
use agos_control::{peer, start, wire};
use std::ffi::CString;
use std::fs::{self, Permissions};
use std::io::{BufReader, Error, Result};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

/// Столько места остаётся на диске под всё остальное.
const SPARE: u64 = 2 << 30;
/// Сколько раз после включения ждать интернета, по минуте.
const PATIENCE: usize = 30;

#[derive(Default)]
struct Job {
    id: String,
    curl: Option<Child>,
    stop: bool,
}

#[derive(Default)]
struct State {
    job: Option<Job>,
    trouble: String,
}

struct Models {
    all: Vec<Model>,
    state: Mutex<State>,
}

fn partial(home: &str, m: &Model) -> PathBuf {
    local::place(home, m).with_extension("partial")
}

/// Куда качать. На диске модель останется навсегда, поэтому он первый.
fn home(m: &Model) -> Option<&'static str> {
    let disk = free() + len(&partial(EXTRA, m)) >= m.size_bytes + SPARE;
    if disk { Some(EXTRA) } else { Computer::look().holds(m).then_some(MEMORY) }
}

fn len(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |f| f.len())
}

fn free() -> u64 {
    let Ok(path) = CString::new(EXTRA) else { return 0 };
    // SAFETY: строка с нулём на конце, структура живёт весь вызов.
    unsafe {
        let mut s: libc::statvfs = std::mem::zeroed();
        if libc::statvfs(path.as_ptr(), &raw mut s) == 0 { s.f_bavail as u64 * s.f_frsize as u64 } else { 0 }
    }
}

fn choose(id: &str) -> Result<()> {
    let to = Path::new(EXTRA).join("choice");
    let new = to.with_extension("new");
    fs::write(&new, id)?;
    fs::rename(new, to)
}

impl Models {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn find(&self, id: &str) -> std::result::Result<&Model, String> {
        self.all.iter().find(|m| m.id == id).ok_or_else(|| "Такой модели в списке нет".into())
    }

    fn view(&self) -> View {
        let computer = Computer { free_mb: free() >> 20, ..Computer::look() };
        let state = self.state();
        let loading = state.job.as_ref().and_then(|j| self.find(&j.id).ok()).map(|m| Loading { id: m.id.clone(), got: [EXTRA, MEMORY].map(|h| len(&partial(h, m))).into_iter().max().unwrap_or(0) });
        let possible: Vec<Model> = self.all.iter().filter(|m| local::ready(m) || home(m).is_some()).cloned().collect();
        let in_memory = |m: &&Model| local::weights(m).map_or(home(m) == Some(MEMORY), |w| w.starts_with(MEMORY));
        View {
            measured: local::measured(),
            best: computer.best(&possible, &local::measured()).map_or(String::new(), |m| m.id.clone()),
            computer,
            ready: self.all.iter().filter(|m| local::ready(m)).map(|m| m.id.clone()).collect(),
            memory: self.all.iter().filter(in_memory).map(|m| m.id.clone()).collect(),
            homeless: self.all.iter().filter(|m| !possible.contains(m)).map(|m| m.id.clone()).collect(),
            models: self.all.clone(),
            choice: local::choice(),
            running: local::running(),
            loading,
            trouble: state.trouble.clone(),
        }
    }

    fn act(self: &Arc<Self>, ask: Ask) -> std::result::Result<(), String> {
        let saved = |r: Result<()>| r.map_err(|e| format!("Не записалось: {e}"));
        match ask {
            Ask::State => return Ok(()),
            Ask::Use { id } if id.is_empty() || id == local::NONE => saved(choose(&id))?,
            Ask::Use { id } => {
                if !local::ready(self.find(&id)?) {
                    return Err("Эта модель ещё не скачана".into());
                }
                saved(choose(&id))?;
            }
            Ask::Remove { id } => {
                let m = self.find(&id)?;
                if self.state().job.as_ref().is_some_and(|j| j.id == id) {
                    return Err("Модель сейчас скачивается".into());
                }
                if local::choice() == id {
                    saved(choose(""))?;
                }
                for dir in [EXTRA, MEMORY].map(|home| Path::new(home).join(&m.id)).iter().filter(|d| d.exists()) {
                    fs::remove_dir_all(dir).map_err(|e| format!("Не удалилось: {e}"))?;
                }
            }
            Ask::Stop => {
                if let Some(job) = &mut self.state().job {
                    job.stop = true;
                    if let Some(curl) = &mut job.curl {
                        let _ = curl.kill();
                    }
                }
            }
            Ask::Get { id } => {
                let m = self.find(&id)?.clone();
                if !Computer::look().fits(&m) {
                    return Err(format!("Для {} не хватит памяти", m.name));
                }
                if local::ready(&m) {
                    saved(choose(&id))?;
                    self.state().trouble.clear();
                    return Ok(());
                }
                let mut state = self.state();
                if state.job.is_some() {
                    return Err("Одна модель уже скачивается".into());
                }
                let Some(home) = home(&m) else {
                    let need = (m.size_bytes + SPARE).saturating_sub(len(&partial(EXTRA, &m)) + free());
                    return Err(format!("Не хватает места: нужно ещё {} ГБ", need.div_ceil(1 << 30)));
                };
                state.job = Some(Job { id, ..Job::default() });
                state.trouble.clear();
                drop(state);
                let me = self.clone();
                thread::spawn(move || {
                    let end = me.load(home, &m);
                    let mut state = me.state();
                    let stopped = state.job.take().is_some_and(|j| j.stop);
                    if let (Err(why), false) = (end, stopped) {
                        eprintln!("agos-models: {}: {why}", m.id);
                        state.trouble = why;
                    }
                });
                return Ok(());
            }
        }
        self.state().trouble.clear();
        Ok(())
    }

    /// Скачивает недостающее, сверяет сумму и включает модель.
    fn load(&self, home: &str, m: &Model) -> std::result::Result<(), String> {
        let to = partial(home, m);
        let dir = to.parent().ok_or("нет папки")?;
        fs::create_dir_all(dir).and_then(|()| fs::set_permissions(dir, Permissions::from_mode(0o755))).map_err(|e| e.to_string())?;
        if len(&to) > m.size_bytes {
            fs::remove_file(&to).map_err(|e| e.to_string())?;
        }
        if len(&to) < m.size_bytes {
            let mut curl = Command::new("/usr/bin/curl");
            curl.env_clear()
                .args(["--disable", "--silent", "--show-error", "--fail", "--location", "--proto", "=https", "--proto-redir", "=https"])
                // Обрыв посреди гигабайтов обычное дело: продолжаем с того же места.
                .args(["--retry", "8", "--retry-all-errors", "--connect-timeout", "20", "--speed-limit", "1000", "--speed-time", "60"])
                .args(["--continue-at", "-", "--max-filesize", &m.size_bytes.to_string(), "--output"])
                .arg(&to)
                .arg("--")
                .arg(&m.source)
                .stdin(Stdio::null());
            // SAFETY: между fork и exec один простой вызов. Без службы curl не остаётся.
            unsafe {
                curl.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    Ok(())
                });
            }
            {
                let mut state = self.state();
                let job = state.job.as_mut().ok_or("остановлено")?;
                if job.stop {
                    return Err("остановлено".into());
                }
                job.curl = Some(curl.spawn().map_err(|e| e.to_string())?);
            }
            let good = loop {
                thread::sleep(Duration::from_millis(300));
                let mut state = self.state();
                let curl = state.job.as_mut().and_then(|j| j.curl.as_mut()).ok_or("остановлено")?;
                if let Some(how) = curl.try_wait().map_err(|e| e.to_string())? {
                    break how.success();
                }
            };
            if !good {
                return Err("Скачивание оборвалось. Проверьте интернет и нажмите ещё раз: скачанное не пропадёт".into());
            }
        }
        let sum = Command::new("sha256sum").arg(&to).output().map_err(|e| e.to_string())?;
        if len(&to) != m.size_bytes || !sum.stdout.starts_with(m.sha256.as_bytes()) {
            let _ = fs::remove_file(&to);
            return Err("Файл пришёл не тот, что записан в AgOS. Он удалён".into());
        }
        if self.state().job.as_ref().is_some_and(|j| j.stop) {
            return Err("остановлено".into());
        }
        fs::set_permissions(&to, Permissions::from_mode(0o644)).and_then(|()| fs::rename(&to, local::place(home, m))).and_then(|()| choose(&m.id)).map_err(|e| format!("Не записалось: {e}"))
    }

    /// Выбранная модель жила в памяти, и её стёрло выключение: скачиваем снова, пока человек не остановит.
    fn restore(self: &Arc<Self>) {
        let id = local::choice();
        for _ in 0..PATIENCE {
            let lost = self.find(&id).is_ok_and(|m| !local::ready(m) && home(m) == Some(MEMORY));
            if !lost || local::choice() != id || self.act(Ask::Get { id: id.clone() }).is_err() {
                return;
            }
            while self.state().job.is_some() {
                thread::sleep(Duration::from_secs(1));
            }
            // Без ошибки не скачалось: человек нажал «Остановить».
            if self.state().trouble.is_empty() {
                return;
            }
            thread::sleep(Duration::from_secs(60));
        }
    }

    fn answer(self: &Arc<Self>, s: UnixStream) -> Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        let ask: Ask = wire::receive(&mut BufReader::new(&s))?;
        let end = self.act(ask);
        let mut view = self.view();
        if let Err(why) = end {
            view.trouble = why;
        }
        wire::send(&s, &view)
    }
}

fn run() -> Result<()> {
    let (me, human) = (start::user("agos-models")?, start::user("agos")?);
    if me.uid == 0 {
        return Err(Error::other("служба не работает от root"));
    }
    fs::create_dir_all(EXTRA)?;
    chown(EXTRA, Some(me.uid), Some(me.gid))?;
    fs::set_permissions(EXTRA, Permissions::from_mode(0o755))?;
    let door = start::listen(SOCKET, me, human)?;
    peer::become_user(me)?;
    let models = Arc::new(Models { all: local::catalog(), state: Mutex::default() });
    let again = models.clone();
    thread::spawn(move || again.restore());
    for s in door.incoming() {
        let s = s?;
        if peer::uid_of(&s)? != human.uid {
            continue;
        }
        let models = models.clone();
        thread::spawn(move || {
            if let Err(e) = models.answer(s) {
                eprintln!("agos-models: {e}");
            }
        });
    }
    Ok(())
}

fn main() {
    start::main("agos-models", run);
}
