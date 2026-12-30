//! Связь со службой прав: вопросы и действующие права приходят, ответы, отзывы и блокировка
//! экрана уходят. Упала служба: всё с экрана исчезает.

use crate::lock;
use agos_control::service::{Say, Show};
use agos_control::{TRUST_SOCKET, wire};
use iced::futures::Stream;
use iced::futures::channel::mpsc;
use std::io::BufReader;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::Mutex;
use std::time::Duration;

static BROKER: Mutex<Option<UnixStream>> = Mutex::new(None);

fn keep(s: Option<UnixStream>) {
    *BROKER.lock().unwrap_or_else(|e| e.into_inner()) = s;
}

pub fn say(say: Say) -> bool {
    BROKER.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|s| wire::send(s, &say).is_ok())
}

fn locked() -> bool {
    lock::locked(Path::new("/proc"))
}

/// Говорит службе, когда экран заблокировали и разблокировали.
fn watch() {
    let mut was = false;
    loop {
        std::thread::sleep(Duration::from_millis(500));
        let now = locked();
        if now != was {
            say(Say::Lock { locked: now });
            was = now;
        }
    }
}

pub fn shown() -> impl Stream<Item = Show> {
    let (tx, rx) = mpsc::unbounded();
    let path = std::env::var("AGOS_TRUST_SOCKET").unwrap_or_else(|_| TRUST_SOCKET.into());
    std::thread::spawn(watch);
    std::thread::spawn(move || {
        while !tx.is_closed() {
            if let Ok(s) = UnixStream::connect(&path)
                && let Ok(copy) = s.try_clone()
            {
                keep(Some(copy));
                // Служба могла перезапуститься, пока экран заблокирован.
                say(Say::Lock { locked: locked() });
                let mut r = BufReader::new(s);
                while let Ok(show) = wire::receive::<Show>(&mut r) {
                    let _ = tx.unbounded_send(show);
                }
                keep(None);
                let _ = tx.unbounded_send(Show::Card(None));
                let _ = tx.unbounded_send(Show::Held { held: vec![] });
            }
            std::thread::sleep(Duration::from_secs(1));
        }
    });
    rx
}
