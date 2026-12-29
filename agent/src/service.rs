//! Работа `agos-agent`: принять вопрос, спросить модель, передать её просьбы брокеру, отдать ответ.

use crate::wire::{self, Request, State};
use crate::search::{self, Plan, Source};
use crate::settings::Store;
use crate::{instant, llm, model, peer, skills};
use agos_control::apps::{self, App};
use serde_json::{Value, json};
use std::io::{self, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Дольше модель не грузится даже с медленной флешки: значит, она не запустилась.
const PATIENCE: Duration = Duration::from_secs(300);

/// Прочитать, прочитать ещё и ответить. Дальше модель ходит по кругу.
const ROUNDS: usize = 3;

fn say(s: &mut UnixStream, state: State) -> io::Result<()> {
    writeln!(s, "{}", state.word())
}

pub struct Agent {
    pub client: u32,
    pub models: PathBuf,
    pub llm: PathBuf,
    pub broker: PathBuf,
    settings: Store,
    waiting: Mutex<Option<Instant>>,
    pub(crate) talking: Mutex<()>,
}

impl Agent {
    pub fn new(client: u32, models: PathBuf, llm: PathBuf, broker: PathBuf, settings: PathBuf) -> Agent {
        Agent { client, models, llm, broker, settings: Store::open(settings), waiting: Mutex::new(Some(Instant::now())), talking: Mutex::new(()) }
    }

    pub fn state(&self) -> State {
        // Модель другого устройства годится, даже когда своей здесь нет (ADR 0048).
        if llm::borrowed(&self.llm).is_some_and(llm::ready) {
            return State::Ready;
        }
        if let Err(why) = model::find(&self.models) {
            return why;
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
        };
        // Быстрой команде модель не нужна: она работает и пока та грузится, и пока занята.
        let apps = apps::load();
        // «Найди в интернете» и кнопка поиска важнее: там слова человека, а не команда.
        let commands = if find { vec![] } else { instant::parse(&question, &apps, &front) };
        if !commands.is_empty() {
            writeln!(s, "{}", State::Ready.word())?;
            for (i, call) in commands.iter().enumerate() {
                if i > 0 {
                    s.write_all(b"\n")?;
                }
                match skills::ask(&self.broker, call, &question, &mut s)? {
                    skills::End::Said { text, done } => {
                        s.write_all(text.as_bytes())?;
                        // Не вышло первое: второе человек уже мог и не хотеть.
                        if !done {
                            break;
                        }
                    }
                    skills::End::Read(text) => s.write_all(text.as_bytes())?,
                }
            }
            return s.write_all(&[0]);
        }
        let Ok(talking) = self.talking.try_lock() else { return say(&mut s, State::Busy) };
        let state = self.state();
        say(&mut s, state)?;
        if state != State::Ready {
            return Ok(());
        }
        self.talk(&mut s, &question, find, &apps)?;
        // Конец ответа человек видит, когда следующий вопрос уже можно задать.
        drop(talking);
        s.write_all(&[0])
    }

    /// Модель отвечает или просит. Что получилось из просьбы, говорит служба, а не модель:
    /// модель могла бы назвать сделанным то, что человек запретил.
    fn talk(&self, s: &mut UnixStream, question: &str, find: bool, apps: &[App]) -> io::Result<()> {
        let functions = skills::functions(question, apps);
        let settings = self.settings.get();
        let plan = if find { search::query(question).map_or(Plan::TooLong, Plan::Asked) } else { search::plan(question, !functions.is_empty()) };
        match plan {
            Plan::Asked(_) if !settings.web => return s.write_all("Поиск в интернете выключен в настройках ответов".as_bytes()),
            Plan::TooLong => return s.write_all("Для поиска вопрос слишком длинный. Сократите его до 200 знаков".as_bytes()),
            Plan::Asked(query) => return self.search(s, question, &query, settings.short)?.map_or(Ok(()), |why| s.write_all(format!("Не получилось найти. {why}").as_bytes())),
            Plan::Fresh(query) if settings.web => match self.search(s, question, &query, settings.short)? {
                None => return Ok(()),
                Some(why) if search::only_online(question) => return write!(s, "{why}. {}", search::NOT_FROM_MEMORY),
                Some(why) => writeln!(s, "{why}. Отвечаю по памяти, сведения могли устареть.\n")?,
            },
            Plan::Fresh(_) if search::only_online(question) => return write!(s, "Поиск в интернете выключен в настройках ответов. {}", search::NOT_FROM_MEMORY),
            _ => {}
        }
        let mut messages = vec![llm::system(!functions.is_empty(), settings.short), json!({"role": "user", "content": question})];
        for _ in 0..ROUNDS {
            let mut wrote = false;
            let calls = llm::ask(&self.llm, &messages, &functions, llm::Length::Usual, |text| {
                // Перед вызовом функции модель любит вставить пустые строки.
                let text = if wrote { text } else { text.trim_start() };
                wrote |= !text.is_empty();
                s.write_all(text.as_bytes())
            })?;
            let mut read: Vec<Value> = vec![];
            for (i, call) in calls.iter().enumerate() {
                if wrote || i > 0 {
                    s.write_all(b"\n")?;
                }
                wrote = true;
                match skills::ask(&self.broker, call, question, s)? {
                    skills::End::Said { text, .. } => s.write_all(text.as_bytes())?,
                    // Прочитанное человеку пересказывает модель.
                    skills::End::Read(text) => {
                        wrote = false;
                        let id = format!("call_{i}");
                        read.push(json!({"role": "assistant", "content": "", "tool_calls": [{"id": id, "type": "function", "function": {"name": call.name, "arguments": call.arguments}}]}));
                        read.push(json!({"role": "tool", "tool_call_id": id, "content": text}));
                    }
                }
            }
            if read.is_empty() {
                return Ok(());
            }
            messages.append(&mut read);
        }
        s.write_all("Не получилось ответить. Спросите иначе".as_bytes())
    }

    /// Ищет и отвечает по найденному. Возвращает причину, если искать не вышло.
    fn search(&self, s: &mut UnixStream, question: &str, query: &str, short: bool) -> io::Result<Option<String>> {
        // Человек видит, что именно уходит из компьютера.
        writeln!(s, "Ищу в интернете: {query}\n")?;
        let ask = search::request(query, skills::words(question));
        let sources: Vec<Source> = match skills::request(&self.broker, &ask, true, s)? {
            skills::End::Said { text: why, .. } => return Ok(Some(why.trim_start_matches("Не получилось. ").into())),
            skills::End::Read(found) => match serde_json::from_str(&found) {
                Ok(sources) => sources,
                Err(e) => {
                    eprintln!("agos-agent: ответ поиска: {e}");
                    return Ok(Some("Непонятный ответ поиска".into()));
                }
            },
        };
        let mut wrote = false;
        // Функций нет, и вызовы, если модель их всё же придумает, никуда не идут.
        llm::ask(&self.llm, &search::messages(question, &sources, short), &[], if short { llm::Length::Paragraph } else { llm::Length::Web }, |text| {
            let text = if wrote { text } else { text.trim_start() };
            wrote |= !text.is_empty();
            s.write_all(text.as_bytes())
        })?;
        s.write_all(search::list(&sources).as_bytes())?;
        Ok(None)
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
            });
        }
    }
}
