//! Обе программы целиком, через настоящие сокеты. Вместо микрофона — готовая запись.

use agos_voice::wire::{self, Lang, Reply};
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};
use std::{env, fs, thread};

/// Каталог и программы, которые исчезают вместе с тестом.
struct Bench {
    dir: PathBuf,
    children: Vec<Child>,
}

impl Bench {
    fn new() -> Bench {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = env::temp_dir().join(format!("agos-voice-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        Bench { dir, children: Vec::new() }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn spawn(&mut self, command: &mut Command, socket: &Path) {
        self.children.push(command.spawn().unwrap());
        until(|| UnixStream::connect(socket).is_ok());
    }

    /// `agos-voice`, который «слышит» результат команды `mic`.
    fn voice(&mut self, mic: &str) -> Shell {
        let socket = self.path("voice.sock");
        let mut c = Command::new(env!("CARGO_BIN_EXE_agos-voice"));
        c.env("XDG_RUNTIME_DIR", &self.dir);
        c.arg("--socket").arg(&socket).arg("--stt").arg(self.path("stt.sock")).args(["--mic", mic]);
        self.spawn(&mut c, &socket);
        Shell::connect(&socket)
    }

    fn stt(&mut self, model: &Path) {
        let socket = self.path("stt.sock");
        let mut c = Command::new(env!("CARGO_BIN_EXE_agos-stt"));
        c.arg("--socket").arg(&socket).arg("--model").arg(model);
        // Под root проверяется и отказ от прав; без него программа эти параметры не использует.
        c.args(["--user", "nobody", "--client", "root"]);
        self.spawn(&mut c, &socket);
    }

    /// Распознаватель, который отвечает заранее известным.
    fn fake_stt(&self, reply: Reply) -> thread::JoinHandle<(Lang, usize)> {
        let listener = UnixListener::bind(self.path("stt.sock")).unwrap();
        thread::spawn(move || {
            // Первой приходит пустая просьба: прочитать модель заранее.
            let (mut s, lang, pcm) = loop {
                let (mut s, _) = listener.accept().unwrap();
                let (lang, pcm) = wire::read_request(&mut s).unwrap();
                if !pcm.is_empty() {
                    break (s, lang, pcm);
                }
                wire::send_reply(&mut s, &Reply::Empty).unwrap();
            };
            wire::send_reply(&mut s, &reply).unwrap();
            (lang, pcm.len())
        })
    }

    fn sound(&self, seconds: f32) -> String {
        let n = (16_000.0 * seconds) as usize;
        let bytes: Vec<u8> = (0..n).flat_map(|i| (if i / 40 % 2 == 0 { 3000i16 } else { -3000 }).to_le_bytes()).collect();
        let path = self.path("sound.raw");
        fs::write(&path, bytes).unwrap();
        format!("cat {}", path.display())
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        for c in &mut self.children {
            let _ = c.kill();
            let _ = c.wait();
        }
        let _ = fs::remove_dir_all(&self.dir);
    }
}

struct Shell {
    lines: BufReader<UnixStream>,
}

impl Shell {
    fn connect(socket: &Path) -> Shell {
        let s = UnixStream::connect(socket).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        Shell { lines: BufReader::new(s) }
    }

    fn say(&mut self, line: &str) {
        writeln!(self.lines.get_mut(), "{line}").unwrap();
    }

    fn hear(&mut self) -> String {
        let mut line = String::new();
        self.lines.read_line(&mut line).unwrap();
        line.trim_end().to_string()
    }

    fn dictate(&mut self, start: &str) -> String {
        self.say(start);
        assert_eq!(self.hear(), "listening");
        thread::sleep(Duration::from_millis(200));
        self.say("stop");
        self.hear()
    }
}

fn until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(20);
    while !ready() {
        assert!(Instant::now() < end, "не дождались");
        thread::sleep(Duration::from_millis(20));
    }
}

fn alive(pid: &str) -> bool {
    // Завершённый, но не собранный процесс тоже считается остановленным.
    fs::read_to_string(format!("/proc/{}/stat", pid.trim())).is_ok_and(|s| !s.contains(") Z "))
}

/// «Микрофон», который пишет свой pid и сам не заканчивается.
fn endless(bench: &Bench) -> (String, PathBuf) {
    let (script, pid) = (bench.path("mic.sh"), bench.path("mic.pid"));
    fs::write(&script, format!("echo $$ > {}\nexec sleep 1000\n", pid.display())).unwrap();
    (format!("sh {}", script.display()), pid)
}

fn read_pid(path: &Path) -> String {
    until(|| fs::read_to_string(path).is_ok_and(|s| s.ends_with('\n')));
    fs::read_to_string(path).unwrap()
}

#[test]
fn speech_becomes_one_line_of_text() {
    let mut b = Bench::new();
    let stt = b.fake_stt(Reply::Text("Сделай\nзвук тише.".into()));
    let mic = b.sound(1.0);
    let mut shell = b.voice(&mic);
    assert_eq!(shell.dictate("start en"), "text Сделай звук тише.");
    assert_eq!(stt.join().unwrap(), (Lang::En, 16_000));
}

#[test]
fn phrase_ends_without_a_key() {
    let mut b = Bench::new();
    let stt = b.fake_stt(Reply::Text("Открой браузер.".into()));
    // Секунда звука, потом тишина без конца.
    let sound = b.sound(1.0);
    let script = b.path("mic.sh");
    fs::write(&script, format!("head -c 32000 /dev/zero; {sound}; exec cat /dev/zero\n")).unwrap();
    let mut shell = b.voice(&format!("sh {}", script.display()));
    shell.say("start ru free");
    assert_eq!([shell.hear(), shell.hear(), shell.hear()], ["listening", "heard", "text Открой браузер."]);
    assert_eq!(stt.join().unwrap().0, Lang::Ru);
}

#[test]
fn nobody_speaks() {
    let mut b = Bench::new();
    let mut shell = b.voice("cat /dev/zero");
    shell.say("start ru free");
    assert_eq!([shell.hear(), shell.hear()], ["listening", "empty"]);
}

#[test]
fn silence_never_reaches_the_model() {
    let mut b = Bench::new();
    // Распознавателя нет: обращение к нему дало бы «no-service».
    let mut shell = b.voice("head -c 32000 /dev/zero");
    assert_eq!(shell.dictate("start"), "empty");
}

#[test]
fn trouble_is_named_and_the_service_survives() {
    let mut b = Bench::new();
    let mic = b.sound(1.0);
    let mut shell = b.voice(&mic);
    assert_eq!(shell.dictate("start"), "error no-service");
    shell.say("start xx");
    assert_eq!(shell.hear(), "error protocol");
    shell.say("rm -rf");
    assert_eq!(shell.hear(), "error protocol");
    shell.say("stop");
    assert_eq!(shell.dictate("start ru"), "error no-service");
}

#[test]
fn missing_microphone() {
    let mut b = Bench::new();
    let mut shell = b.voice("/нет/такой/программы");
    shell.say("start");
    assert_eq!(shell.hear(), "error no-mic");

    let mut b = Bench::new();
    // Так ведёт себя arecord, когда звуковой карты нет.
    let mut shell = b.voice("false");
    assert_eq!(shell.dictate("start"), "error no-mic");
}

#[test]
fn cancel_and_lost_shell_close_the_microphone() {
    let mut b = Bench::new();
    let (mic, pid_file) = endless(&b);
    let mut shell = b.voice(&mic);
    shell.say("start");
    assert_eq!(shell.hear(), "listening");
    let pid = read_pid(&pid_file);
    assert!(alive(&pid));

    let mut second = Shell::connect(&b.path("voice.sock"));
    second.say("start");
    assert_eq!(second.hear(), "error busy");

    shell.say("cancel");
    assert_eq!(shell.hear(), "cancelled");
    assert!(!alive(&pid));

    fs::remove_file(&pid_file).unwrap();
    shell.say("start");
    assert_eq!(shell.hear(), "listening");
    let pid = read_pid(&pid_file);
    drop(shell);
    until(|| !alive(&pid));
}

#[test]
fn recogniser_without_a_model_says_so() {
    let mut b = Bench::new();
    b.stt(Path::new("/нет/модели"));
    let mic = b.sound(1.0);
    let mut shell = b.voice(&mic);
    assert_eq!(shell.dictate("start"), "error no-model");

    // Мусор вместо модели не роняет службу.
    let mut b = Bench::new();
    let junk = b.path("junk.bin");
    fs::write(&junk, [7; 4096]).unwrap();
    b.stt(&junk);
    let mic = b.sound(1.0);
    let mut shell = b.voice(&mic);
    assert_eq!(shell.dictate("start"), "error no-model");
}

#[test]
fn recogniser_survives_a_bad_client() {
    let mut b = Bench::new();
    b.stt(Path::new("/нет/модели"));
    let mut s = UnixStream::connect(b.path("stt.sock")).unwrap();
    s.write_all(b"ru\xff\xff\xff\xff").unwrap();
    // Служба закрывает соединение без ответа.
    assert_eq!(s.read(&mut [0; 1]).unwrap_or(0), 0);
    let mut s = UnixStream::connect(b.path("stt.sock")).unwrap();
    wire::send_request(&mut s, Lang::Ru, &[0; 1600]).unwrap();
    assert_eq!(wire::read_reply(&mut s).unwrap(), Reply::NoModel);
}

/// Имеет смысл только под root: в CI тесты идут именно так.
#[test]
fn recogniser_gives_up_root_and_network() {
    let mut b = Bench::new();
    b.stt(Path::new("/нет/модели"));
    let pid = b.children[0].id();
    let status = fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let field = |name: &str| status.lines().find(|l| l.starts_with(name)).unwrap().split_whitespace().nth(1).unwrap();
    if fs::read_to_string("/proc/self/status").unwrap().contains("Uid:\t0\t") {
        assert_ne!(field("Uid:"), "0");
        assert_ne!(field("Gid:"), "0");
        assert_eq!(field("CapEff:"), "0000000000000000");
        assert_eq!(field("NoNewPrivs:"), "1");
        let net = |p: &str| fs::read_link(format!("/proc/{p}/ns/net")).unwrap();
        assert_ne!(net(&pid.to_string()), net("self"));
    }
}

/// Настоящая модель. `AGOS_TEST_MODEL` — файл модели, `AGOS_TEST_SPEECH` — каталог,
/// где рядом лежат `имя.raw` (16 кГц, моно, s16le) и `имя.txt` с ожидаемыми словами.
#[test]
#[ignore = "нужны модель и записи"]
fn real_model_hears_the_words() {
    let model = PathBuf::from(env::var("AGOS_TEST_MODEL").unwrap());
    let dir = env::var("AGOS_TEST_SPEECH").unwrap();
    let mut b = Bench::new();
    b.stt(&model);
    let words = |s: &str| {
        let keep = |c: char| if c.is_alphanumeric() { c } else { ' ' };
        s.to_lowercase().chars().map(keep).collect::<String>().split_whitespace().map(String::from).collect::<Vec<_>>()
    };
    let mut files: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    files.retain(|p| p.extension().is_some_and(|e| e == "raw"));
    files.sort();
    assert!(!files.is_empty());
    let mut wrong = 0;
    for file in &files {
        let expected = fs::read_to_string(file.with_extension("txt")).unwrap();
        let lang = if file.file_stem().unwrap().to_string_lossy().starts_with("en") { Lang::En } else { Lang::Ru };
        let pcm = wire::samples(&fs::read(file).unwrap());
        let began = Instant::now();
        let mut s = UnixStream::connect(b.path("stt.sock")).unwrap();
        wire::send_request(&mut s, lang, &pcm).unwrap();
        let reply = wire::read_reply(&mut s).unwrap();
        println!("{:.1} с  {reply:?}", began.elapsed().as_secs_f32());
        let ok = matches!(&reply, Reply::Text(t) if words(t) == words(&expected));
        if !ok {
            wrong += 1;
            println!("       ждали: {}", expected.trim());
        }
    }
    let allowed: usize = env::var("AGOS_TEST_WRONG").map_or(0, |v| v.parse().unwrap());
    assert!(wrong <= allowed, "ошибок {wrong}, допустимо {allowed}");
}
