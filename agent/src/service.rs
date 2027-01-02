//! Работа `agos-agent`: принять вопрос, спросить модель, передать её просьбы брокеру, отдать ответ.
//!
//! Дело в несколько шагов идёт по кругу: модель просит, служба делает и показывает ей результат,
//! пока дело не кончится (ADR 0038).

use crate::router;
use crate::outside::{self, Outside};
use crate::llm::{Call, Length, Mode};
use crate::harness;
use crate::memory::{self, Lesson, Memory, Said, Turn};
use crate::reading::{self, Check, Desk};
use crate::search::{self, Plan, Source};
use crate::settings::{Settings, Store};
use crate::skills::End;
use crate::verify;
use crate::wire::{self, Request, State};
use crate::faults::{self, Want};
use crate::{calc, instant, llm, local, model, peer, skills};
use agos_control::apps::{self, App};
use agos_control::service::Ask;
use agos_control::specs::{self, Specs};
use agos_control::trouble::{How, Report};
use agos_control::clock;
use serde_json::{Value, json};
use std::io::{self, ErrorKind, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Дольше модель не грузится даже с медленной флешки: значит, она не запустилась.
const PATIENCE: Duration = Duration::from_secs(300);

/// Дальше модель ходит по кругу.
const ROUNDS: usize = 12;
/// Человеку хватает начала вывода команды, модель получает больше.
const SHOWN: usize = 300;
/// Знаков на токен: у русского текста около трёх, у кода и путей меньше. Берём с запасом.
const PER_TOKEN: usize = 2;
/// Так служба прав говорит об отказе человека. После него дело не продолжают.
const NO: [&str; 2] = ["Человек отказал", "Человек не ответил"];

fn say(s: &mut UnixStream, state: State) -> io::Result<()> {
    writeln!(s, "{}", state.word())
}

pub struct Agent {
    pub client: u32,
    pub models: PathBuf,
    pub llm: PathBuf,
    pub broker: PathBuf,
    /// Служба внешних ИИ: у неё своя модель спрашивает, когда затрудняется (ADR 0071).
    pub cloud: Option<PathBuf>,
    settings: Store,
    memory: Memory,
    about: OnceLock<String>,
    /// Что предложили починить и когда.
    offered: Mutex<Option<(Instant, String)>>,
    waiting: Mutex<Option<Instant>>,
    /// Последний поиск: та же просьба читает дальше, а не то же самое.
    reading: Mutex<Option<Desk>>,
    pub(crate) talking: Mutex<()>,
}

impl Agent {
    pub fn new(client: u32, models: PathBuf, llm: PathBuf, broker: PathBuf, settings: PathBuf) -> Agent {
        let memory = Memory::open(settings.parent().map(Into::into).unwrap_or_default());
        Agent { client, models, llm, broker, cloud: None, settings: Store::open(settings), memory, about: OnceLock::new(), offered: Mutex::default(), reading: Mutex::default(), waiting: Mutex::new(Some(Instant::now())), talking: Mutex::new(()) }
    }

    pub fn state(&self) -> State {
        // Модель другого устройства годится, даже когда своей здесь нет (ADR 0060).
        if llm::borrowed(&self.llm).is_some_and(llm::ready) {
            return State::Ready;
        }
        if let Err(why) = model::find(&self.models) {
            return why;
        }
        if local::choice() == local::NONE {
            // Включат модель: ей снова дадут время загрузиться.
            *self.waiting.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return State::Off;
        }
        let ready = llm::ready(&self.llm);
        let mut waiting = self.waiting.lock().unwrap_or_else(|e| e.into_inner());
        if ready {
            *waiting = None;
            return State::Ready;
        }
        if waiting.get_or_insert_with(Instant::now).elapsed() > PATIENCE { State::Failed } else { State::Loading }
    }

    fn answer(&self, mut s: UnixStream) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        let request = wire::read_request(&mut s)?;
        let (question, front, find) = match request {
            Request::Status => return say(&mut s, self.state()),
            Request::TooLong => return say(&mut s, State::TooLong),
            Request::Settings => return write!(s, "{}\n{}\0", State::Ready.word(), self.settings.get().line()),
            Request::Set(word) => {
                let new = self.settings.change(&word)?;
                return write!(s, "{}\n{}\0", State::Ready.word(), new.line());
            }
            Request::Ask(q, front) => (q, front, false),
            Request::Find(q) => (q, String::new(), true),
            Request::Group(said) => return self.group(&mut s, &said),
        };
        let settings = self.settings.get();
        // «Кино» может значить «открой ютуб»: так человек научил.
        let question = if find || !settings.memory { question } else { self.memory.meant(&question).unwrap_or(question) };
        let mut question = question;
        if !find {
            let said = self.memory.command(&question, settings.memory).or_else(|| self.memory.judged(&question)).or_else(|| known(&question).map(Said::Answer));
            match said {
                Some(Said::Answer(text)) => {
                    // «Забудь всё» и «новый разговор» забывают и прочитанные страницы.
                    if self.memory.recent().is_empty() {
                        *self.reading.lock().unwrap() = None;
                    }
                    return write!(s, "{}\n{}\0", State::Ready.word(), text.replace('\0', ""));
                }
                Some(Said::Again(fixed)) => question = fixed,
                None => {}
            }
        }
        let offered = self.offered.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(tool) = faults::doctor(&question).filter(|_| !find) {
            writeln!(s, "{}", State::Ready.word())?;
            self.doctor(&mut s, &question, tool, settings)?;
            return s.write_all(&[0]);
        }
        if !find {
            // «Да» на предложение починить, сделанное только что.
            let agreed = offered.filter(|(when, _)| faults::agrees(&question) && when.elapsed() < Duration::from_secs(600)).map(|(_, about)| (Want::Fix, about));
            if let Some((want, about)) = agreed.or_else(|| faults::about(&question, &apps::load())) {
                writeln!(s, "{}", State::Ready.word())?;
                self.fault(&mut s, &question, want, &about, settings)?;
                return s.write_all(&[0]);
            }
        }
        // Пример считает код: сразу, без модели и без ошибок в счёте (ADR 0057).
        if let Some(text) = calc::answer(&question).filter(|_| !find) {
            let messages = vec![json!({"role": "user", "content": question}), json!({"role": "assistant", "content": text})];
            self.memory.done(Turn { id: self.memory.next(), messages, ..Turn::default() }, settings.memory);
            return write!(s, "{}\n{text}\0", State::Ready.word());
        }
        // Быстрой команде модель не нужна: она работает и пока та грузится, и пока занята.
        let apps = apps::load();
        let task = self.memory.next();
        // «Найди в интернете» и кнопка поиска важнее: там слова человека, а не команда.
        let commands = if find || skills::background(&question) { vec![] } else { instant::parse(&question, &apps, &front) };
        if !commands.is_empty() {
            writeln!(s, "{}", State::Ready.word())?;
            let mut turn = Turn { id: task, messages: vec![json!({"role": "user", "content": question})], ..Turn::default() };
            for (i, call) in commands.iter().enumerate() {
                if i > 0 {
                    s.write_all(b"\n")?;
                }
                let (text, done) = match skills::ask(&self.broker, call, &question, task, &mut s)? {
                    End::Said { text, done } => (text, done),
                    End::Read(text) => (text, true),
                };
                s.write_all(text.as_bytes())?;
                turn.messages.extend(exchange(call, i, &text));
                // Не вышло первое: второе человек уже мог и не хотеть.
                if !done {
                    break;
                }
            }
            self.memory.done(turn, settings.memory);
            return s.write_all(&[0]);
        }
        let Ok(talking) = self.talking.try_lock() else { return say(&mut s, State::Busy) };
        let state = self.state();
        say(&mut s, state)?;
        if state != State::Ready {
            return Ok(());
        }
        self.talk(&mut s, &question, task, find, &apps, settings)?;
        // Конец ответа человек видит, когда следующий вопрос уже можно задать.
        drop(talking);
        s.write_all(&[0])
    }

    /// Реплика своей модели в общем разговоре. Без функций, памяти и быстрых команд: в тексте слова
    /// других ИИ, и по ним на компьютере ничего не должно происходить.
    fn group(&self, s: &mut UnixStream, said: &str) -> io::Result<()> {
        let Ok(_talking) = self.talking.try_lock() else { return say(s, State::Busy) };
        let state = self.state();
        say(s, state)?;
        if state != State::Ready {
            return Ok(());
        }
        let settings = self.settings.get();
        let mut system = llm::system(Mode::Talk, settings.short, "");
        let mut more = format!("{}\n{GROUP}", system["content"].as_str().unwrap_or(""));
        if settings.consult {
            more += " Если не знаешь или не уверен, так и скажи и спроси другого участника: напиши @Имя и вопрос.";
        }
        system["content"] = more.into();
        let messages = [system, json!({"role": "user", "content": format!("{said}\n\nНапиши свою следующую реплику.")})];
        llm::ask(&self.llm, &messages, &[], Length::Long(512), |text| s.write_all(text.replace('\0', "").as_bytes()))?;
        s.write_all(&[0])
    }

    /// Своя модель не справилась: тот же вопрос, без разговора и памяти, уходит подключённому ИИ (ADR 0071).
    fn consult(&self, s: &mut UnixStream, question: &str) -> io::Result<()> {
        let Some(cloud) = &self.cloud else { return Ok(()) };
        let far = Outside { client: self.client, cloud: cloud.clone(), broker: self.broker.clone() };
        let Some(a) = far.agents().into_iter().next() else { return Ok(()) };
        write!(s, "\n\nНе уверен. Спрашиваю у «{}», ему уходит только ваш вопрос.\n\n", a.name)?;
        let ask = outside::Ask { agent: a.id.clone(), question: question.into(), ..outside::Ask::default() };
        if let Err(why) = far.talk(s, &a, &ask) {
            s.write_all(why.as_bytes())?;
        }
        Ok(())
    }

    /// Доктор (ADR 0061). Отчёт проверки человек видит как есть, без пересказа моделью.
    fn doctor(&self, s: &mut UnixStream, question: &str, tool: &str, settings: Settings) -> io::Result<()> {
        let task = self.memory.next();
        let request = Ask { tool: tool.into(), reason: skills::words(question), task, ..Ask::default() };
        let (End::Said { text, .. } | End::Read(text)) = skills::request(&self.broker, &request, tool == "system.doctor.check", s)?;
        s.write_all(text.as_bytes())?;
        let messages = vec![json!({"role": "user", "content": question}), json!({"role": "assistant", "content": text})];
        self.memory.done(Turn { id: task, messages, files: true, short: settings.short, ..Turn::default() }, settings.memory);
        Ok(())
    }

    /// Разбор сбоя. Известную причину говорит код, и модель для этого не нужна.
    fn fault(&self, s: &mut UnixStream, question: &str, want: Want, about: &str, settings: Settings) -> io::Result<()> {
        let task = self.memory.next();
        let ask = |tool: &str| Ask { tool: tool.into(), object: about.into(), reason: skills::words(question), task, ..Ask::default() };
        writeln!(s, "Смотрю записи о {}\n", faults::title(about))?;
        let report: Report = match skills::request(&self.broker, &ask("log.read"), true, s)? {
            End::Said { text, .. } => return s.write_all(text.as_bytes()),
            End::Read(found) => match serde_json::from_str(&found) {
                Ok(r) => r,
                Err(e) => {
                    eprintln!("agos-agent: записи о сбоях: {e}");
                    return s.write_all("Записи прочитать не получилось".as_bytes());
                }
            },
        };
        let mut said = report.text();
        s.write_all(said.as_bytes())?;
        // Исправный Wi‑Fi чинить незачем, а закрыть браузер человек может просить и без сбоя.
        let mend = want == Want::Fix && (about == "browser" || report.how != How::Well && !report.fix.is_empty());
        let mut end = String::new();
        if mend {
            s.write_all(b"\n\n")?;
            let (End::Said { text, .. } | End::Read(text)) = skills::request(&self.broker, &ask("system.repair"), false, s)?;
            end = text;
        } else {
            if faults::unclear(&report) {
                self.guess(s, question, &report, &mut said)?;
            }
            let invite = faults::invite(&report);
            if !invite.is_empty() {
                *self.offered.lock().unwrap_or_else(|e| e.into_inner()) = Some((Instant::now(), report.fix.clone()));
                end = format!("\n\n{invite}");
            }
        }
        s.write_all(end.as_bytes())?;
        said += &end;
        let messages = vec![json!({"role": "user", "content": question}), json!({"role": "assistant", "content": said})];
        self.memory.done(Turn { id: task, messages, files: true, short: settings.short, ..Turn::default() }, settings.memory);
        Ok(())
    }

    /// Причины в списке нет: записи читает модель. Её слова это предположение, так человеку и сказано.
    fn guess(&self, s: &mut UnixStream, question: &str, report: &Report, said: &mut String) -> io::Result<()> {
        let talking = self.talking.try_lock();
        if talking.is_err() || self.state() != State::Ready {
            let last = report.lines.iter().rev().take(3).rev().map(|l| cut(l, 160)).collect::<Vec<_>>().join("\n");
            return write!(s, "\nПричина мне неизвестна, а модель сейчас не отвечает. Последние записи:\n{last}");
        }
        let from = said.len();
        s.write_all("\n\nПредположение ИИ: ".as_bytes())?;
        *said += "\n\nПредположение ИИ: ";
        let mut first = true;
        let asked = llm::ask(&self.llm, &faults::messages(question, report), &[], llm::Length::Paragraph, |text| {
            let text = if first { text.trim_start() } else { text };
            first &= text.is_empty();
            *said += text;
            s.write_all(text.replace('\0', "").as_bytes())
        });
        match asked {
            Err(e) if e.kind() == io::ErrorKind::BrokenPipe => Err(e),
            Err(e) => {
                eprintln!("agos-agent: разбор сбоя: {e}");
                said.truncate(from);
                s.write_all("модель не ответила".as_bytes())
            }
            Ok(_) => Ok(()),
        }
    }

    /// Модель отвечает или просит. Что получилось из просьбы, говорит служба, а не модель:
    /// модель могла бы назвать сделанным то, что человек запретил.
    fn talk(&self, s: &mut UnixStream, question: &str, task: u64, find: bool, apps: &[App], settings: Settings) -> io::Result<()> {
        let mut functions = skills::functions(question, apps);
        let plan = if find { search::query(question).map_or(Plan::TooLong, Plan::Asked) } else { search::plan(question, !functions.is_empty()) };
        match plan {
            Plan::Asked(_) if !settings.web => return s.write_all("Поиск в интернете выключен в настройках ответов".as_bytes()),
            Plan::TooLong => return s.write_all("Для поиска вопрос слишком длинный. Сократите его до 200 знаков".as_bytes()),
            Plan::Asked(query) => return self.search(s, question, &query, task, settings)?.map_or(Ok(()), |why| s.write_all(format!("Не получилось найти. {why}").as_bytes())),
            Plan::Fresh(query) if settings.web => match self.search(s, question, &query, task, settings)? {
                None => return Ok(()),
                Some(why) if search::only_online(question) => return write!(s, "{why}. {}", search::NOT_FROM_MEMORY),
                Some(why) => writeln!(s, "{why}. Отвечаю по памяти, сведения могли устареть.\n")?,
            },
            Plan::Fresh(_) if search::only_online(question) => return write!(s, "Поиск в интернете выключен в настройках ответов. {}", search::NOT_FROM_MEMORY),
            _ => {}
        }
        // Маленькая модель повторяет прошлый ответ слово в слово, даже когда просят снова или на другом языке,
        // а после отказа пишет «готово». Такое прошлое ей не показываем: проверено на Qwen3.5-2B.
        let russian = |s: &str| s.chars().any(|c| ('а'..='я').contains(&c.to_ascii_lowercase()));
        let mut past = self.memory.recent();
        past.retain(|t| {
            let asked = t.messages[0]["content"].as_str().unwrap_or("");
            !t.failed && t.short == settings.short && russian(asked) == russian(question) && !memory::same(asked, question)
        });
        let lesson = if settings.memory { self.memory.lesson(question) } else { None };
        // Опыт подсказывает функции, на которые в самих словах намёка нет. То же с короткой
        // просьбой вслед за делом: «запусти его», «а теперь удали».
        let mut more: Vec<String> = lesson.iter().flat_map(|l| l.steps.iter().map(|s| s.0.clone())).collect();
        if question.split_whitespace().count() <= 8 && follows(question) {
            more.extend(past.last().into_iter().flat_map(|t| t.tools.iter().cloned()).filter(|n| skills::is_work(n)));
        }
        // Дело в стороне: опыт и прошлая просьба не должны добавить рук на экране человека.
        let aside = skills::background(question);
        if aside {
            more.clear();
        }
        more.retain(|n| !functions.iter().any(|f| skills::name(f) == n));
        functions.extend(skills::named(&more, apps));
        if functions.is_empty() && !find && router::worth(question) {
            match router::route(&self.llm, question, apps) {
                Ok(Some(call)) => {
                    let (text, done) = match skills::ask(&self.broker, &call, question, task, s)? {
                        End::Said { text, done } => (text, done),
                        End::Read(text) => (text, true),
                    };
                    s.write_all(text.as_bytes())?;
                    let mut turn = Turn { id: task, messages: vec![json!({"role": "user", "content": question})], failed: !done, ..Turn::default() };
                    turn.messages.extend(exchange(&call, 0, &text));
                    self.memory.done(turn, settings.memory);
                    return Ok(());
                }
                Ok(None) => {}
                // Не вышло спросить: обычный путь скажет об этом сам.
                Err(e) => eprintln!("agos-agent: ступень 2: {e}"),
            }
        }
        let mut job = Job { agent: self, question, task, settings, past, lesson, functions, window: llm::window(&self.llm), retry: skills::can_retry(question), orders: skills::orders(question) };
        let mut turn = Turn { id: task, short: settings.short, learn: true, model: self.model(), ..Turn::default() };
        if !job.run(s, &mut turn)? && !aside {
            // Модель отказалась от того, что умеет. Человек этого не видел: заходим с руками.
            let core: Vec<String> = skills::CORE.iter().map(|n| n.to_string()).filter(|n| !job.functions.iter().any(|f| skills::name(f) == n)).collect();
            job.functions.extend(skills::named(&core, apps));
            job.retry = false;
            job.past.clear();
            turn.messages.clear();
            job.run(s, &mut turn)?;
        }
        // Ответ чужого ИИ в память не идёт: там чужие слова стали бы указаниями для своей модели.
        let help = settings.consult && !aside && !turn.files && turn.steps.is_empty() && last_said(&turn.messages).is_some_and(unsure);
        self.memory.done(turn, settings.memory);
        if help {
            self.consult(s, question)?;
        }
        Ok(())
    }

    /// Пусто у встроенной модели: только к ней подходит самообучение.
    fn model(&self) -> String {
        std::fs::read(local::RUNNING).ok().and_then(|b| serde_json::from_slice::<local::Running>(&b).ok()).filter(|r| !r.choice.is_empty() && !r.fell).map_or(String::new(), |r| r.name)
    }

    /// Компьютер и человек, для указаний модели.
    fn about(&self, on: bool) -> String {
        // Железо на ходу не меняется.
        let mut out = self.about.get_or_init(|| {
            let pc = Specs::default().brief();
            if pc.is_empty() { pc } else { format!("Этот компьютер: {pc}.") }
        }).clone();
        let facts = if on { self.memory.facts() } else { String::new() };
        if !facts.is_empty() {
            out += &format!("{}Человек просил помнить:\n- {facts}", if out.is_empty() { "" } else { "\n" });
        }
        let told = harness::read(harness::HARNESS.as_ref()).instructions;
        if !told.is_empty() {
            out += &format!("{}Указания человека:\n{told}", if out.is_empty() { "" } else { "\n" });
        }
        out
    }

    /// Ищет, читает страницы по одной и отвечает по заметкам (ADR 0044).
    /// Возвращает причину, если искать не вышло.
    fn search(&self, s: &mut UnixStream, question: &str, query: &str, task: u64, settings: Settings) -> io::Result<Option<String>> {
        let kept = self.reading.lock().unwrap().take().filter(|d| d.again(query));
        let mut desk = kept.unwrap_or_else(|| Desk::new(query));
        if desk.unread.is_empty() {
            // Человек видит, что именно уходит из компьютера.
            writeln!(s, "Ищу в интернете: {query}\n")?;
            let ask = search::request(query, skills::words(question));
            match skills::request(&self.broker, &ask, true, s)? {
                End::Said { text: why, .. } => return Ok(Some(why.trim_start_matches("Не получилось. ").into())),
                End::Read(found) => match serde_json::from_str(&found) {
                    Ok(found) => desk.add(found),
                    Err(e) => {
                        eprintln!("agos-agent: ответ поиска: {e}");
                        return Ok(Some("Непонятный ответ поиска".into()));
                    }
                },
            }
            if desk.unread.is_empty() {
                s.write_all("Новых страниц нет, отвечаю по прочитанным.\n".as_bytes())?;
            }
        } else {
            s.write_all("Об этом уже искал, читаю следующие страницы.\n\n".as_bytes())?;
        }
        let (began, had, mut read) = (Instant::now(), desk.notes.len(), 0);
        while let Some(page) = desk.next(read, began, had) {
            writeln!(s, "Читаю: {}", search::site(&page.url))?;
            let mut said = String::new();
            // Функций нет, и вызовы, если модель их всё же придумает, никуда не идут.
            llm::ask(&self.llm, &reading::messages(query, &page), &[], llm::Length::Note, |text| {
                if peer::gone(s) {
                    return Err(io::ErrorKind::BrokenPipe.into());
                }
                said += text;
                Ok(())
            })?;
            // Только в проверке: в журнал службы слова со страниц не попадают.
            if std::env::var_os("AGOS_SHOW_NOTES").is_some() {
                eprintln!("[{} мс] {}\n{said}\n", began.elapsed().as_millis(), page.url);
            }
            desk.notes.push(reading::note(&said, query, page));
            read += 1;
        }
        s.write_all(b"\n")?;
        let (said, used) = self.answer_by(s, question, query, &desk, settings.short)?;
        let messages = vec![json!({"role": "user", "content": question}), json!({"role": "assistant", "content": said})];
        // «Не уверен» примером для обучения не бывает.
        let learn = reading::group(query, &desk.found()).1;
        self.memory.done(Turn { id: task, messages, web: true, short: settings.short, learn, model: self.model(), ..Turn::default() }, settings.memory);
        s.write_all(search::list(&used).as_bytes())?;
        drop(used);
        *self.reading.lock().unwrap() = Some(desk);
        Ok(None)
    }

    /// Отвечает и называет страницы, по которым ответил.
    fn answer_by<'a>(&self, s: &mut UnixStream, question: &str, query: &str, desk: &'a Desk, short: bool) -> io::Result<(String, Vec<&'a Source>)> {
        let notes = desk.found();
        if notes.is_empty() {
            let said = "Не уверен: ответа на прочитанных страницах нет.".to_string();
            s.write_all(said.as_bytes())?;
            return Ok((said, desk.notes.iter().rev().take(reading::STEPS).map(|n| &n.source).collect()));
        }
        let (notes, sure) = reading::group(query, &notes);
        if !sure {
            let notes = desk.found();
            let said = reading::dispute(&notes);
            s.write_all(said.as_bytes())?;
            return Ok((said, notes.iter().map(|n| &n.source).collect()));
        }
        let used = notes.iter().map(|n| &n.source).collect();
        if short {
            let said = notes[0].answer();
            s.write_all(said.as_bytes())?;
            return Ok((said, used));
        }
        let mut check = Check::new(question, &notes);
        llm::ask(&self.llm, &reading::answer(question, &notes), &[], llm::Length::Web, |text| {
            s.write_all(check.push(text).as_bytes())
        })?;
        s.write_all(check.finish().as_bytes())?;
        if check.said.trim().is_empty() {
            // Модель добавила своё: остаётся то, что стоит на лучшей странице.
            check.said = notes[0].answer();
            s.write_all(check.said.as_bytes())?;
        }
        Ok((check.said.trim_end().to_string(), used))
    }

    pub fn serve(self: Arc<Agent>, listener: &UnixListener) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(self.client) {
                continue;
            }
            let me = self.clone();
            // Отдельный поток, чтобы состояние отвечало и во время разговора.
            // Вопросы и ответы в журнал не пишутся, только причина сбоя.
            std::thread::spawn(move || {
                if let Err(e) = me.answer(s) {
                    eprintln!("agos-agent: {e}");
                }
                skills::finished(&me.broker);
            });
        }
    }
}

