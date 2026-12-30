//! Части экрана без рисования: полоса, домашний экран, панель агентов, голосовая полоска.
//!
//! Каждая живёт в своём потоке, получает сообщения по одному и после них отдаёт свой вид как JSON.
//! Рисует его Quickshell (`shell/qml`), туда уходит только изменившееся (`link.rs`).

use crate::link;
use serde_json::Value;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

type Job<M> = Box<dyn FnOnce(&Sender<M>) + Send>;

/// Что сделать после сообщения. Долгая работа идёт в отдельном потоке: экран не замирает.
pub struct Task<M>(Vec<Job<M>>);

impl<M: Send + 'static> Task<M> {
    pub fn none() -> Task<M> {
        Task(vec![])
    }

    pub fn new(job: impl FnOnce(&Sender<M>) + Send + 'static) -> Task<M> {
        Task(vec![Box::new(job)])
    }

    pub fn done(message: M) -> Task<M> {
        Task::new(move |out| drop(out.send(message)))
    }

    pub fn batch(all: impl IntoIterator<Item = Task<M>>) -> Task<M> {
        Task(all.into_iter().flat_map(|t| t.0).collect())
    }

    pub fn start(self, out: &Sender<M>) {
        self.0.into_iter().for_each(|job| job(out));
    }
}

pub fn blocking<T, M: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) -> M + Send + 'static) -> Task<M> {
    Task::new(move |out| {
        let out = out.clone();
        std::thread::spawn(move || out.send(done(work())));
    })
}

pub trait Part: Send + Sized + 'static {
    type Message: Send + 'static;
    /// Под этим именем часть знает QML.
    const NAME: &'static str;

    fn update(&mut self, message: Self::Message) -> Task<Self::Message>;
    /// Вид: объект, его поля уходят в QML по отдельности.
    fn view(&self) -> Value;
    /// Что человек нажал. Незнакомое слово: `None`.
    fn press(&self, what: &str, arg: &Value) -> Option<Self::Message>;
    /// Как часто присылать `tick`.
    fn every(&self) -> Option<Duration>;
    fn tick() -> Self::Message;
}

/// Нажатие из QML.
type Press = (String, Value);

enum Event<M> {
    Own(M),
    Press(Press),
}

/// Отправитель сообщений части. Для других потоков программы.
pub fn post<M: Send + 'static>() -> (Sender<M>, Receiver<M>) {
    channel()
}

/// Запускает часть. Возвращает дверь, в которую `link` кладёт нажатия.
pub fn run<P: Part>(mut part: P, start: Task<P::Message>, (out, own): (Sender<P::Message>, Receiver<P::Message>)) -> Sender<Press> {
    let (press, pressed) = channel();
    let (all, events) = channel();
    let first = all.clone();
    std::thread::spawn(move || own.into_iter().try_for_each(|m| first.send(Event::Own(m))));
    std::thread::spawn(move || pressed.into_iter().try_for_each(|p| all.send(Event::Press(p))));
    std::thread::Builder::new()
        .name(P::NAME.into())
        .spawn(move || {
            start.start(&out);
            let mut ticked = Instant::now();
            let act = |part: &mut P, event| {
                let message = match event {
                    Event::Own(m) => Some(m),
                    Event::Press((what, arg)) => part.press(&what, &arg),
                };
                if let Some(m) = message {
                    part.update(m).start(&out);
                }
            };
            loop {
                link::show(P::NAME, part.view());
                let next = match part.every() {
                    Some(every) => events.recv_timeout((ticked + every).saturating_duration_since(Instant::now())),
                    None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
                };
                match next {
                    Ok(event) => act(&mut part, event),
                    Err(RecvTimeoutError::Timeout) => {
                        ticked = Instant::now();
                        act(&mut part, Event::Own(P::tick()));
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
                // Ответ ИИ приходит по буквам: рисовать каждую отдельно незачем.
                for event in events.try_iter().take(64).collect::<Vec<_>>() {
                    act(&mut part, event);
                }
            }
        })
        .expect("поток создаётся");
    press
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tasks_deliver_their_messages() {
        let (out, own) = channel();
        Task::batch([Task::done(1), Task::none(), blocking(|| 2, |n| n * 10)]).start(&out);
        let mut got: Vec<i32> = own.iter().take(2).collect();
        got.sort();
        assert_eq!(got, [1, 20]);
    }
}
