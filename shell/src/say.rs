//! Ответ ИИ вслух. Текст превращает в звук служба `agos-tts` (протокол в `tts/src/serve.rs`), играет `aplay`.
//!
//! Микрофон открывают, только когда `speaking` стал `false`: иначе AgOS услышит сама себя.

use crate::ai;
use std::io::{BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SOCKET: &str = "/run/agos/tts.sock";
/// Буфер 0,3 с: «замолчи» действует сразу, а короткая задержка речь не рвёт.
const PLAYER: &str = r#"exec aplay -D "default:$(agos-speaker)" -q -t raw -f S16_LE -c 1 -B 300000 -r "$1""#;

enum Sound {
    /// Звука ещё нет: модель думает или готовит первое предложение.
    Waiting,
    Playing(Child),
    Over,
}

/// Пока существует, AgOS говорит. Удаление сразу обрывает звук.
pub struct Speech {
    text: UnixStream,
    sound: Arc<Mutex<Sound>>,
}

impl Speech {
    /// `None`: озвучка выключена или службы нет.
    pub fn start() -> Option<Speech> {
        if !ai::settings(None)?.voice {
            return None;
        }
        Speech::open(Path::new(SOCKET), PLAYER)
    }

    fn open(socket: &Path, player: &'static str) -> Option<Speech> {
        let text = UnixStream::connect(socket).ok()?;
        // Служба читает текст сразу, даже когда занята речью. Экран ждать её не должен.
        text.set_write_timeout(Some(Duration::from_millis(200))).ok()?;
        let from = BufReader::new(text.try_clone().ok()?);
        let sound = Arc::new(Mutex::new(Sound::Waiting));
        let state = sound.clone();
        std::thread::spawn(move || {
            let _ = play(from, player, &state);
            // Плеер доигрывает буфер и выходит сам.
            while playing(&mut lock(&state)) {
                std::thread::sleep(Duration::from_millis(20));
            }
            *lock(&state) = Sound::Over;
        });
        Some(Speech { text, sound })
    }

    /// Следующий кусок ответа, как пришёл от ИИ.
    pub fn push(&mut self, piece: &str) {
        if self.text.write_all(piece.as_bytes()).is_err() {
            // Половину слова читать незачем.
            let _ = self.text.shutdown(Shutdown::Write);
        }
    }

    /// Ответ закончился, осталось договорить.
    pub fn finish(&mut self) {
        let _ = self.text.shutdown(Shutdown::Write);
    }

    pub fn speaking(&self) -> bool {
        !matches!(*lock(&self.sound), Sound::Over)
    }
}

/// `agos-shell say ТЕКСТ`: сказать и дождаться конца. `false`: озвучка выключена или её нет.
pub fn aloud(text: &str) -> bool {
    let Some(mut speech) = Speech::start() else { return false };
    speech.push(text);
    speech.finish();
    while speech.speaking() {
        std::thread::sleep(Duration::from_millis(50));
    }
    true
}

impl Drop for Speech {
    fn drop(&mut self) {
        let _ = self.text.shutdown(Shutdown::Both);
        if let Sound::Playing(mut child) = std::mem::replace(&mut *lock(&self.sound), Sound::Over) {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn lock(sound: &Mutex<Sound>) -> std::sync::MutexGuard<'_, Sound> {
    sound.lock().unwrap_or_else(|e| e.into_inner())
}

fn playing(sound: &mut Sound) -> bool {
    match sound {
        Sound::Playing(child) => matches!(child.try_wait(), Ok(None)),
        _ => false,
    }
}

fn play(mut from: BufReader<UnixStream>, player: &str, sound: &Mutex<Sound>) -> std::io::Result<()> {
    let mut rate = String::new();
    from.read_line(&mut rate)?;
    let rate = rate.trim();
    if rate.parse::<u32>().is_err() {
        return Ok(());
    }
    // Плеер нужен с первым звуком: открытый заранее, он занял бы карту на всё время раздумий.
    if from.fill_buf()?.is_empty() {
        return Ok(());
    }
    let mut pipe = {
        let mut sound = lock(sound);
        if matches!(*sound, Sound::Over) {
            return Ok(());
        }
        let mut child = Command::new("sh").args(["-c", player, "sh", rate]).stdin(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let pipe = child.stdin.take();
        *sound = Sound::Playing(child);
        pipe.ok_or(std::io::ErrorKind::BrokenPipe)?
    };
    std::io::copy(&mut from, &mut pipe).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::net::UnixListener;
    use std::path::PathBuf;
    use std::time::Instant;

    fn server(name: &str) -> (PathBuf, UnixListener) {
        let path = std::env::temp_dir().join(format!("agos-say-{}-{name}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let l = UnixListener::bind(&path).unwrap();
        (path, l)
    }

    fn wait(mut done: impl FnMut() -> bool) {
        let from = Instant::now();
        while !done() {
            assert!(from.elapsed() < Duration::from_secs(5));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn speaks_until_the_player_is_done() {
        let (path, l) = server("done");
        let mut s = Speech::open(&path, r#"[ "$1" = 22050 ] && cat > /dev/null && sleep 0.3"#).unwrap();
        let (mut c, _) = l.accept().unwrap();
        s.push("При");
        s.push("вет");
        s.finish();
        let mut said = String::new();
        c.read_to_string(&mut said).unwrap();
        assert_eq!(said, "Привет");
        c.write_all(b"22050\n1234").unwrap();
        drop(c);
        std::thread::sleep(Duration::from_millis(100));
        // Звук передан, но ещё играет.
        assert!(s.speaking());
        wait(|| !s.speaking());
    }

    #[test]
    fn drop_silences_at_once() {
        let (path, l) = server("drop");
        let s = Speech::open(&path, "exec sleep 60").unwrap();
        let (mut c, _) = l.accept().unwrap();
        c.write_all(b"22050\n1234").unwrap();
        wait(|| matches!(*lock(&s.sound), Sound::Playing(_)));
        let from = Instant::now();
        drop(s);
        assert!(from.elapsed() < Duration::from_secs(1));
        // Служба узнаёт об этом и перестаёт читать.
        assert_eq!(c.read(&mut [0; 8]).unwrap_or(0), 0);
    }

    #[test]
    fn no_voice_is_not_speaking() {
        let (path, l) = server("none");
        let s = Speech::open(&path, "exec sleep 60").unwrap();
        drop(l.accept().unwrap());
        wait(|| !s.speaking());
        assert!(Speech::open(Path::new("/нет"), "").is_none());
    }
}
