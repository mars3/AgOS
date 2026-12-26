//! Самообучение локальной модели (ADR 0039). Пока компьютер свободен и стоит на зарядке, учит надстройку (LoRA)
//! на разговорах, которые удались, сдаёт за неё экзамен и включает, только если стало лучше.
//!
//! Сети нет, root нет. Сама модель на диске не меняется, поэтому вернуть прежнюю можно всегда.

use agos_agent::learn::{self, Active, Ask, LORA, Phase, SOCKET, View};
use agos_agent::lessons::{self, Lesson, Marks};
use agos_agent::{LLM_SOCKET, MODELS, llm, local, model, skills};
use agos_control::{apps, peer, start, wire};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, File, Permissions};
use std::io::{BufReader, Error, Result, Write};
use std::os::unix::fs::{MetadataExt, PermissionsExt, chown};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// Записи разговоров. Пишет их `agos-agent`, здесь они только читаются.
const TALKS: [&str; 2] = ["/var/agos/ai/talks.old.jsonl", "/var/agos/ai/talks.jsonl"];
const HOME: &str = "/var/agos/ai/learn";
const TRAINER: &str = "/usr/libexec/agos-finetune";
/// Свой `llama-server` для экзамена. Папка закрыта всем, кроме службы.
const EXAM: &str = "/run/agos-learn/exam.sock";

const EPOCHS: usize = 2;
/// Человек столько ничего не спрашивал: можно начинать.
const SILENCE: Duration = Duration::from_secs(15 * 60);
/// После вопроса человека обучение ждёт столько.
const POLITE: Duration = Duration::from_secs(60);
/// Обучению нужна вторая копия модели и место под расчёт. Число предварительное, замера ещё не было.
const FREE_MB: u64 = 7000;

/// Остановил человек или забытый разговор. Причина уже записана.
const STOPPED: &str = "Обучение остановлено";

type Outcome<T> = std::result::Result<T, String>;

/// Переживает перезагрузку.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    on: bool,
    /// Последний пример, который видела хоть одна попытка: неудачу не повторяем на том же самом.
    seen: u64,
    previous: Option<Active>,
    last: String,
    /// Начатое обучение. После выключения питания продолжается с последней отметки.
    job: Option<Active>,
}

#[derive(Default)]
struct State {
    saved: Saved,
    phase: Phase,
    paused: bool,
    percent: u8,
    now: bool,
    stop: bool,
    /// Работа идёт, даже если фаза ещё не названа.
    busy: bool,
}

struct Learner {
    state: Mutex<State>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn home(name: &str) -> PathBuf {
    Path::new(HOME).join(name)
}

fn said(e: Error) -> String {
    format!("Обучение прервалось: {e}")
}

fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let new = path.with_extension("new");
    fs::write(&new, bytes)?;
    File::open(&new)?.sync_all()?;
    fs::rename(new, path)
}

fn book() -> lessons::Book {
    lessons::read(&TALKS.map(|p| fs::read_to_string(p).unwrap_or_default()).join("\n"))
}

fn silence() -> Duration {
    let last = fs::metadata(TALKS[1]).and_then(|m| m.modified()).ok();
    last.and_then(|t| t.elapsed().ok()).unwrap_or(Duration::MAX)
}

/// Настольный компьютер без батареи всегда на зарядке.
fn plugged() -> bool {
    let read = |p: PathBuf| fs::read_to_string(p).unwrap_or_default().trim().to_string();
    let all: Vec<PathBuf> = fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().map(|e| e.path()).collect();
    let laptop = all.iter().any(|p| read(p.join("type")) == "Battery" && read(p.join("scope")) != "Device");
    !laptop || all.iter().any(|p| read(p.join("online")) == "1")
}

