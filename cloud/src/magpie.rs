//! Работа с magpie: команды для ключей и сам шлюз.
//!
//! Шлюз занимает около 110 МБ, поэтому запускается, только когда есть хоть один агент.

use std::ffi::OsStr;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, Instant};
use std::{fs, thread};

pub const GATEWAY: &str = "127.0.0.1:3425";
/// Здесь слушает `egress`.
pub const PROXY: &str = "127.0.0.1:3128";

pub struct Magpie {
    pub program: PathBuf,
    pub dir: PathBuf,
    gateway: Mutex<Option<Gateway>>,
}

/// PDEATHSIG срабатывает на смерть потока, а не процесса. Поэтому шлюз запускает отдельный поток
/// и живёт, пока жив шлюз: иначе magpie погибал бы вместе с первым же ответом.
struct Gateway {
    child: Child,
    _keep: Sender<()>,
}

/// Почему ключ не подключился.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum No {
    Key,
    Network,
    Other,
}

impl No {
    pub fn words(self) -> &'static str {
        match self {
            No::Key => "Сервис не принял ключ. Проверьте, что он скопирован целиком и ещё действует",
            No::Network => "Сервис не отвечает. Проверьте подключение к интернету",
            No::Other => "Сервис ответил, но список моделей не отдал",
        }
    }
}

/// Модели из вывода `magpie provider models`: строки вида `подключение/модель`.
fn models(said: &str, link: &str) -> Result<Vec<String>, No> {
    let start = format!("{link}/");
    let all: Vec<String> = said.lines().map(str::trim).filter(|l| l.starts_with(&start) && !l.contains(' ')).map(Into::into).collect();
    if !all.is_empty() && !said.contains("no model list") {
        return Ok(all);
    }
    let said = said.to_lowercase();
    let any = |words: &[&str]| words.iter().any(|w| said.contains(w));
    Err(if any(&["401", "403 ", "403:", "unauthorized", "api key", "api_key", "invalid key"]) && !any(&["proxyconnect"]) {
        No::Key
    } else if any(&["dial tcp", "proxyconnect", "timeout", "no such host", "bad gateway", "unreachable", "eof"]) {
        No::Network
    } else {
        No::Other
    })
}

/// Есть ли подключение в файле magpie. Имена удалённых он хранит отдельно, ключей там нет.
fn keeps(file: &str, link: &str) -> bool {
    let all: serde_json::Value = serde_json::from_str(file).unwrap_or_default();
    all["providers"].as_array().is_some_and(|l| l.iter().any(|p| p["id"] == link))
}

fn start(mut command: Command) -> io::Result<Gateway> {
    let (keep, gone) = channel();
    let (tell, told) = channel();
    thread::spawn(move || {
        let _ = tell.send(command.spawn());
        let _ = gone.recv();
    });
    let child = told.recv().map_err(io::Error::other)??;
    Ok(Gateway { child, _keep: keep })
}

impl Magpie {
    pub fn new(program: PathBuf, dir: PathBuf) -> Magpie {
        Magpie { program, dir, gateway: Mutex::new(None) }
    }