/// Вызов и его результат так, как их ждёт модель.
fn exchange(call: &Call, n: usize, result: &str) -> [Value; 2] {
    let id = format!("call_{n}");
    let arguments = if call.arguments.trim().is_empty() { "{}" } else { &call.arguments };
    [
        json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "type": "function", "function": {"name": call.name, "arguments": arguments}}]}),
        json!({"role": "tool", "tool_call_id": id, "content": result}),
    ]
}

/// Вопросы, на которые маленькая модель отвечает неверно, а система знает точно.
fn known(question: &str) -> Option<String> {
    let q = question.to_lowercase().replace('ё', "е");
    let q = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && !["пожалуйста", "скажи", "подскажи", "а", "сейчас", "сегодня", "мне", "какие", "покажи", "назови"].contains(w)).collect::<Vec<_>>().join(" ");
    match q.as_str() {
        "который час" | "сколько времени" | "сколько время" | "какое время" | "время" | "который час время" | "какой день" | "какое число" | "какая дата" | "какой день недели" | "дата" | "what time is it" | "what day is it" => {
            let now = specs::today(clock::now());
            let mut c = now.chars();
            Some(c.next()?.to_uppercase().chain(c).collect())
        }
        "что ты умеешь" | "что ты можешь" | "что ты умеешь делать" | "что ты можешь делать" | "твои возможности" | "у тебя возможности" | "what can you do" => Some(ABLE.into()),
        "характеристики" | "характеристики пк" | "характеристики моего пк" | "характеристики у моего пк" | "характеристики у меня" | "характеристики у моего компьютера" | "характеристики компьютера" | "характеристики моего компьютера"
        | "характеристики ноутбука" | "характеристики моего ноутбука" | "характеристики у моего ноутбука" | "характеристики этого компьютера" | "характеристики этого ноутбука" | "характеристики системы" | "что у меня за компьютер" | "что у меня за ноутбук" | "какой у меня компьютер" | "какой у меня ноутбук" => {
            Some(Specs::default().all())
        }
        _ => None,
    }
}

