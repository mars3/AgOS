//! Обучение локальной модели (ADR 0043): список пар, которые человек признал верными, и слой (LoRA) рядом с моделью.
//!
//! Сама служба не учит. Она отдаёт примеры отдельной программе `learn.py`, принимает от человека готовый слой,
//! сдаёт за него экзамен и включает, только если стало лучше. Сети нет, root нет, файл модели не меняется.

use agos_agent::learn::{self, Active, Ask, LORA, MAX_LAYER, SOCKET, View};
use agos_agent::harness::{self, HARNESS};
use agos_agent::lessons::{self, Lesson, Marks};
use agos_agent::{LLM_SOCKET, MODELS, llm, local, model};
use agos_control::service::{Ask as Request, Reply};
use agos_control::{BROKER_SOCKET, apps, peer, start, wire};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{BufReader, Error, Read, Result, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt, chown};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

/// Разговоры пишет `agos-agent`, здесь они только читаются. Последний файл свой: пары человека и убранное из списка.
const TALKS: [&str; 3] = ["/var/agos/ai/talks.old.jsonl", "/var/agos/ai/talks.jsonl", OWN];
const OWN: &str = "/var/agos/ai/learn/own.jsonl";
const HOME: &str = "/var/agos/ai/learn";
/// Свой `llama-server` для экзамена. Папка закрыта всем, кроме службы.
const EXAM: &str = "/run/agos-learn/exam.sock";
/// После вопроса человека модель столько не перезапускаем.
const POLITE: Duration = Duration::from_secs(60);
/// Экзамену нужна вторая копия сжатой модели.
const FREE_MB: u64 = 2500;

type Outcome<T> = std::result::Result<T, String>;

/// Переживает перезагрузку.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    /// Последний проверенный слой. Включён он или нет, говорит `active.json`.
    layer: Option<Active>,
    previous: Option<Active>,
    /// Примеры, отданные последними: слой принимается, только если выучен на них.
    pack: Option<Active>,
    last: String,
}

#[derive(Default)]
struct State {
    saved: Saved,
    exam: bool,
    stop: bool,
}

struct Learner {
    state: Mutex<State>,
}

fn now() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Номера своих пар: миллисекунды, а две в одну миллисекунду расходятся на единицу.
fn id_now() -> u64 {
    static LAST: AtomicU64 = AtomicU64::new(0);
    let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let last = LAST.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |last| Some(now.max(last + 1))).unwrap_or_else(|l| l);
    now.max(last + 1)
}

fn home(name: &str) -> PathBuf {
    Path::new(HOME).join(name)
}

fn failed(e: Error) -> String {
    format!("Не записалось: {e}")
}

fn save(path: &Path, bytes: &[u8]) -> Result<()> {
    let new = path.with_extension("new");
    fs::write(&new, bytes)?;
    File::open(&new)?.sync_all()?;
    fs::rename(new, path)
}

fn own(line: &str) -> Result<()> {
    let mut f = OpenOptions::new().append(true).create(true).mode(0o600).open(OWN)?;
    f.write_all(line.as_bytes())?;
    f.sync_all()
}

/// Свою пару человека стираем, разговор только убираем из списка: он принадлежит памяти ИИ.
fn skip(id: u64) -> Result<()> {
    let text = fs::read_to_string(OWN).unwrap_or_default();
    let ours = |l: &&str| serde_json::from_str::<Value>(l).is_ok_and(|v| v["id"] == id && v["messages"].is_array());
    if !text.lines().any(|l| ours(&l)) {
        return own(&format!("{}\n", json!({"id": id, "mark": "skip"})));
    }
    let left = text.lines().filter(|l| serde_json::from_str::<Value>(l).is_ok_and(|v| v["id"] != id)).fold(String::new(), |t, l| t + l + "\n");
    save(Path::new(OWN), left.as_bytes())?;
    fs::set_permissions(OWN, Permissions::from_mode(0o600))
}

