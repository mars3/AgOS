//! Чтение вслух. Без сети, без динамиков, под своим пользователем.

use agos_tts::serve::{Voice, serve};
use agos_tts::{ESPEAK, MODEL, SOCKET, peer};
use std::ffi::{CString, c_char, c_float, c_int, c_void};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::Duration;
use std::{env, fs, io};

const DONE: c_int = 1;

/// `piper_audio_chunk` из `piper.h` версии 1.9.2.
#[repr(C)]
struct Chunk {
    samples: *const c_float,
    num_samples: usize,
    sample_rate: c_int,
    is_last: bool,
    phonemes: *const u32,
    num_phonemes: usize,
    phoneme_ids: *const c_int,
    num_phoneme_ids: usize,
    alignments: *const c_int,
    num_alignments: usize,
}

unsafe extern "C" {
    fn piper_create(model: *const c_char, config: *const c_char, espeak: *const c_char) -> *mut c_void;
    fn piper_free(synth: *mut c_void);
    fn piper_synthesize_start(synth: *mut c_void, text: *const c_char, options: *const c_void) -> c_int;
    fn piper_synthesize_next(synth: *mut c_void, chunk: *mut Chunk) -> c_int;
}

struct Piper {
    synth: NonNull<c_void>,
    rate: u32,
}

// SAFETY: указателем владеет только эта структура, потоки пользуются ей по очереди через Mutex.
unsafe impl Send for Piper {}

impl Piper {
    fn open(model: &Path, espeak: &Path) -> Option<Piper> {
        let config = model.with_extension("onnx.json");
        // piper_create бросает исключение C++, если файла нет.
        if !model.is_file() || !espeak.join("phontab").is_file() {
            return None;
        }
        let rate = rate(&fs::read_to_string(&config).ok()?)?;
        let c = |p: &Path| CString::new(p.as_os_str().as_encoded_bytes()).ok();
        let (model, config, espeak) = (c(model)?, c(&config)?, c(espeak)?);
        // SAFETY: строки живут до конца вызова, пустой указатель проверяется.
        let synth = NonNull::new(unsafe { piper_create(model.as_ptr(), config.as_ptr(), espeak.as_ptr()) })?;
        Some(Piper { synth, rate })
    }
}

/// `"sample_rate": 22050` из настроек голоса.
fn rate(config: &str) -> Option<u32> {
    let after = config.split_once("\"sample_rate\"")?.1.trim_start_matches([':', ' ', '\n']);
    after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

impl Voice for Piper {
    fn rate(&self) -> u32 {
        self.rate
    }

    fn say(&mut self, text: &str, out: &mut dyn FnMut(&[f32]) -> bool) {
        let Ok(text) = CString::new(text) else { return };
        // SAFETY: синтезатор жив, `&mut self` не даёт двух вызовов сразу. Звук читается до следующего вызова.
        unsafe {
            if piper_synthesize_start(self.synth.as_ptr(), text.as_ptr(), std::ptr::null()) != 0 {
                return;
            }
            loop {
                let mut chunk: Chunk = std::mem::zeroed();
                let status = piper_synthesize_next(self.synth.as_ptr(), &mut chunk);
                if status < 0 {
                    return;
                }
                let pcm = if chunk.samples.is_null() { &[] } else { std::slice::from_raw_parts(chunk.samples, chunk.num_samples) };
                if !out(pcm) || status == DONE {
                    return;
                }
            }
        }
    }
}

impl Drop for Piper {
    fn drop(&mut self) {
        // SAFETY: указатель получен из piper_create и больше не используется.
        unsafe { piper_free(self.synth.as_ptr()) }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("agos-tts: {e}");
        std::process::exit(1);
    }
}

/// Секунды простоя из `/run/agos/tier`, их пишет `agos-hwprobe`. Ноль: не выгружать.
fn idle() -> Option<Duration> {
    let text = fs::read_to_string("/run/agos/tier").unwrap_or_default();
    let seconds = text.lines().find_map(|l| l.strip_prefix("idle=")?.parse().ok()).unwrap_or(300);
    (seconds > 0).then(|| Duration::from_secs(seconds))
}

fn run() -> io::Result<()> {
    let (mut socket, mut model, mut espeak) = (PathBuf::from(SOCKET), PathBuf::from(MODEL), PathBuf::from(ESPEAK));
    let mut args = env::args().skip(1);
    while let Some(a) = args.next() {
        let value = args.next().ok_or_else(|| io::Error::other(format!("после {a} нужно значение")))?;
        match a.as_str() {
            "--socket" => socket = value.into(),
            "--model" => model = value.into(),
            "--espeak" => espeak = value.into(),
            _ => return Err(io::Error::other(format!("неизвестный параметр {a}"))),
        }
    }
    let me = peer::me();
    let root = me.uid == 0;
    let find = |name: &str| peer::find(name).ok_or_else(|| io::Error::other(format!("нет пользователя {name}")));
    let (user, client) = if root { (find("agos-tts")?, find("agos")?) } else { (me, me) };

    let _ = fs::remove_file(&socket);
    let listener = UnixListener::bind(&socket)?;
    if root {
        std::os::unix::fs::chown(&socket, Some(user.uid), Some(client.gid))?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o660))?;
        peer::leave_network()?;
        peer::become_user(user)?;
    } else {
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600))?;
    }
    if !model.is_file() {
        eprintln!("agos-tts: голоса нет: {}", model.display());
    }
    // Голос читается по первой просьбе и уходит из памяти после простоя (ADR 0045).
    serve(listener, client.uid, move || Piper::open(&model, &espeak), idle())
}
