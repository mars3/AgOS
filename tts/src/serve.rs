//! Одно соединение: одна речь. Клиент пишет текст как есть, по мере прихода, и закрывает запись.
//! В ответ строка с частотой (`22050`), дальше звук: i16, один канал. Модели нет: ответа нет.
//!
//! Клиент ушёл: чтение прекращается на том же предложении.

use crate::peer;
use crate::text::Reader;
use std::io::{self, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

/// Больше одному ответу не нужно.
const MAX_TEXT: u64 = 64 * 1024;
/// Пауза между предложениями.
const PAUSE_MS: u32 = 180;
/// Молчащий клиент соединение не держит. Модель думает дольше, чем кажется.
const WAIT: Duration = Duration::from_secs(180);

pub trait Voice: Send + 'static {
    fn rate(&self) -> u32;
    /// Читает одно предложение. `out` вернёт `false`, если слушать больше некому.
    fn say(&mut self, text: &str, out: &mut dyn FnMut(&[f32]) -> bool);
}

/// Голос и когда им в последний раз читали.
struct Held<V> {
    voice: Option<V>,
    used: Instant,
}

/// `open` читает голос по первой просьбе, `idle` без просьб, и он уходит из памяти (ADR 0045).
pub fn serve<V: Voice>(listener: UnixListener, client: u32, open: impl Fn() -> Option<V> + Send + Sync + 'static, idle: Option<Duration>) -> io::Result<()> {
    let held: &'static Mutex<Held<V>> = Box::leak(Box::new(Mutex::new(Held { voice: None, used: Instant::now() })));
    let open: &'static (dyn Fn() -> Option<V> + Send + Sync) = Box::leak(Box::new(open));
    if let Some(idle) = idle {
        std::thread::spawn(move || {
            loop {
                std::thread::sleep((idle / 4).max(Duration::from_millis(10)));
                let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
                if held.used.elapsed() >= idle {
                    held.voice = None;
                }
            }
        });
    }
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        if peer::uid_of(&stream).ok() == Some(client) {
            std::thread::spawn(move || {
                let _ = speak(stream, held, open);
            });
        }
    }
    Ok(())
}

fn speak<V: Voice>(mut out: UnixStream, held: &Mutex<Held<V>>, open: &dyn Fn() -> Option<V>) -> io::Result<()> {
    // Берёт голос, читая его заново, если он уже ушёл из памяти.
    let lock = || {
        let mut held = held.lock().unwrap_or_else(|e| e.into_inner());
        held.used = Instant::now();
        if held.voice.is_none() {
            held.voice = open();
        }
        held
    };
    let Some(rate) = lock().voice.as_ref().map(V::rate) else { return Ok(()) };
    out.set_read_timeout(Some(WAIT))?;
    out.set_write_timeout(Some(WAIT))?;
    let (tx, sentences) = mpsc::channel();
    let text = out.try_clone()?;
    // Текст принимается отдельно: пока идёт чтение, модель продолжает отвечать.
    std::thread::spawn(move || listen(text, |s| tx.send(s).is_ok()));
    writeln!(out, "{rate}")?;
    let pause = vec![0u8; (rate * PAUSE_MS / 1000) as usize * 2];
    for sentence in sentences {
        let mut there = !peer::gone(&out);
        // Модель занята только на одно предложение: новая речь не ждёт конца прежней.
        if there {
            let mut held = lock();
            if let Some(v) = held.voice.as_mut() {
                v.say(&sentence, &mut |pcm| {
                    there = out.write_all(&bytes(pcm)).is_ok();
                    there
                });
            }
            held.used = Instant::now();
        }
        if !there || out.write_all(&pause).is_err() {
            break;
        }
    }
    // Чтение текста ещё может ждать клиента.
    out.shutdown(Shutdown::Both)
}

