//! Распознавание речи. Без сети, без микрофона, под своим пользователем.

use agos_voice::wire::{self, Lang, Reply};
use agos_voice::{MODEL, STT_SOCKET, idle, peer, speech};
use std::ffi::{CStr, CString, c_char, c_float, c_int};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::time::Duration;
use std::{env, fs, io};

#[repr(C)]
struct Raw {
    _opaque: [u8; 0],
}

unsafe extern "C" {
    fn agos_whisper_open(path: *const c_char) -> *mut Raw;
    fn agos_whisper_close(ctx: *mut Raw);
    fn agos_whisper_run(
        ctx: *mut Raw,
        pcm: *const c_float,
        n: c_int,
        threads: c_int,
        audio_ctx: c_int,
        langs: *const *const c_char,
        n_langs: c_int,
        no_speech: *mut c_float,
    ) -> *mut c_char;
    fn agos_whisper_free_text(text: *mut c_char);
}

struct Model(NonNull<Raw>);

impl Model {
    fn open(path: &Path) -> Option<Model> {
        // Без этой проверки whisper.cpp сам напишет ошибку, но нам важно отличить «нет файла».
        if !path.is_file() {
            return None;
        }
        let path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
        // SAFETY: строка живёт до конца вызова, пустой указатель проверяется.
        NonNull::new(unsafe { agos_whisper_open(path.as_ptr()) }).map(Model)
    }

    fn run(&mut self, lang: Lang, pcm: &[i16]) -> Reply {
        let pcm: Vec<f32> = pcm.iter().map(|&s| f32::from(s) / 32768.0).collect();
        let langs: &[&CStr] = match lang {
            Lang::Ru => &[c"ru"],
            Lang::En => &[c"en"],
            Lang::Auto => &[c"ru", c"en"],
        };
        let langs: Vec<*const c_char> = langs.iter().map(|l| l.as_ptr()).collect();
        let threads = std::thread::available_parallelism().map_or(1, |n| n.get().min(4));
        let mut no_speech = 0.0;
        // SAFETY: длины соответствуют буферам, `&mut self` не даёт двух вызовов сразу.
        let raw = unsafe {
            agos_whisper_run(
                self.0.as_ptr(),
                pcm.as_ptr(),
                pcm.len() as c_int,
                threads as c_int,
                speech::window(pcm.len()) as c_int,
                langs.as_ptr(),
                langs.len() as c_int,
                &mut no_speech,
            )
        };
        if raw.is_null() {
            return Reply::Failed;
        }
        // SAFETY: прослойка вернула строку с нулём в конце, освобождаем её один раз.
        let text = unsafe {
            let t = CStr::from_ptr(raw).to_string_lossy().into_owned();
            agos_whisper_free_text(raw);
            t
        };
        speech::clean(&text, no_speech).map_or(Reply::Empty, Reply::Text)
    }
}

impl Drop for Model {
    fn drop(&mut self) {
        // SAFETY: указатель получен из agos_whisper_open и больше не используется.
        unsafe { agos_whisper_close(self.0.as_ptr()) }
    }
}

fn main() {
    if let Err(e) = run() {
        eprintln!("agos-stt: {e}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let mut socket = PathBuf::from(STT_SOCKET);
    let mut path = PathBuf::from(MODEL);
    let mut user = "agos-stt".to_string();
    let mut client = "agos".to_string();
    let mut args = env::args().skip(1);
    while let Some(a) = args.next() {
        let value = args.next().ok_or_else(|| io::Error::other(format!("после {a} нужно значение")))?;
        match a.as_str() {
            "--socket" => socket = value.into(),
            "--model" => path = value.into(),
            "--user" => user = value,
            "--client" => client = value,
            _ => return Err(io::Error::other(format!("неизвестный параметр {a}"))),
        }
    }

    let me = peer::me();
    let root = me.uid == 0;
    let find = |name: &str| peer::find(name).ok_or_else(|| io::Error::other(format!("нет пользователя {name}")));
    // Без root это запуск разработчика: клиентом может быть только он сам.
    let (user, client) = if root { (find(&user)?, find(&client)?) } else { (me, me) };
    if user.uid == 0 {
        return Err(io::Error::other("распознавание не работает от root"));
    }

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

    if !path.is_file() {
        eprintln!("agos-stt: модели нет: {}", path.display());
    }
    // Модель читается по первой просьбе и уходит из памяти после простоя (ADR 0045).
    let mut model = None;
    loop {
        if model.is_some() && idle::limit().is_some_and(|limit| !idle::asked(&listener, limit)) {
            model = None;
            continue;
        }
        let Ok((stream, _)) = listener.accept() else { continue };
        if peer::uid_of(&stream).ok() != Some(client.uid) {
            continue;
        }
        let _ = answer(stream, &mut model, &path);
    }
}

fn answer(mut stream: UnixStream, model: &mut Option<Model>, path: &Path) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let (lang, pcm) = wire::read_request(&mut stream)?;
    // Запись принята целиком, теперь можно читать модель. Пустая просьба только для этого:
    // `agos-voice` шлёт её, когда нажали клавишу, и модель готова к концу фразы.
    if model.is_none() {
        *model = Model::open(path);
    }
    let reply = match model.as_mut() {
        None => Reply::NoModel,
        // Короче 0,1 секунды whisper.cpp не принимает.
        Some(_) if pcm.len() < 1600 => Reply::Empty,
        Some(m) => m.run(lang, &pcm),
    };
    wire::send_reply(&mut stream, &reply)
}