const ABLE: &str = "Файлы: найти, прочитать, создать, изменить, перенести, убрать в корзину.
Программы и код: написать, запустить, исправить. Найти и установить программу Linux.
Система: выполнить любую команду, поменять настройки, службы и сеть, посмотреть характеристики. О таком сначала спрошу, одно «да» действует на всю просьбу.
Приложения и сайты: открыть, нажать кнопку, ввести текст, прокрутить.
Будильники, таймеры, заметки, громкость и яркость.
Сбои: сказать, почему отпал Wi‑Fi, упал браузер или программа, и починить.
Интернет: «найди в интернете» и что искать.
Память: «запомни» и что помнить, «забудь», «что ты помнишь». Ошибся, скажите «неправильно» и как надо.";

/// Просьба, которая без прошлой непонятна.
fn follows(question: &str) -> bool {
    let q = question.to_lowercase();
    let first = q.split_whitespace().next().unwrap_or("").trim_matches(|c: char| !c.is_alphanumeric()).to_string();
    ["а", "и", "теперь", "еще", "ещё", "тогда", "да", "давай", "продолжай", "дальше", "неправильно", "неверно", "нет", "не"].contains(&first.as_str())
        || q.split(|c: char| !c.is_alphanumeric()).any(|w| ["его", "ее", "её", "их", "это", "этот", "эту", "там", "туда", "оттуда", "it", "that"].contains(&w))
}