fn free_mb() -> u64 {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    text.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

fn load() -> f32 {
    fs::read_to_string("/proc/loadavg").ok().and_then(|t| t.split(' ').next()?.parse().ok()).unwrap_or(99.0)
}

/// Сколько процессорного времени потратила модель, с которой говорит человек.
fn spent(user: u32) -> u64 {
    fs::read_dir("/proc").into_iter().flatten().flatten().filter(|e| e.metadata().is_ok_and(|m| m.uid() == user)).filter_map(|e| {
        let stat = fs::read_to_string(e.path().join("stat")).ok()?;
        let rest: Vec<&str> = stat.rsplit_once(')')?.1.split_whitespace().collect();
        Some(rest.get(11)?.parse::<u64>().ok()? + rest.get(12)?.parse::<u64>().ok()?)
    }).sum()
}

fn signal(child: &Child, what: libc::c_int) {
    // SAFETY: процесс наш и ещё не дождан, номер не мог достаться другому.
    unsafe { libc::kill(child.id() as libc::pid_t, what) };
}

/// Программа без окружения. Считает, только когда процессор никому не нужен, и умирает вместе со службой.
fn quiet(program: &str) -> Command {
    let mut c = Command::new(program);
    c.env_clear().env("HOME", "/var/empty").current_dir("/").stdin(Stdio::null());
    // SAFETY: между fork и exec только простые вызовы. Не вышло понизить очередь: останется обычная.
    unsafe {
        c.pre_exec(|| {
            let lowest: libc::sched_param = std::mem::zeroed();
            libc::sched_setscheduler(0, libc::SCHED_IDLE, &raw const lowest);
            libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
            Ok(())
        });
    }
    c
}

/// Доля сделанного из вывода программы обучения.
fn percent(log: &str) -> u8 {
    let Some(data) = log.rfind("train: ").and_then(|at| log[at..].split("data=").nth(1)) else { return 0 };
    let number = |s: &str| s.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<f64>().unwrap_or(0.0);
    let Some((done, all)) = data.split_once('/').map(|(a, b)| (number(a), number(b).max(1.0))) else { return 0 };
    // Строка проверки кончает эпоху. После последней новой строки «train» уже не будет.
    let epochs = log[..log.rfind("train: ").unwrap_or(0)].lines().filter(|l| l.contains("val: ")).count() as f64;
    ((epochs + done / all) / EPOCHS as f64 * 100.0).min(99.0) as u8
}

impl Learner {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn change(&self, what: impl FnOnce(&mut Saved)) -> Result<()> {
        let mut state = self.state();
        what(&mut state.saved);
        save(&home("state.json"), &serde_json::to_vec(&state.saved)?)
    }

    fn view(&self) -> View {
        let ready = book().lessons.len();
        let state = self.state();
        let active = learn::active(Path::new(LORA)).unwrap_or_default();
        View {
            on: state.saved.on,
            ready,
            need: lessons::NEED,
            phase: state.phase,
            paused: state.paused,
            percent: state.percent,
            learned_at: active.at,
            lessons: active.lessons.len(),
            back: active.at > 0,
            last: state.saved.last.clone(),
            trouble: if Path::new(TRAINER).exists() { String::new() } else { "Программы обучения в этой версии AgOS ещё нет".into() },
        }
    }

    fn act(&self, ask: Ask) -> Outcome<()> {
        let failed = |e: Error| format!("Не записалось: {e}");
        match ask {
            Ask::State => {}
            Ask::On(on) => {
                self.change(|s| s.on = on).map_err(failed)?;
                self.state().stop |= !on;
            }
            Ask::Now => {
                if !Path::new(TRAINER).exists() {
                    return Err("Программы обучения в этой версии AgOS ещё нет".into());
                }
                if !self.state().saved.on {
                    return Err("Сначала включите самообучение".into());
                }
                let ready = book().lessons.len();
                if ready < lessons::NEED {
                    return Err(format!("Пока примеров {ready}, а нужно хотя бы {}", lessons::NEED));
                }
                if !plugged() {
                    return Err("Подключите зарядку: от батареи модель не учится".into());
                }
                if free_mb() < FREE_MB {
                    return Err("Не хватает свободной памяти. Закройте лишние программы".into());
                }
                self.state().now = true;
            }
            Ask::Stop => {
                self.change(|s| {
                    s.job = None;
                    s.last = STOPPED.into();
                }).map_err(failed)?;
                self.state().stop = true;
            }
            Ask::Back => {
                let previous = self.state().saved.previous.clone();
                learn::switch(Path::new(LORA), previous.as_ref()).map_err(failed)?;
                self.change(|s| {
                    s.previous = None;
                    s.last = "Возвращена прежняя версия по вашей просьбе".into();
                }).map_err(failed)?;
                self.tidy();
            }
            Ask::Reset => {
                learn::switch(Path::new(LORA), None).map_err(failed)?;
                self.change(|s| *s = Saved { on: s.on, last: "Всё выученное стёрто".into(), ..Saved::default() }).map_err(failed)?;
                self.state().stop = true;
                self.tidy();
            }
        }
        Ok(())
    }

    /// Удаляет надстройки, к которым уже не вернуться, и остатки прерванного обучения.
    fn tidy(&self) {
        let state = self.state();
        let keep: Vec<String> = learn::active(Path::new(LORA)).into_iter().chain(state.saved.previous.clone()).chain(state.saved.job.clone()).map(|a| a.file).collect();
        for e in fs::read_dir(LORA).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.ends_with(".gguf") && !keep.contains(&name) {
                let _ = fs::remove_file(e.path());
            }
        }
        // В рабочей папке лежат разговоры человека: без начатого дела ей быть незачем.
        if state.saved.job.is_none() && !state.busy {
            let _ = fs::remove_dir_all(home("work"));
        }
    }

    /// Забытое человеком забывает и модель, сразу, а не после следующего обучения.
    fn forget(&self, book: &lessons::Book) -> Result<()> {
        let bad = |a: &Active| lessons::must_forget(a, book);
        let (previous, job) = {
            let s = self.state();
            (s.saved.previous.as_ref().is_some_and(bad), s.saved.job.as_ref().is_some_and(bad))
        };
        let active = learn::active(Path::new(LORA)).as_ref().is_some_and(bad);
        if !(active || previous || job) {
            return Ok(());
        }
        if active {
            learn::switch(Path::new(LORA), None)?;
        }
        self.state().stop |= job;
        self.change(|s| {
            // Остальное надо выучить заново, без забытого.
            s.seen = 0;
            if previous || active {
                s.previous = None;
            }
            if job {
                s.job = None;
            }
            s.last = "Вы попросили забыть разговор, на котором модель училась. Выученное выключено, модель выучится заново без него".into();
        })?;
        self.tidy();
        Ok(())
    }

    /// Модель с надстройкой не запустилась: `agos-llm` уже работает без неё, остаётся её убрать.
    fn fallen(&self) -> Result<()> {
        let broken = local::running().broken_lora;
        if broken.is_empty() || learn::active(Path::new(LORA)).is_none_or(|a| a.file != broken) {
            return Ok(());
        }
        learn::switch(Path::new(LORA), None)?;
        self.change(|s| {
            s.previous = None;
            s.last = "С выученным модель не запустилась. Работает исходная".into();
        })?;
        self.tidy();
        Ok(())
    }

    fn ready_to_start(&self, book: &lessons::Book) -> bool {
        let state = self.state();
        let asked = state.now;
        let on = state.saved.on && Path::new(TRAINER).exists();
        let enough = book.lessons.len() >= lessons::NEED;
        let news = state.saved.job.is_some() || lessons::fresh(&book.lessons, state.saved.seen) >= lessons::FRESH;
        drop(state);
        let idle = asked || (silence() >= SILENCE && load() < 1.0);
        on && enough && (news || asked) && idle && plugged() && free_mb() >= FREE_MB
    }

    fn phase(&self, phase: Phase) {
        let mut state = self.state();
        (state.phase, state.percent, state.paused) = (phase, 0, false);
    }

    /// Ждёт программу. Человек спросил, выдернул зарядку: она замирает и продолжает потом.
    fn wait(&self, mut child: Child, log: &Path) -> Outcome<()> {
        let model = peer::find("agos-llm").map_or(u32::MAX, |u| u.uid);
        let (mut before, mut busy, mut looked) = (spent(model), None::<Instant>, Instant::now());
        loop {
            thread::sleep(Duration::from_secs(1));
            // Обучение идёт часами, а забывать надо сразу.
            if looked.elapsed() > Duration::from_secs(20) {
                looked = Instant::now();
                self.forget(&book()).map_err(said)?;
                prune(&home("work/marks"));
            }
            if self.state().stop {
                let _ = child.kill();
                let _ = child.wait();
                return Err(STOPPED.into());
            }
            if let Some(how) = child.try_wait().map_err(said)? {
                return if how.success() { Ok(()) } else { Err(format!("Программа обучения остановилась: {how}")) };
            }
            let used = spent(model);
            // 100 долей в секунде: пятая часть ядра значит, что модель отвечает.
            if used.saturating_sub(before) > 20 {
                busy = Some(Instant::now());
            }
            before = used;
            let pause = busy.is_some_and(|b| b.elapsed() < POLITE) || !plugged();
            let mut state = self.state();
            if pause != state.paused {
                signal(&child, if pause { libc::SIGSTOP } else { libc::SIGCONT });
                state.paused = pause;
            }
            if state.phase == Phase::Train {
                state.percent = percent(&fs::read_to_string(log).unwrap_or_default());
            }
        }
    }

    fn train(&self, weights: &Path, rows: &str, args: &[&str], log: &Path) -> Outcome<String> {
        let to = File::options().create(true).append(true).open(log).map_err(said)?;
        let window = fs::read_to_string(home("work/window")).map_err(said)?;
        let child = quiet(TRAINER)
            .arg("--model").arg(weights)
            .arg("--file").arg(home(rows))
            .arg("--chat-template-file").arg(home("work/plain.jinja"))
            .args(["--assistant-loss-only", "--device", "none", "--ctx-size", &window, "--batch-size", &window, "--ubatch-size", &window])
            .args(["--lora-rank", "8", "--lora-alpha", "16", "--threads", &local::Computer::look().cores.to_string()])
            .args(args)
            .stdout(Stdio::null())
            .stderr(to)
            .spawn()
            .map_err(said)?;
        self.wait(child, log)?;
        fs::read_to_string(log).map_err(said)
    }

    /// Складывает примеры так, как модель видит их в работе. Проверочные кладёт последними.
    fn prepare(&self, teach: &[&Lesson], check: &[&Lesson]) -> Outcome<(usize, usize)> {
        let model = Path::new(LLM_SOCKET);
        let row = |l: &Lesson| -> Option<(String, usize)> {
            let asked = llm::post(model, "/apply-template", &lessons::prompt(l)?)?;
            let (asked, answer) = (asked["prompt"].as_str()?, l.messages.last()?["content"].as_str()?);
            let size = llm::post(model, "/tokenize", &json!({"content": format!("{asked}{answer}")}))?["tokens"].as_array()?.len();
            // Две метки конца ответа в запас.
            Some((lessons::row(asked, answer), size + 2))
        };
        let teach: Vec<_> = teach.iter().filter_map(|l| Some((row(l)?, l.strong))).collect();
        let check: Vec<_> = check.iter().filter_map(|l| row(l)).collect();
        let window = lessons::window(&teach.iter().map(|((_, size), _)| *size).chain(check.iter().map(|(_, size)| *size)).collect::<Vec<_>>());
        // Что длиннее окна, программа обучения молча выбросит и собьёт счёт проверочных. Выбрасываем сами.
        let fits = |size: usize| size <= window;
        let learn: Vec<String> = teach.into_iter().filter(|((_, size), _)| fits(*size)).flat_map(|((row, _), strong)| std::iter::repeat_n(row, if strong { 2 } else { 1 })).collect();
        let held: Vec<String> = check.into_iter().filter(|(_, size)| fits(*size)).map(|(row, _)| row).collect();
        if learn.len() < lessons::NEED / 2 || held.len() < 4 {
            return Err("Подходящих примеров пока мало, обучение отложено".into());
        }
        let work = home("work");
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).map_err(said)?;
        let put = |name: &str, rows: &[&[String]]| fs::write(work.join(name), rows.concat().join("\n") + "\n").map_err(said);
        put("rows.jsonl", &[&learn, &held])?;
        put("check.jsonl", &[&learn[..1], &held])?;
        fs::write(work.join("window"), window.to_string()).map_err(said)?;
        fs::write(work.join("plain.jinja"), lessons::TEMPLATE).map_err(said)?;
        Ok((learn.len(), held.len()))
    }

    /// Ошибка на проверочных примерах, которых обучение не видело. Скорость обучения ноль: ничего не меняется.
    fn loss(&self, weights: &Path, adapter: Option<&Path>, name: &str) -> Outcome<f64> {
        let rows = fs::read_to_string(home("work/check.jsonl")).map_err(said)?.lines().count();
        let log = home("work").join(format!("{name}.log"));
        let _ = fs::remove_file(&log);
        let (split, out) = (share(1, rows - 1), home("work/scrap.gguf"));
        let out = out.to_string_lossy();
        let mut args = vec!["--epochs", "1", "--learning-rate", "0", "--weight-decay", "0", "--val-split", &split, "--output", &out];
        let adapter = adapter.map(|a| a.to_string_lossy().into_owned());
        if let Some(a) = &adapter {
            args.extend(["--lora", a]);
        }
        lessons::loss(&self.train(weights, "work/check.jsonl", &args, &log)?).ok_or_else(|| "Не удалось измерить, стала ли модель лучше. Оставлена прежняя".into())
    }

    /// Экзамен на отдельной копии модели: `scales` говорит, какие надстройки включены.
    fn exam(&self, scales: &Value) -> Vec<bool> {
        let apps = apps::load();
        lessons::questions().iter().take_while(|_| !self.state().stop).map(|q| {
            let functions = skills::functions(&q.ask, &apps);
            let mut body = json!({
                "messages": [llm::system(llm::Mode::of(&functions), true, ""), {"role": "user", "content": q.ask}],
                "stream": true, "max_tokens": 200, "temperature": 0, "lora": scales,
                "chat_template_kwargs": {"enable_thinking": false},
            });
            if !functions.is_empty() {
                body["tools"] = functions.into();
            }
            let mut text = String::new();
            let calls = llm::stream(Path::new(EXAM), &body, Duration::from_secs(300), |t| {
                text += t;
                Ok(())
            });
            calls.is_ok_and(|c| q.passed(&text, &c))
        }).collect()
    }

    fn exams(&self, weights: &Path, old: Option<&Path>, new: &Path) -> Outcome<(Vec<bool>, Vec<bool>)> {
        let _ = fs::remove_file(EXAM);
        let mut c = quiet("/usr/bin/llama-server");
        c.arg("--model").arg(weights).args(["--host", EXAM, "--parallel", "1", "--ctx-size", "4096", "--cache-ram", "0", "--device", "none", "--reasoning", "off", "--offline", "--no-ui", "--no-slots", "--lora-init-without-apply"]);
        for a in old.into_iter().chain([new]) {
            c.arg("--lora").arg(a);
        }
        let mut server = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(said)?;
        let began = Instant::now();
        let up = loop {
            thread::sleep(Duration::from_secs(1));
            if llm::ready(Path::new(EXAM)) {
                break true;
            }
            if began.elapsed() > Duration::from_secs(300) || self.state().stop || server.try_wait().ok().flatten().is_some() {
                break false;
            }
        };
        let last = usize::from(old.is_some());
        let only = |on: Option<usize>| (0..=last).map(|i| json!({"id": i, "scale": if on == Some(i) { 1.0 } else { 0.0 }})).collect::<Value>();
        let marks = up.then(|| (self.exam(&only(old.map(|_| 0))), self.exam(&only(Some(last)))));
        let _ = server.kill();
        let _ = server.wait();
        marks.ok_or_else(|| "Экзамен не состоялся, оставлена прежняя".into())
    }

    /// Одно обучение от начала до решения. Учит всегда с нуля на всех примерах: так забытое не остаётся внутри.
    fn study(&self, book: &lessons::Book) -> Outcome<String> {
        let weights = model::find(Path::new(MODELS)).map_err(|_| "Встроенной модели нет или ей не хватает памяти")?.weights;
        if !local::choice().is_empty() {
            return Err("Учится только встроенная модель, а сейчас выбрана другая".into());
        }
        let resumed = self.state().saved.job.clone().filter(|_| home("work/rows.jsonl").exists());
        let job = if let Some(job) = resumed {
            job
        } else {
            self.phase(Phase::Prepare);
            let (teach, check) = lessons::split(&book.lessons);
            self.prepare(&teach, &check)?;
            let at = now();
            Active { file: format!("{at}.gguf"), base: weights.file_name().unwrap_or_default().to_string_lossy().into(), at, lessons: teach.iter().map(|l| l.id).collect() }
        };
        self.change(|s| {
            s.job = Some(job.clone());
            s.seen = book.lessons.last().map_or(0, |l| l.id);
        }).map_err(said)?;

        self.phase(Phase::Train);
        let count = |name: &str| fs::read_to_string(home(name)).map(|t| t.lines().count()).map_err(said);
        let held = count("work/check.jsonl")?.saturating_sub(1);
        let split = share(count("work/rows.jsonl")? - held, held);
        let new = Path::new(LORA).join(&job.file);
        let (out, marks) = (new.to_string_lossy().into_owned(), home("work/marks"));
        let log = home("work/train.log");
        if !new.exists() {
            self.train(&weights, "work/rows.jsonl", &[
                "--epochs", &EPOCHS.to_string(), "--learning-rate", "1e-4", "--lr-scheduler", "cosine", "--warmup-ratio", "0.1", "--val-split", &split,
                "--checkpoint-save-steps", "20", "--checkpoint-save-dir", &marks.to_string_lossy(), "--auto-resume", "--output", &out,
            ], &log)?;
        }
        // Файл обязан быть: программа обучения и при неудачной записи кончается без ошибки.
        fs::set_permissions(&new, Permissions::from_mode(0o640)).map_err(said)?;

        self.phase(Phase::Exam);
        let old = learn::adapter(Path::new(LORA), &weights);
        let before = self.loss(&weights, old.as_deref(), "old")?;
        let after = self.loss(&weights, Some(&new), "new")?;
        let (was, is) = self.exams(&weights, old.as_deref(), &new)?;
        if self.state().stop {
            return Err(STOPPED.into());
        }
        println!("agos-learn: ошибка {before:.3} и {after:.3}, экзамен {} и {} из {}", was.iter().filter(|p| **p).count(), is.iter().filter(|p| **p).count(), is.len());
        lessons::better(&Marks { exam: was, loss: before }, &Marks { exam: is, loss: after })?;
        // Смена надстройки перезапускает модель: ответ человеку обрывать нельзя.
        while silence() < POLITE {
            thread::sleep(Duration::from_secs(5));
        }
        self.forget(&self::book()).map_err(said)?;
        if self.state().stop {
            return Err(STOPPED.into());
        }
        let previous = learn::active(Path::new(LORA));
        learn::switch(Path::new(LORA), Some(&job)).map_err(said)?;
        self.change(|s| s.previous = previous).map_err(said)?;
        Ok(format!("Модель выучила ваши примеры: {}. На проверочных ошибается меньше на {:.0}%", job.lessons.len(), (1.0 - after / before) * 100.0))
    }

    fn live(&self) {
        loop {
            // Записи перечитываются редко, а на кнопку «Учиться сейчас» отвечаем сразу.
            for _ in 0..20 {
                if self.state().now {
                    break;
                }
                thread::sleep(Duration::from_secs(1));
            }
            let book = book();
            if let Err(e) = self.forget(&book) {
                eprintln!("agos-learn: {e}");
            }
            if let Err(e) = self.fallen() {
                eprintln!("agos-learn: {e}");
            }
            if !self.ready_to_start(&book) {
                // Пока решали, условия изменились: просьба не должна сработать через час.
                self.state().now = false;
                continue;
            }
            {
                let mut state = self.state();
                (state.now, state.stop, state.busy) = (false, false, true);
            }
            let end = self.study(&book);
            self.phase(Phase::Rest);
            let last = end.unwrap_or_else(|why| why);
            println!("agos-learn: {last}");
            if let Err(e) = self.change(|s| {
                s.job = None;
                if last != STOPPED {
                    s.last = last;
                }
            }) {
                eprintln!("agos-learn: {e}");
            }
            self.state().busy = false;
            self.tidy();
        }
    }

    fn answer(&self, s: UnixStream) -> Result<()> {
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

/// Продолжать можно с последней отметки, предпоследняя на случай, если питание пропало посреди записи.
fn prune(dir: &Path) {
    let mut all: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all.truncate(all.len().saturating_sub(2));
    for old in all {
        let _ = fs::remove_dir_all(old);
    }
}

/// Доля проверочных для программы обучения. Она округляет вниз, поэтому полпримера в запас.
fn share(learn: usize, check: usize) -> String {
    format!("{:.6}", (check as f64 - 0.5) / (learn + check) as f64)
}

fn run() -> Result<()> {
    let (me, human, model) = (start::user("agos-agent")?, start::user("agos")?, start::user("agos-llm")?);
    if me.uid == 0 {
        return Err(Error::other("служба не работает от root"));
    }
    // Надстройка выучена на разговорах человека, читать её может только сама модель.
    for (dir, group, mode) in [(LORA, model.gid, 0o2750), (HOME, me.gid, 0o700), ("/run/agos-learn", me.gid, 0o700)] {
        fs::create_dir_all(dir)?;
        chown(dir, Some(me.uid), Some(group))?;
        fs::set_permissions(dir, Permissions::from_mode(mode))?;
    }
    let door = start::listen(SOCKET, me, human)?;
    // Кончается память: первым уходит обучение, потом модель, экран последним.
    File::options().write(true).open("/proc/self/oom_score_adj")?.write_all(b"1000")?;
    start::drop_rights(me)?;
    // SAFETY: простой вызов. Новые файлы читает группа, остальные нет.
    unsafe { libc::umask(0o027) };
    let saved = fs::read(home("state.json")).ok().and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default();
    let learner = Arc::new(Learner { state: Mutex::new(State { saved, ..State::default() }) });
    learner.tidy();
    let me = learner.clone();
    thread::spawn(move || me.live());
    for s in door.incoming() {
        let s = s?;
        if peer::uid_of(&s)? != human.uid {
            continue;
        }
        let me = learner.clone();
        thread::spawn(move || {
            if let Err(e) = me.answer(s) {
                eprintln!("agos-learn: {e}");
            }
        });
    }
    Ok(())
}

fn main() {
    start::main("agos-learn", run);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress() {
        let first = "train: [#] data=0000010/0000040 loss=1 \rtrain: [#] data=0000020/0000040 loss=1 ";
        assert_eq!((percent(""), percent(first)), (0, 25));
        let second = format!("{first}\nval:   [#] data=0000008/0000008 loss=1\n\ntrain: [#] data=0000020/0000040 loss=1 ");
        assert_eq!(percent(&second), 75);
    }

    #[test]
    fn trainer_splits_exactly_where_we_do() {
        for (learn, check) in [(1, 4), (32, 8), (240, 60), (599, 60)] {
            let val: f32 = share(learn, check).parse().unwrap();
            assert_eq!(((learn + check) as f32 * (1.0 - val)) as usize, learn);
        }
    }
}
