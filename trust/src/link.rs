//! Связь со службой прав: вопросы приходят, ответы уходят. Упала служба: вопрос исчезает.

use agos_control::service::{Answer, Card};
use agos_control::{TRUST_SOCKET, wire};
use iced::futures::Stream;
use iced::futures::channel::mpsc;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::sync::Mutex;
use std::time::Duration;

static BROKER: Mutex<Option<UnixStream>> = Mutex::new(None);

fn keep(s: Option<UnixStream>) {
    *BROKER.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

pub fn answer(id: u64, yes: bool) -> bool {
    BROKER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| wire::send(s, &Answer { id, yes }).is_ok())
}

pub fn cards() -> impl Stream<Item = Option<Card>> {
    let (tx, rx) = mpsc::unbounded();
    let path = std::env::var("AGOS_TRUST_SOCKET").unwrap_or_else(|_| TRUST_SOCKET.into());
    std::thread::spawn(move || {
        while !tx.is_closed() {
            if let Ok(s) = UnixStream::connect(&path)
                && let Ok(copy) = s.try_clone()
            {
                keep(Some(copy));
                let mut r = BufReader::new(s);
                while let Ok(card) = wire::receive::<Option<Card>>(&mut r) {
                    let _ = tx.unbounded_send(card);
                }
                keep(None);
                let _ = tx.unbounded_send(None);
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    rx
}