const GROUP: &str = "Это общий разговор: человек и несколько ИИ. Ты в нём «ИИ компьютера». Отвечай коротко и только за себя, \
имя в начале не пиши, чужие слова не повторяй. Действий в этом разговоре не делаешь и не говори, что сделал.";

fn last_said(messages: &[Value]) -> Option<&str> {
    messages.iter().rev().find(|m| m["role"] == "assistant").and_then(|m| m["content"].as_str())
}

/// Модель говорит, что не знает. Смотрим только начало: дальше такие слова бывают и в хорошем ответе.
fn unsure(text: &str) -> bool {
    let t: String = text.chars().take(200).collect::<String>().to_lowercase();
    ["не знаю", "не уверен", "затрудняюсь", "не могу ответить", "не могу сказать", "нет информации", "нет сведений", "нет данных", "мне неизвестно", "i don't know", "i'm not sure", "i am not sure"].iter().any(|w| t.contains(w))
}

/// Модель говорит, что не умеет. Знаем, что умеет.
fn refuses(text: &str) -> bool {
    let t = text.to_lowercase();
    ["не могу", "не умею", "не имею", "не способ", "нет доступа", "нет возможности", "нет прямого доступа", "не вижу ваш", "не вижу файл", "i can't access", "i cannot access", "don't have access", "i'm unable"].iter().any(|w| t.contains(w))
}