    fn command(&self) -> Command {
        let mut c = Command::new(&self.program);
        c.env_clear().env("HOME", &self.dir).env("PATH", "/usr/bin:/bin").current_dir(&self.dir);
        for (name, sub) in [("XDG_CONFIG_HOME", "config"), ("XDG_CACHE_HOME", "cache"), ("XDG_DATA_HOME", "data"), ("XDG_STATE_HOME", "state")] {
            c.env(name, self.dir.join(sub));
        }
        // Чужих входов на этом компьютере magpie не ищет и о себе никому не сообщает.
        for name in ["DO_NOT_TRACK", "MAGPIE_NO_STATS", "MAGPIE_NO_ACCOUNTS", "MAGPIE_NO_KEYCHAIN"] {
            c.env(name, "1");
        }
        c.env("MAGPIE_ADDR", GATEWAY).env("HTTPS_PROXY", format!("http://{PROXY}")).env("HTTP_PROXY", format!("http://{PROXY}")).env("NO_PROXY", "127.0.0.1");
        // SAFETY: один системный вызов без памяти. Служба ушла: magpie с ключами не остаётся.
        unsafe {
            c.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                Ok(())
            });
        }
        c
    }

    /// Ключ идёт через ввод, а не аргументом: аргументы видят все процессы.
    fn run<S: AsRef<OsStr>>(&self, args: &[S], input: &str) -> io::Result<(bool, String)> {
        let mut child = self.command().args(args).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let mut stdin = child.stdin.take().expect("ввод открыт");
        let _ = writeln!(stdin, "{input}");
        drop(stdin);
        let out = child.wait_with_output()?;
        Ok((out.status.success(), format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr))))
    }

    /// Подключает сервис: известный по имени заготовки, другой по адресу.
    pub fn connect(&self, link: &str, url: Option<&str>, key: &str) -> io::Result<Result<Vec<String>, No>> {
        let (ok, said) = match url {
            None => self.run(&["provider", "add", link, "-"], key)?,
            Some(url) => self.run(&["provider", "add", link, &format!("url={url}")], "")?,
        };
        if !ok {
            eprintln!("agos-cloud: magpie не добавил {link}: {}", said.lines().last().unwrap_or("").replace(key, "…"));
            return Ok(Err(No::Other));
        }
        if url.is_some() && !self.run(&["provider", "key", link, "-"], key)?.0 {
            return Ok(Err(No::Other));
        }
        self.models(link)
    }

    pub fn models(&self, link: &str) -> io::Result<Result<Vec<String>, No>> {
        let (_, said) = self.run(&["provider", "models", link], "")?;
        Ok(models(&said, link))
    }

    /// Забывает ключ. magpie оставляет прошлую версию файла рядом, поэтому стираем и её.
    pub fn forget(&self, link: &str) -> io::Result<()> {
        let (_, said) = self.run(&["provider", "rm", link], "")?;
        let dir = self.dir.join("config/magpie");
        let _ = fs::remove_file(dir.join("providers.json.bak"));
        if keeps(&fs::read_to_string(dir.join("providers.json")).unwrap_or_default(), link) {
            return Err(io::Error::other(format!("magpie не удалил {link}: {}", said.trim())));
        }
        Ok(())
    }

    pub fn dial(&self) -> io::Result<TcpStream> {
        let at: SocketAddr = GATEWAY.parse().expect("адрес верен");
        if let Ok(s) = TcpStream::connect_timeout(&at, Duration::from_secs(1)) {
            return Ok(s);
        }
        let mut child = self.gateway.lock().unwrap_or_else(|e| e.into_inner());
        if !child.as_mut().is_some_and(|g| matches!(g.child.try_wait(), Ok(None))) {
            let mut serve = self.command();
            serve.arg("serve").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            *child = Some(start(serve)?);
        }
        let until = Instant::now() + Duration::from_secs(20);
        loop {
            match TcpStream::connect_timeout(&at, Duration::from_secs(1)) {
                Err(_) if Instant::now() < until => thread::sleep(Duration::from_millis(100)),
                r => return r,
            }
        }
    }

    pub fn stop(&self) {
        if let Some(Gateway { child: mut c, .. }) = self.gateway.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

/// Дочитать и выбросить: чтобы закрытие сокета не оборвало ответ с причиной.
pub fn drain(from: &mut impl Read) {
    let _ = io::copy(&mut from.take(1 << 20), &mut io::sink());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_list_of_models() {
        let said = "✓ 2 models from api.example.com · same as last time\n  my  my  custom\n  chat       https://api.example.com/v1\n  models     2 exposed of 2\n             my/m-one\n             my/meta/llama:free\n";
        assert_eq!(models(said, "my"), Ok(vec!["my/m-one".into(), "my/meta/llama:free".into()]));
    }

    #[test]
    fn gateway_outlives_the_thread_that_asked() {
        let m = Magpie::new("/bin/sleep".into(), "/tmp".into());
        let mut g = thread::scope(|s| {
            s.spawn(|| {
                let mut c = m.command();
                c.arg("30");
                start(c).unwrap()
            })
            .join()
            .unwrap()
        });
        thread::sleep(Duration::from_millis(300));
        assert!(matches!(g.child.try_wait(), Ok(None)));
        g.child.kill().unwrap();
        g.child.wait().unwrap();
    }

    #[test]
    fn removed_is_not_kept() {
        assert!(keeps(r#"{"providers":[{"id":"my","key":"k"}]}"#, "my"));
        assert!(!keeps(r#"{"providers":[],"deleted":[{"id": "my"}]}"#, "my"));
        assert!(!keeps("", "my"));
    }

    #[test]
    fn tells_a_bad_key_from_no_internet() {
        // Старые имена моделей magpie знает и без ответа сервиса. Подключением это не считается.
        let known = "\n   deepseek/deepseek-flash\n";
        assert_eq!(models(&format!("! no model list: HTTP 401: Incorrect API key{known}"), "deepseek"), Err(No::Key));
        assert_eq!(models(&format!("! no model list: Get \"https://api.deepseek.com/v1/models\": proxyconnect tcp: dial tcp 127.0.0.1:3128{known}"), "deepseek"), Err(No::Network));
        assert_eq!(models("! no model list: HTTP 500", "deepseek"), Err(No::Other));
    }
}