fn listen(stream: UnixStream, mut say: impl FnMut(String) -> bool) {
    let mut stream = stream.take(MAX_TEXT);
    let mut reader = Reader::default();
    let (mut part, mut tail) = ([0; 2048], Vec::new());
    loop {
        let n = match stream.read(&mut part) {
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => 0,
        };
        if n == 0 {
            reader.finish().into_iter().all(say);
            return;
        }
        tail.extend_from_slice(&part[..n]);
        // Буква могла прийти наполовину.
        let whole = match std::str::from_utf8(&tail) {
            Ok(_) => tail.len(),
            Err(e) if e.error_len().is_none() => e.valid_up_to(),
            Err(_) => return,
        };
        let rest = tail.split_off(whole);
        let text = String::from_utf8(std::mem::replace(&mut tail, rest)).unwrap_or_default();
        if !reader.push(&text).into_iter().all(&mut say) {
            return;
        }
    }
}

fn bytes(pcm: &[f32]) -> Vec<u8> {
    pcm.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * f32::from(i16::MAX)) as i16).to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};

    /// Вместо речи: по отсчёту на букву.
    struct Fake(Arc<AtomicUsize>);

    impl Voice for Fake {
        fn rate(&self) -> u32 {
            1000
        }
        fn say(&mut self, text: &str, out: &mut dyn FnMut(&[f32]) -> bool) {
            self.0.fetch_add(1, Ordering::SeqCst);
            for _ in text.chars() {
                if !out(&vec![2.0; 1000]) {
                    return;
                }
            }
        }
    }

    fn start(name: &str, voice: Option<Fake>) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("agos-tts-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let said = voice.map(|v| v.0);
        std::thread::spawn(move || serve(listener, peer::me().uid, move || said.clone().map(Fake), None));
        path
    }

    #[test]
    fn text_becomes_sound() {
        let path = start("sound", Some(Fake(Arc::default())));
        let mut s = UnixStream::connect(&path).unwrap();
        // «Да» разорвано посреди буквы.
        let text = "Да. Нет".as_bytes();
        s.write_all(&text[..1]).unwrap();
        std::thread::sleep(Duration::from_millis(50));
        s.write_all(&text[1..]).unwrap();
        s.shutdown(Shutdown::Write).unwrap();
        let mut all = Vec::new();
        s.read_to_end(&mut all).unwrap();
        assert!(all.starts_with(b"1000\n"));
        // «Да.» и «Нет»: шесть букв и две паузы по 180 мс.
        assert_eq!(all.len() - 5, (6 * 1000 + 2 * 180) * 2);
        assert_eq!(all[5..7], i16::MAX.to_le_bytes());
    }

    #[test]
    fn silence_when_nobody_listens() {
        let said = Arc::<AtomicUsize>::default();
        let path = start("gone", Some(Fake(said.clone())));
        let mut s = UnixStream::connect(&path).unwrap();
        s.write_all("Это длинное предложение для чтения вслух. ".repeat(20).as_bytes()).unwrap();
        s.read_exact(&mut [0; 100]).unwrap();
        drop(s);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(said.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn voice_leaves_memory_and_comes_back() {
        let path = std::env::temp_dir().join(format!("agos-tts-{}-idle", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let opened = Arc::<AtomicUsize>::default();
        let count = opened.clone();
        std::thread::spawn(move || {
            serve(listener, peer::me().uid, move || {
                count.fetch_add(1, Ordering::SeqCst);
                Some(Fake(Arc::default()))
            }, Some(Duration::from_millis(100)))
        });
        let read = || {
            let mut s = UnixStream::connect(&path).unwrap();
            s.write_all("Да.".as_bytes()).unwrap();
            s.shutdown(Shutdown::Write).unwrap();
            let mut all = Vec::new();
            s.read_to_end(&mut all).unwrap();
            assert!(all.len() > 5);
        };
        assert_eq!(opened.load(Ordering::SeqCst), 0);
        read();
        read();
        assert_eq!(opened.load(Ordering::SeqCst), 1);
        std::thread::sleep(Duration::from_millis(400));
        read();
        assert_eq!(opened.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn no_model_no_answer() {
        let mut s = UnixStream::connect(start("none", None)).unwrap();
        let mut all = Vec::new();
        s.read_to_end(&mut all).unwrap();
        assert!(all.is_empty());
    }
}