/// Модель говорит, что сделала, а ни одного шага не было.
fn boasts(text: &str) -> bool {
    let t = text.to_lowercase().replace('ё', "е");
    ["готов", "написал", "написан", "выполнен", "выполнил", "создан", "создал", "удален", "удалил", "установлен", "установил", "записан", "записал", "сделано", "сделал", "перемещен", "запущен", "запустил", "изменен", "изменил", "включен", "отключен"]
        .iter().any(|w| t.split(|c: char| !c.is_alphanumeric()).any(|x| x.starts_with(w)))
}

const NOTHING: &str = "Ничего не сделано: просьба не превратилась в действие. Скажите её точнее";

/// Что уходит человеку: ход дела строками, ответ модели после него.
struct Out<'a> {
    s: &'a mut UnixStream,
    /// Что вставить перед следующими словами.
    gap: &'static str,
    /// Строка не закончена.
    open: bool,
}

impl Out<'_> {
    fn text(&mut self, text: &str) -> io::Result<()> {
        if text.is_empty() {
            return Ok(());
        }
        self.s.write_all(self.gap.as_bytes())?;
        (self.gap, self.open) = ("", true);
        self.s.write_all(text.replace('\0', "").as_bytes())
    }

    /// Начать новую строку: дальше может написать и служба прав.
    fn fresh(&mut self) -> io::Result<()> {
        if self.open {
            self.s.write_all(b"\n")?;
        }
        (self.gap, self.open) = ("", false);
        Ok(())
    }

    fn line(&mut self, text: &str) -> io::Result<()> {
        self.fresh()?;
        self.s.write_all(text.replace('\0', "").as_bytes())?;
        self.s.write_all(b"\n")?;
        self.gap = "\n";
        Ok(())
    }
}