fn book() -> lessons::Book {
    lessons::read(&TALKS.map(|p| fs::read_to_string(p).unwrap_or_default()).join("\n"))
}

fn silence() -> Duration {
    let last = fs::metadata(TALKS[1]).and_then(|m| m.modified()).ok();
    last.and_then(|t| t.elapsed().ok()).unwrap_or(Duration::MAX)
}

fn free_mb() -> u64 {
    let text = fs::read_to_string("/proc/meminfo").unwrap_or_default();
    text.lines().find_map(|l| l.strip_prefix("MemAvailable:")?.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0) / 1024
}

/// Встроенная модель, и сейчас отвечает именно она: слой подходит только ей.
fn weights() -> Outcome<PathBuf> {
    if !local::choice().is_empty() {
        return Err("Учится только встроенная модель, а сейчас выбрана другая".into());
    }
    Ok(model::find(Path::new(MODELS)).map_err(|_| "Встроенной модели нет или ей не хватает памяти")?.weights)
}

/// Вопрос так, как его видит модель в работе. Складывает сам `llama-server`.
fn folded(body: &Value) -> Outcome<String> {
    let said = llm::post(Path::new(LLM_SOCKET), "/apply-template", body).ok_or("Модель ещё не запустилась, попробуйте через минуту")?;
    said["prompt"].as_str().map(Into::into).ok_or_else(|| "Модель ответила непонятно".into())
}

/// Отвечает копия модели для экзамена. `scales` говорит, какие слои включены.
fn asked(mut body: Value, scales: &Value) -> Option<(String, Vec<llm::Call>)> {
    for (k, v) in [("stream", json!(true)), ("max_tokens", json!(300)), ("temperature", json!(0)), ("lora", scales.clone())] {
        body[k] = v;
    }
    let mut text = String::new();
    let calls = llm::stream(Path::new(EXAM), &body, Duration::from_secs(300), |t| {
        text += t;
        Ok(())
    });
    calls.ok().map(|c| (text, c))
}

