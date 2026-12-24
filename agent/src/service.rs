//! Работа `agos-agent`: принять вопрос, спросить модель, отдать ответ.

use crate::wire::{self, Request, State};
use crate::{llm, model, peer};
use std::io::{self, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Дольше модель не грузится даже с медленной флешки: значит, она не запустилась.
const PATIENCE: Duration = Duration::from_secs(300);

pub struct Agent {
    pub client: u32,
    pub models: PathBuf,
    pub llm: PathBuf,
    waiting: Mutex<Option<Instant>>,
    talking: Mutex<()>,
}

impl Agent {
    pub fn new(client: u32, models: PathBuf, llm: PathBuf) -> Agent {
        Agent { client, models, llm, waiting: Mutex::new(Some(Instant::now())), talking: Mutex::new(()) }
    }

    pub fn state(&self) -> State {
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
        let mut say = |state: State| writeln!(s, "{}", state.word());
        let question = match request {
            Request::Status => return say(self.state()),
            Request::TooLong => return say(State::TooLong),
            Request::Ask(q) => q,
        };
        let Ok(_talking) = self.talking.try_lock() else { return say(State::Busy) };
        let state = self.state();
        say(state)?;
        if state != State::Ready {
            return Ok(());
        }
        llm::ask(&self.llm, &question, |text| s.write_all(text.as_bytes()))?;
        s.write_all(&[0])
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