/// Одна просьба человека от начала до конца.
struct Job<'a> {
    agent: &'a Agent,
    question: &'a str,
    task: u64,
    settings: Settings,
    past: Vec<Turn>,
    lesson: Option<Lesson>,
    functions: Vec<Value>,
    window: usize,
    /// Отказ модели ещё можно не показывать, а попробовать иначе.
    retry: bool,
    /// Просят сделать, а не рассказать.
    orders: bool,
}

impl Job<'_> {
    /// Всё, что видит модель до первого шага.
    fn start(&self, mode: Mode) -> (Vec<Value>, usize) {
        let mut messages = vec![llm::system(mode, self.settings.short, &self.agent.about(self.settings.memory))];
        // На слабом ПК история занимает не больше четверти окна.
        let mut left = (self.window * PER_TOKEN / 4).min(12_000);
        let mut old: Vec<Vec<Value>> = vec![];
        for t in self.past.iter().rev() {
            let part = if mode == Mode::Talk { words_only(t) } else { t.messages.clone() };
            let size = length(&part);
            if size > left {
                break;
            }
            left -= size;
            old.push(part);
        }
        messages.extend(old.into_iter().rev().flatten());
        let mut asked = self.question.to_string();
        if let Some(l) = self.lesson.as_ref().filter(|_| mode != Mode::Talk) {
            asked += &format!("\n\n(На похожую просьбу «{}» раньше сработало: {}. Если подходит, сделай так же.)", l.question, l.steps.iter().map(|s| format!("{} {}", s.0, s.1)).collect::<Vec<_>>().join(", потом "));
        }
        if about_time(self.question) || mode == Mode::Work {
            asked += &format!("\n\n(Сейчас {}.)", specs::today(clock::now()));
        }
        // Навык идёт рядом с просьбой: начало разговора модель тогда не перечитывает.
        let skill = harness::read(harness::HARNESS.as_ref()).matched(self.question);
        if !skill.is_empty() {
            asked += &format!("\n\n({skill})");
        }
        let start = messages.len();
        messages.push(json!({"role": "user", "content": asked}));
        (messages, start)
    }

    /// `false`: модель отказалась, и человек этого не видел.
    fn run(&mut self, s: &mut UnixStream, turn: &mut Turn) -> io::Result<bool> {
        let mode = Mode::of(&self.functions);
        let (mut messages, start) = self.start(mode);
        let answer = if mode == Mode::Work || self.question.to_lowercase().split(|c: char| !c.is_alphanumeric()).any(|w| ["код", "кода", "скрипт", "программу", "code"].contains(&w)) { (self.window / 4).clamp(512, 2048) } else { 512 };
        let budget = self.window.saturating_sub(answer + 100) * PER_TOKEN;
        // Описания функций модель тоже читает.
        let budget = budget.saturating_sub(self.functions.iter().map(|f| f.to_string().chars().count()).sum::<usize>());
        let how = if answer == 512 { Length::Usual } else { Length::Long(answer as u32) };
        turn.tools = self.functions.iter().map(|f| skills::name(f).to_string()).collect();
        let mut out = Out { s, gap: "", open: false };
        let mut seen: Vec<(String, String)> = vec![];
        let (mut steps, mut last_good, mut told) = (vec![], true, false);
        // Что случилось на самом деле, для проверки «готово».
        let (mut changed, mut ran, mut last, mut checked) = (false, false, String::new(), true);
        for round in 0..ROUNDS {
            fit(&mut messages, start, budget);
            let (mut said, mut held, mut refused) = (String::new(), round == 0 && (self.retry || self.orders && mode == Mode::Work), false);
            let asked = llm::ask(&self.agent.llm, &messages, &self.functions, how, |text| {
                // Перед вызовом функции модель любит вставить пустые строки.
                let text = if said.is_empty() { text.trim_start() } else { text };
                said += text;
                if !held {
                    return out.text(text);
                }
                if self.retry && refuses(&said) || self.orders && mode == Mode::Work && boasts(&said) {
                    refused = true;
                    return Err(ErrorKind::Interrupted.into());
                }
                // Отказ слышно в первой же фразе, дальше ответ идёт сразу.
                if said.chars().count() < 90 && !said.contains(['.', '!', '?', '\n']) {
                    return Ok(());
                }
                held = false;
                out.text(&said)
            });
            let calls = match asked {
                Err(_) if refused && self.retry => return Ok(false),
                Err(_) if refused => {
                    out.text(NOTHING)?;
                    checked = false;
                    turn.failed = true;
                    turn.learn = false;
                    turn.messages.extend(messages.drain(start..));
                    break;
                }
                Err(e) => {
                    // Что успело прийти, человек видит, а обрыв ответа скажет о себе сам.
                    if held {
                        out.text(&said)?;
                    }
                    return Err(e);
                }
                Ok(calls) => calls,
            };
            if held {
                out.text(&said)?;
            }
            if calls.is_empty() {
                if said.trim().is_empty() && !told {
                    out.text(if steps.is_empty() { "Не получилось ответить. Спросите иначе" } else { "Готово" })?;
                }
                turn.messages.extend(messages.drain(start..));
                turn.messages.push(json!({"role": "assistant", "content": said}));
                last = said;
                break;
            }
            let first = messages.len();
            let (mut goes_on, mut stop) = (false, false);
            for call in &calls {
                let n = messages.len();
                let work = skills::is_work(&call.name);
                let key = (call.name.clone(), call.arguments.clone());
                if work && seen.iter().filter(|k| **k == key).count() > 1 {
                    stop = true;
                    out.line("Дальше не получается: повторяю одно и то же")?;
                    break;
                }
                let again = work && seen.contains(&key) && !["run_command", "system_command", "change_files"].contains(&call.name.as_str());
                seen.push(key.clone());
                if again {
                    messages.extend(exchange(call, n, "Это ты уже вызывал, результат выше. Ответь человеку или сделай другой шаг"));
                    goes_on = true;
                    continue;
                }
                if work {
                    let (text, good) = self.step(&mut out, call)?;
                    stop |= NO.iter().any(|w| text.ends_with(w));
                    turn.files |= !["pc_specs", "find_program", "search_memory", "remember"].contains(&call.name.as_str());
                    last_good = good;
                    // Неудачная команда тоже запускалась: её настоящий вывод человек видел.
                    ran |= ["run_command", "change_files", "system_command"].contains(&call.name.as_str()) && !text.is_empty() && !NO.iter().any(|w| text.ends_with(w));
                    changed |= good && !["list_files", "find_files", "read_file", "find_program", "pc_specs", "search_memory"].contains(&call.name.as_str());
                    if good {
                        steps.push(key);
                    }
                    messages.extend(exchange(call, n, &cut(&text, (budget / 3).min(12_000))));
                    goes_on = true;
                    if stop {
                        out.text(&text)?;
                        break;
                    }
                    continue;
                }
                out.fresh()?;
                match skills::ask(&self.agent.broker, call, self.question, self.task, out.s)? {
                    End::Said { text, done } => {
                        out.text(&text)?;
                        out.gap = "\n";
                        told = true;
                        changed |= done;
                        messages.extend(exchange(call, n, &text));
                        // «Нет» относится ко всей просьбе.
                        stop |= !done && mode != Mode::Work || NO.iter().any(|w| text.ends_with(w));
                        // Посреди дела простое действие это ещё один шаг.
                        goes_on |= !steps.is_empty();
                    }
                    // Прочитанное человеку пересказывает модель.
                    End::Read(text) => {
                        messages.extend(exchange(call, n, &text));
                        goes_on = true;
                    }
                }
                if stop {
                    break;
                }
            }
            if let Some(m) = messages.get_mut(first).filter(|_| !said.trim().is_empty()) {
                m["content"] = said.into();
            }
            if stop || !goes_on {
                last_good &= !stop;
                turn.failed = stop;
                turn.messages.extend(messages.drain(start..));
                break;
            }
            if round + 1 == ROUNDS {
                last_good = false;
                out.text(if steps.is_empty() { "Не получилось ответить. Спросите иначе" } else { "Дело длиннее, чем я делаю за раз. Скажите «продолжай», и пойду дальше" })?;
                turn.messages.extend(messages.drain(start..));
            }
        }
        if checked {
            let mut missing = vec![];
            for name in verify::files(self.question) {
                let find = Call { name: "find_files".into(), arguments: json!({"name": name}).to_string(), ..Call::default() };
                if let End::Read(found) = skills::ask(&self.agent.broker, &find, self.question, self.task, out.s)? && found == agos_control::disk::NONE {
                    missing.push(name);
                }
            }
            if let Some(note) = verify::note(self.question, boasts(&last), changed, ran, &missing) {
                out.gap = "\n\n";
                out.text(&note)?;
                turn.failed = true;
                turn.learn = false;
                last_good = false;
                if let Some(m) = turn.messages.last_mut().filter(|m| m["role"] == "assistant") {
                    m["content"] = format!("{}\n\n{note}", m["content"].as_str().unwrap_or("")).into();
                }
            }
        }
        // Приписки к вопросу нужны были только сейчас.
        if let Some(m) = turn.messages.first_mut() {
            m["content"] = self.question.into();
        }
        turn.steps = if last_good { steps } else { vec![] };
        Ok(true)
    }

    /// Рабочий шаг. Человек видит, что делается, модель получает результат.
    fn step(&self, out: &mut Out, call: &Call) -> io::Result<(String, bool)> {
        let args: Value = serde_json::from_str(&call.arguments).unwrap_or_default();
        let memory = &self.agent.memory;
        let on = self.settings.memory;
        match call.name.as_str() {
            "search_memory" => return Ok((if on { memory.search(args["words"].as_str().unwrap_or("")) } else { "Память выключена в настройках ответов".into() }, true)),
            "remember" => {
                let text = if on { memory.remember(args["fact"].as_str().unwrap_or("")) } else { "Память выключена в настройках ответов".into() };
                out.line(&text)?;
                return Ok((text, on));
            }
            _ => {}
        }
        if skills::translate(call, self.question).is_none() {
            return Ok(("Вызов не понят: проверь имена и значения аргументов".into(), false));
        }
        let what = skills::step(call);
        if !what.is_empty() {
            out.line(&what)?;
        }
        let (mut text, good) = match skills::ask(&self.agent.broker, call, self.question, self.task, out.s)? {
            End::Read(text) => (text, true),
            End::Said { text, .. } => (text, false),
        };
        let command = ["run_command", "change_files", "system_command"].contains(&call.name.as_str());
        let good = good && !(command && (text.starts_with("Код ошибки") || text.starts_with("Остановлено")));
        // Что сделано и чем кончилась команда, человек узнаёт не со слов модели.
        let shown = command || !good || ["write_file", "rename_file", "delete_file", "install_program", "remove_program"].contains(&call.name.as_str());
        if shown && !text.trim().is_empty() && !NO.iter().any(|w| text.ends_with(w)) {
            out.line(&cut(text.trim(), SHOWN))?;
        }
        if text.trim().is_empty() {
            text = "Выполнено, вывода нет".into();
        }
        if call.name == "run_command" && !good && !text.contains("bwrap:") && ["Read-only file system", "Permission denied", "can't create", "Operation not permitted"].iter().any(|w| text.contains(w)) {
            text += "\nrun_command меняет только папку «ИИ». Файлы человека меняет change_files, систему system_command";
        }
        if call.name == "run_command" && !good && text.contains("not found") {
            text += "\nТакой команды нет. Программу можно найти через find_program и установить";
        }
        Ok((text, good))
    }
}