/// Процессор достаётся экзамену последним, а умирает он вместе со службой.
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
        let pairs = lessons::pairs(&book().lessons);
        let offered = lessons::offered(&fs::read_to_string(OWN).unwrap_or_default());
        let harness = harness::read(Path::new(HARNESS));
        let state = self.state();
        let layer = state.saved.layer.clone().unwrap_or_default();
        View {
            on: learn::active(Path::new(LORA)).is_some(),
            learned_at: layer.at,
            lessons: layer.lessons.len(),
            back: state.saved.previous.is_some(),
            pairs,
            offered,
            harness,
            need: lessons::NEED,
            exam: state.exam,
            last: state.saved.last.clone(),
            ..View::default()
        }
    }

    /// Возвращает содержимое файла с примерами, если просили его.
    fn act(self: &Arc<Self>, ask: Ask, body: &mut impl Read) -> Outcome<String> {
        let dir = Path::new(LORA);
        match ask {
            Ask::State => {}
            Ask::On(on) => {
                let layer = self.state().saved.layer.clone();
                if on && layer.is_none() {
                    return Err("Слоя ещё нет".into());
                }
                learn::switch(dir, layer.as_ref().filter(|_| on)).map_err(failed)?;
                self.change(|s| s.last.clear()).map_err(failed)?;
            }
            Ask::Add { ask, answer } => {
                own(&lessons::own(id_now(), &ask, &answer, &apps::load())?).map_err(failed)?;
            }
            Ask::Skip(id) => skip(id).map_err(failed)?,
            Ask::Offer { ask, answer, by } => {
                if lessons::offered(&fs::read_to_string(OWN).unwrap_or_default()).len() >= lessons::MAX_OFFERED {
                    return Err("Очередь предложенных пар полна, человек их ещё не разобрал".into());
                }
                own(&lessons::offer(id_now(), &ask, &answer, &by, &apps::load())?).map_err(failed)?;
            }
            Ask::Accept(id) => {
                let waiting = lessons::offered(&fs::read_to_string(OWN).unwrap_or_default());
                for p in waiting.iter().filter(|p| id == 0 || p.id == id) {
                    own(&format!("{}\n", json!({"id": p.id, "mark": "praise"}))).map_err(failed)?;
                }
            }
            Ask::Harness(change) => {
                harness::write(Path::new(HARNESS), change)?;
            }
            Ask::HarnessBack => {
                harness::back(Path::new(HARNESS))?;
            }
            Ask::Pack => return self.pack(),
            Ask::Bring(size) => self.bring(size, body)?,
            Ask::Stop => self.state().stop = true,
            Ask::Back => {
                let previous = self.state().saved.previous.clone().ok_or("Предыдущего слоя нет")?;
                learn::switch(dir, Some(&previous)).map_err(failed)?;
                self.change(|s| {
                    std::mem::swap(&mut s.layer, &mut s.previous);
                    s.last = "Включён предыдущий слой".into();
                }).map_err(failed)?;
            }
            Ask::Reset => {
                learn::switch(dir, None).map_err(failed)?;
                self.state().stop = true;
                self.change(|s| *s = Saved { last: "Всё выученное стёрто".into(), ..Saved::default() }).map_err(failed)?;
                self.tidy();
            }
        }
        Ok(String::new())
    }

    /// Строки для `learn.py`: вопрос уже сложен так, как его видит модель, программе остаётся учить.
    fn pack(&self) -> Outcome<String> {
        let weights = weights()?;
        let all = book().lessons;
        if all.len() < lessons::NEED {
            return Err(format!("Пока верных пар {}, а нужно хотя бы {}", all.len(), lessons::NEED));
        }
        let (teach, check) = lessons::split(&all);
        if check.len() < 4 {
            return Err("Для проверки пока мало разных просьб, добавьте ещё несколько пар".into());
        }
        let (mut rows, mut ids) = (vec![], vec![]);
        for l in teach {
            // Функции, которой больше нет, учить незачем.
            let Some(body) = lessons::prompt(l) else { continue };
            rows.push(json!({"prompt": folded(&body)?, "answer": l.answer()}));
            ids.push(l.id);
        }
        for q in lessons::usual() {
            rows.push(json!({"prompt": folded(&lessons::plain(&q))?}));
        }
        let at = now();
        let text = rows.iter().fold(format!("{}\n", json!({"pack": at, "pairs": ids.len()})), |t, r| t + &r.to_string() + "\n");
        let base = weights.file_name().unwrap_or_default().to_string_lossy().into();
        self.change(|s| s.pack = Some(Active { file: format!("{at}.gguf"), base, at, lessons: ids })).map_err(failed)?;
        Ok(text)
    }

    /// Принимает файл слоя и отправляет его на экзамен.
    fn bring(self: &Arc<Self>, size: u64, body: &mut impl Read) -> Outcome<()> {
        if size == 0 || size > MAX_LAYER {
            return Err("Это не слой: файл слоя весит около мегабайта".into());
        }
        // Сначала дочитываем: иначе вместо отказа человек увидит оборванную связь.
        let mut bytes = vec![];
        body.take(size).read_to_end(&mut bytes).map_err(failed)?;
        let weights = weights()?;
        let sign = lessons::signed(&bytes).filter(|_| bytes.len() as u64 == size).ok_or("Это не слой, обученный learn.py")?;
        let pack = self.state().saved.pack.clone().filter(|p| p.at == sign).ok_or("Этот слой выучен не на последнем наборе примеров. Соберите набор и обучите ещё раз")?;
        if lessons::must_forget(&pack, &book()) {
            return Err("В этом слое есть разговор, который вы просили забыть. Соберите набор и обучите ещё раз".into());
        }
        if free_mb() < FREE_MB {
            return Err("Для проверки не хватает памяти. Закройте лишние программы".into());
        }
        {
            let mut state = self.state();
            if state.exam {
                return Err("Один слой уже проверяется".into());
            }
            (state.exam, state.stop) = (true, false);
        }
        // Имя своё на каждую попытку: тот же набор могли обучить дважды.
        let layer = Active { file: format!("{}.gguf", now()), ..pack };
        let me = self.clone();
        thread::spawn(move || {
            let last = me.study(&weights, &layer, &bytes).unwrap_or_else(|why| why);
            println!("agos-learn: {last}");
            if let Err(e) = me.change(|s| s.last = last) {
                eprintln!("agos-learn: {e}");
            }
            me.state().exam = false;
            me.tidy();
        });
        Ok(())
    }

    /// Прежний слой работает, пока новый не сдал экзамен и запись не легла в журнал.
    fn study(&self, weights: &Path, layer: &Active, bytes: &[u8]) -> Outcome<String> {
        let dir = Path::new(LORA);
        let new = dir.join(&layer.file);
        save(&new, bytes).map_err(failed)?;
        fs::set_permissions(&new, Permissions::from_mode(0o640)).map_err(failed)?;
        let old = learn::adapter(dir, weights);
        let book = self::book();
        let (_, check) = lessons::split(&book.lessons);
        let (was, is) = self.exams(weights, old.as_deref(), &new, &check)?;
        let right = |m: &Marks| m.exam.iter().filter(|p| **p).count();
        println!("agos-learn: похоже {:.2} и {:.2}, экзамен {} и {} из {}", was.alike, is.alike, right(&was), right(&is), is.exam.len());
        lessons::better(&was, &is)?;
        // Смена слоя перезапускает модель: ответ человеку обрывать нельзя.
        while silence() < POLITE && !self.state().stop {
            thread::sleep(Duration::from_secs(5));
        }
        if self.state().stop || lessons::must_forget(layer, &self::book()) {
            return Err("Проверка слоя остановлена".into());
        }
        let note = Request { tool: "model.learned".into(), object: layer.lessons.len().to_string(), ..Request::default() };
        if !matches!(wire::call(Path::new(BROKER_SOCKET), &note, Duration::from_secs(10)), Ok(Reply::Done { .. })) {
            return Err("Журнал не отвечает, слой не включён. Принесите его ещё раз".into());
        }
        learn::switch(dir, Some(layer)).map_err(failed)?;
        self.change(|s| s.previous = s.layer.replace(layer.clone()).filter(|a| a.base == layer.base)).map_err(failed)?;
        Ok(format!("Слой включён. Примеров в нём: {}. На проверочные просьбы модель отвечает так, как вы приняли, на {:.0}%, раньше на {:.0}%", layer.lessons.len(), is.alike * 100.0, was.alike * 100.0))
    }

    fn exams(&self, weights: &Path, old: Option<&Path>, new: &Path, check: &[&Lesson]) -> Outcome<(Marks, Marks)> {
        let _ = fs::remove_file(EXAM);
        let mut c = quiet("/usr/bin/llama-server");
        c.arg("--model").arg(weights).args(["--host", EXAM, "--parallel", "1", "--ctx-size", "4096", "--cache-ram", "0", "--device", "none", "--reasoning", "off", "--offline", "--no-ui", "--no-slots", "--lora-init-without-apply"]);
        for a in old.into_iter().chain([new]) {
            c.arg("--lora").arg(a);
        }
        let mut server = c.stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| format!("Проверка не началась: {e}"))?;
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
        let marks = up.then(|| (self.marks(&only(old.map(|_| 0)), check), self.marks(&only(Some(last)), check)));
        let _ = server.kill();
        let _ = server.wait();
        if self.state().stop {
            return Err("Проверка слоя остановлена".into());
        }
        marks.ok_or_else(|| "Модель с этим слоем не запустилась. Оставлена прежняя".into())
    }

    fn marks(&self, scales: &Value, check: &[&Lesson]) -> Marks {
        let go = || !self.state().stop;
        let exam = lessons::questions().iter().take_while(|_| go()).map(|q| asked(lessons::plain(&q.ask), scales).is_some_and(|(text, calls)| q.passed(&text, &calls))).collect();
        let alike: Vec<f64> = check.iter().take_while(|_| go()).filter_map(|l| Some(lessons::alike(&asked(lessons::prompt(l)?, scales)?.0, l.answer()))).collect();
        Marks { exam, alike: alike.iter().sum::<f64>() / alike.len().max(1) as f64 }
    }

    /// Удаляет слои, к которым уже не вернуться. Идёт проверка: её файл ещё нигде не записан, не трогаем ничего.
    fn tidy(&self) {
        let state = self.state();
        if state.exam {
            return;
        }
        let keep: Vec<String> = [&state.saved.layer, &state.saved.previous].into_iter().flatten().map(|a| a.file.clone()).collect();
        for e in fs::read_dir(LORA).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name != "active.json" && !keep.contains(&name) {
                let _ = fs::remove_file(e.path());
            }
        }
    }

    /// Забытое человеком забывает и модель, сразу.
    fn forget(&self) -> Result<()> {
        let book = book();
        let bad = |a: &Option<Active>| a.as_ref().is_some_and(|a| lessons::must_forget(a, &book));
        let saved = self.state().saved.clone();
        let (layer, previous) = (bad(&saved.layer), bad(&saved.previous));
        if !(layer || previous) {
            return Ok(());
        }
        if learn::active(Path::new(LORA)).is_some_and(|a| lessons::must_forget(&a, &book)) {
            learn::switch(Path::new(LORA), None)?;
        }
        self.change(|s| {
            if previous {
                s.previous = None;
            }
            if layer {
                s.layer = None;
                s.last = "Вы попросили забыть разговор, на котором модель училась. Слой стёрт. Чтобы вернуть остальное, обучите ещё раз".into();
            }
        })?;
        self.tidy();
        Ok(())
    }

    /// Модель со слоем не запустилась: `agos-llm` уже работает без него, остаётся его убрать.
    fn fallen(&self) -> Result<()> {
        let broken = local::running().broken_lora;
        if broken.is_empty() || learn::active(Path::new(LORA)).is_none_or(|a| a.file != broken) {
            return Ok(());
        }
        learn::switch(Path::new(LORA), None)?;
        self.change(|s| s.last = "С выученным модель не запустилась. Работает исходная".into())
    }

    fn live(&self) {
        loop {
            for e in [self.forget(), self.fallen()].into_iter().filter_map(Result::err) {
                eprintln!("agos-learn: {e}");
            }
            thread::sleep(Duration::from_secs(20));
        }
    }

    fn answer(self: &Arc<Self>, s: UnixStream, human: bool) -> Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(10)))?;
        s.set_write_timeout(Some(Duration::from_secs(10)))?;
        let mut from = BufReader::new(&s);
        let ask: Ask = wire::receive(&mut from)?;
        // `agos-agent` приносит просьбы подключённых ИИ: им можно предлагать и настраивать, но не принимать и не учить.
        let allowed = human || matches!(ask, Ask::State | Ask::Offer { .. } | Ask::Harness(_) | Ask::HarnessBack);
        let end = if allowed { self.act(ask, &mut from) } else { Err("Это решает только человек".into()) };
        let mut view = self.view();
        match end {
            Ok(pack) => view.pack = pack,
            Err(why) => view.trouble = why,
        }
        wire::send(&s, &view)
    }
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
    // Кончается память: первым уходит экзамен, потом модель, экран последним.
    File::options().write(true).open("/proc/self/oom_score_adj")?.write_all(b"1000")?;
    let me_uid = me.uid;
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
        let uid = peer::uid_of(&s)?;
        if uid != human.uid && uid != me_uid {
            continue;
        }
        let me = learner.clone();
        thread::spawn(move || {
            if let Err(e) = me.answer(s, uid == human.uid) {
                eprintln!("agos-learn: {e}");
            }
        });
    }
    Ok(())
}

fn main() {
    start::main("agos-learn", run);
}