fn about_time(question: &str) -> bool {
    let q = question.to_lowercase();
    q.split(|c: char| !c.is_alphanumeric()).any(|w| ["сегодня", "завтра", "вчера", "сейчас", "год", "дата", "число", "неделе", "today", "tomorrow", "now"].contains(&w))
}

fn cut(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.into();
    }
    // Ошибка обычно в конце, суть в начале.
    let (head, tail) = (max * 2 / 3, max / 3);
    format!("{}\n…\n{}", s.chars().take(head).collect::<String>(), s.chars().skip(n - tail).collect::<String>())
}

fn length(messages: &[Value]) -> usize {
    messages.iter().map(|m| m["content"].as_str().unwrap_or("").chars().count() + m["tool_calls"].as_array().map_or(0, |c| Value::from(c.clone()).to_string().chars().count()) + 10).sum()
}

/// Без функций модель видит от прошлых дел только слова: иначе она пишет вызовы текстом.
fn words_only(t: &Turn) -> Vec<Value> {
    let said = t.messages.iter().rev().find(|m| m["role"] == "assistant" && !m["content"].as_str().unwrap_or("").is_empty() && m["tool_calls"].is_null());
    match (t.messages.first(), said) {
        (Some(q), Some(a)) => vec![q.clone(), a.clone()],
        _ => vec![],
    }
}

/// Освобождает место: сначала старые результаты, потом прошлый разговор. `start`: где нынешняя просьба.
fn fit(messages: &mut [Value], start: usize, budget: usize) {
    if length(messages) <= budget {
        return;
    }
    let last = messages.len().saturating_sub(2);
    for i in start..last {
        if messages[i]["role"] == "tool" {
            messages[i]["content"] = cut(messages[i]["content"].as_str().unwrap_or(""), 200).into();
        }
        // Записанный файл уже на диске, перечитать его можно.
        if let Some(a) = messages[i].pointer_mut("/tool_calls/0/function/arguments")
            && a.as_str().is_some_and(|a| a.chars().count() > 600)
        {
            let mut args: Value = serde_json::from_str(a.as_str().unwrap_or("")).unwrap_or_default();
            for v in args.as_object_mut().into_iter().flat_map(|o| o.values_mut()) {
                *v = cut(v.as_str().unwrap_or(""), 200).into();
            }
            *a = args.to_string().into();
        }
        if length(messages) <= budget {
            return;
        }
    }
    for m in &mut messages[1..start] {
        m["content"] = cut(m["content"].as_str().unwrap_or(""), 60).into();
    }
}

/// Для самообучения (`talks.jsonl`): что увидела бы модель на этот разговор, без сведений о человеке и компьютере.
/// Сообщения с системной частью и описания функций.
pub fn replay(talk: &Value) -> Option<(Vec<Value>, Vec<Value>)> {
    let names: Vec<String> = talk["tools"].as_array()?.iter().filter_map(|n| n.as_str().map(Into::into)).collect();
    let functions = skills::named(&names, &apps::load());
    let short = talk["short"].as_bool().unwrap_or(true);
    let system = if talk["web"] == true { llm::from_web(short) } else { llm::system(Mode::of(&functions), short, "") };
    let mut messages = vec![system];
    messages.extend(talk["messages"].as_array()?.iter().cloned());
    Some((messages, functions))
}
