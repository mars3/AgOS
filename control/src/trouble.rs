//! Разбор сбоев (ADR 0042): что случилось с Wi‑Fi, браузером или программой, по записям системы.
//!
//! Известную причину называет этот код, а не модель: она бывает маленькой и додумывает. Модель нужна
//! там, где записи есть, а причины в списке нет. Всё работает без интернета.
//! Слова в записях чужие (имена сетей, сайты), поэтому человеку и модели они идут только как сведения.

use crate::crash::{self, Crash};
use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, chown};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

/// Предложение для экрана. Файла нет: предлагать нечего.
pub const OFFER: &str = "/run/agos/trouble.json";
/// Дальше конца записей не смотрим.
const TAIL: u64 = 128 << 10;
const LINES: usize = 14;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// Сейчас работает или сбоев не видно.
    #[default]
    Well,
    /// Человек сам выключил.
    Off,
    /// Сломалось.
    Bad,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Report {
    pub how: How,
    /// Что с этим сейчас, одной фразой.
    pub state: String,
    /// Известная причина. Пусто: в списке такой нет.
    pub cause: String,
    pub advice: String,
    /// Что можно починить через `system.repair`: `wifi`, `browser` или пусто.
    pub fix: String,
    pub lines: Vec<String>,
}

/// Готовое предложение: экран показывает его сам, без модели.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub title: String,
    pub text: String,
    /// Просьбы своему ИИ для кнопок «Разобрать» и «Починить». Второй может не быть.
    pub ask: String,
    pub fix: String,
}

struct Known {
    /// Все слова одной группы должны стоять в одной строке.
    signs: &'static [&'static [&'static str]],
    cause: &'static str,
    advice: &'static str,
    fix: bool,
}

const OFF_AND_ON: &str = "Выключите компьютер полностью, не перезагрузкой, отсоедините зарядку на полминуты и включите";

const WIFI: &[Known] = &[
    Known { signs: &[&["0xffffffff"], &["device gone"], &["device inaccessible"]], cause: "Модуль Wi‑Fi перестал отвечать компьютеру", advice: OFF_AND_ON, fix: true },
    Known { signs: &[&["microcode sw error"], &["failed to start rt ucode"], &["failed to run init ucode"], &["timeout waiting for fw"], &["firmware", "crash"]], cause: "Внутри модуля Wi‑Fi сбилась его программа", advice: "Модуль можно запустить заново. Не поможет: выключите компьютер полностью и включите", fix: true },
    // Intel перебирает версии прошивки, и «Direct firmware load failed» у него обычное дело.
    Known { signs: &[&["no suitable firmware"], &["rtw", "firmware", "fail"], &["ath1", "firmware", "fail"], &["mt76", "firmware", "fail"], &["brcmf", "firmware", "fail"]], cause: "В системе нет прошивки для этого модуля Wi‑Fi", advice: "Нужна сборка AgOS с этой прошивкой. Пока интернет можно взять с телефона по USB", fix: false },
];

const NETWORK: &[Known] = &[
    Known { signs: &[&["no-secrets"], &["secrets were required"], &["4-way handshake failed"], &["wrong_key"]], cause: "Сеть не приняла пароль", advice: "Подключитесь к ней заново и введите пароль", fix: false },
    Known { signs: &[&["ssid-not-found"]], cause: "Сеть не видна: роутер выключен или далеко", advice: "Проверьте роутер или подойдите ближе", fix: false },
    Known { signs: &[&["ip-config-unavailable"], &["dhcp", "timed out"], &["dhcp", "timeout"]], cause: "Роутер не выдал адрес", advice: "Перезапустите роутер, потом Wi‑Fi", fix: true },
];

const DRIVER: &[Known] = &[Known {
    signs: &[&["nouveau", "fifo"], &["nouveau", "timeout"], &["nouveau", "trap"], &["nvrm: xid"], &["gpu hang"], &["amdgpu", "timeout"], &["*error*", "drm"]],
    cause: "Сбился драйвер видеокарты",
    advice: "Браузер можно открыть без видеокарты: видео пойдёт медленнее, зато без сбоев",
    fix: true,
}];

const SYSTEM: &[Known] = &[
    Known { signs: &[&["out of memory"], &["oom-kill"]], cause: "Кончилась оперативная память, и система закрыла программу", advice: "Закройте лишние программы и вкладки", fix: false },
    Known { signs: &[&["i/o error"], &["medium error"], &["uncorrectable"]], cause: "Диск или флешка читаются с ошибками", advice: "Сохраните важное на другой диск и смените флешку", fix: false },
    Known { signs: &[&["temperature above threshold"], &["critical temperature"]], cause: "Компьютер перегревался", advice: "Освободите решётки вентиляторов и дайте ему остыть", fix: false },
];

fn known<'a>(all: &'a [Known], lines: &[String]) -> Option<&'a Known> {
    let low: Vec<String> = lines.iter().map(|l| l.to_lowercase()).collect();
    all.iter().find(|k| k.signs.iter().any(|sign| low.iter().any(|l| sign.iter().all(|w| l.contains(w)))))
}

impl Report {
    fn new(how: How, state: impl Into<String>) -> Report {
        Report { how, state: state.into(), ..Report::default() }
    }

    fn because(mut self, cause: impl Into<String>, advice: &str, fix: &str) -> Report {
        (self.cause, self.advice, self.fix) = (cause.into(), advice.into(), fix.into());
        self
    }

    fn told(self, k: &Known, fix: &str) -> Report {
        self.because(k.cause, k.advice, if k.fix { fix } else { "" })
    }

    fn with(mut self, lines: &[String]) -> Report {
        self.lines = lines[lines.len().saturating_sub(LINES)..].iter().map(|l| plain(l)).collect();
        self
    }

    /// Ответ человеку без строк журнала.
    pub fn text(&self) -> String {
        let mut out = format!("{}.", self.state);
        if !self.cause.is_empty() {
            out += &format!("\nПричина: {}.", low(&self.cause));
        }
        if !self.advice.is_empty() {
            out += &format!("\nЧто сделать: {}.", low(&self.advice));
        }
        out
    }
}

fn low(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_lowercase().chain(c).collect())
}

/// Без адресов сайтов и номеров устройств: разбор может попасть в память разговора.
fn plain(line: &str) -> String {
    let word = |w: &str| {
        let bare = w.trim_matches(|c: char| !c.is_ascii_alphanumeric());
        let mac = bare.len() == 17 && bare.split(':').count() == 6;
        if mac {
            "(номер устройства)".to_string()
        } else if w.contains("://") {
            "(адрес)".to_string()
        } else {
            w.to_string()
        }
    };
    let line = crash::plain(line).split_whitespace().map(word).collect::<Vec<_>>().join(" ");
    // Имя сети выбирает её хозяин.
    match line.split_once("ssid='").or_else(|| line.split_once("access point '")) {
        Some((before, after)) => format!("{before}(сеть){}", after.split_once('\'').map_or("", |(_, rest)| rest)),
        None => line,
    }
}

/// Где лежат записи. В тестах корень свой.
pub struct Logs {
    pub root: PathBuf,
    pub home: PathBuf,
    /// Хозяин домашней папки: чужой файл, подложенный ссылкой, не читаем.
    pub human: Option<u32>,
    /// Сообщения ядра. `None`: спросить у ядра.
    pub kernel: Option<String>,
}

impl Default for Logs {
    fn default() -> Logs {
        Logs { root: "/".into(), home: "/home/agos".into(), human: None, kernel: None }
    }
}

impl Logs {
    pub fn read(&self, about: &str) -> Report {
        match about {
            "wifi" => self.wifi(),
            "browser" => self.browser(),
            "system" => self.system(),
            name => self.program(name),
        }
    }

    fn word(&self, path: &Path) -> String {
        fs::read_to_string(path).unwrap_or_default().trim().to_string()
    }

    fn tail(&self, path: &Path, owner: Option<u32>) -> Vec<String> {
        let read = || -> std::io::Result<Vec<u8>> {
            let mut f = OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK).open(path)?;
            let m = f.metadata()?;
            if !m.is_file() || owner.is_some_and(|u| u != m.uid()) {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            }
            f.seek(SeekFrom::Start(m.len().saturating_sub(TAIL)))?;
            let mut out = vec![];
            f.take(TAIL).read_to_end(&mut out)?;
            Ok(out)
        };
        String::from_utf8_lossy(&read().unwrap_or_default()).lines().map(str::to_string).collect()
    }

    fn kernel(&self) -> Vec<String> {
        self.said_by_kernel().unwrap_or_default()
    }

    /// `None`: прочитать не вышло. Это не то же, что «ошибок нет».
    fn said_by_kernel(&self) -> Option<Vec<String>> {
        let text = self.kernel.clone().or_else(|| {
            let out = Command::new("/bin/dmesg").env_clear().output().ok()?;
            (out.status.success() && !out.stdout.is_empty()).then(|| String::from_utf8_lossy(&out.stdout).into_owned())
        })?;
        Some(text.lines().map(str::to_string).collect())
    }

    /// Общий журнал после последнего включения.
    fn messages(&self) -> Vec<String> {
        let all = self.tail(&self.root.join("var/log/messages"), None);
        let from = all.iter().rposition(|l| l.contains("syslogd started")).unwrap_or(0);
        all[from..].to_vec()
    }

    fn list(&self, dir: &str) -> Vec<PathBuf> {
        let mut all: Vec<PathBuf> = fs::read_dir(self.root.join(dir)).into_iter().flatten().flatten().map(|e| e.path()).collect();
        all.sort();
        all
    }

    /// Подключён ли сейчас Wi‑Fi. `None`: модуля в системе нет.
    pub fn connected(&self) -> Option<bool> {
        let cards: Vec<PathBuf> = self.list("sys/class/net").into_iter().filter(|p| p.join("wireless").exists() || p.join("phy80211").exists()).collect();
        (!cards.is_empty()).then(|| cards.iter().any(|c| self.word(&c.join("operstate")) == "up"))
    }

    fn laptop(&self) -> bool {
        self.list("sys/class/power_supply").iter().any(|p| self.word(&p.join("type")) == "Battery" && self.word(&p.join("scope")) != "Device")
    }

    fn wifi(&self) -> Report {
        let told = self.word(&self.root.join("run/agos/wifi"));
        let (word, _) = told.split_once(' ').unwrap_or((&told, ""));
        let mut switched = (false, false);
        for kill in self.list("sys/class/rfkill").iter().filter(|k| self.word(&k.join("type")) == "wlan") {
            switched.0 |= self.word(&kill.join("soft")) == "1";
            switched.1 |= self.word(&kill.join("hard")) == "1";
        }
        let mut lines: Vec<String> = self.tail(&self.root.join("var/log/agos-wifi.log"), None);
        lines.drain(..lines.len().saturating_sub(60));
        let about = |l: &&String| { let l = l.to_lowercase(); ["iwl", "wlan", "wlp", "80211", "rtw", "rtl8", "ath9k", "ath10k", "ath11k", "mt76", "brcm", "wifi", "wi-fi"].iter().any(|w| l.contains(w)) };
        let kernel: Vec<String> = self.kernel().iter().filter(about).cloned().collect();
        let network: Vec<String> = self.messages().iter().filter(|l| l.contains("NetworkManager") || l.contains("wpa_supplicant")).filter(about).cloned().collect();
        let modules = self.list("sys/bus/pci/devices").iter().any(|d| self.word(&d.join("class")).starts_with("0x0280"));
        let connected = self.connected();
        // Журнал службы переживает перезагрузку, поэтому причину ищем только в сообщениях этого включения.
        let hardware = known(WIFI, &kernel);
        let all = [lines, kernel, network.clone()].concat();
        let fault = |state: &str| match hardware {
            Some(k) => Report::new(How::Bad, state).told(k, "wifi"),
            None => Report::new(How::Bad, state),
        };
        let report = match connected {
            _ if switched.1 => Report::new(How::Off, "Wi‑Fi выключен").because("Его выключили клавишей или переключателем на корпусе", "Нажмите клавишу с самолётиком", ""),
            _ if switched.0 || word == "off" => Report::new(How::Off, "Wi‑Fi выключен").because("Его выключили клавишей с самолётиком или в настройках", "Включите его снова", "wifi"),
            Some(true) if word != "lost" && word != "dead" => Report::new(How::Well, "Wi‑Fi сейчас подключён"),
            None if !modules => match self.laptop() || !word.is_empty() || self.root.join("var/agos/wifi").exists() {
                true => Report::new(How::Bad, "Компьютер не видит модуль Wi‑Fi").because("Модуль не ответил при включении. Так бывает после перезагрузки: питание с него не снимается, и он остаётся зависшим", OFF_AND_ON, "wifi"),
                false => Report::new(How::Well, "Модуля Wi‑Fi в этом компьютере нет"),
            },
            None => match fault("Модуль Wi‑Fi есть, но не запустился") {
                r if r.cause.is_empty() => Report { advice: format!("Модуль можно запустить заново. Не поможет: {}", low(OFF_AND_ON)), fix: "wifi".into(), ..r },
                r => r,
            },
            Some(_) if word == "dead" => Report::new(How::Bad, "Модуль Wi‑Fi не отвечает").because("Он завис, и перезапуск не помог", OFF_AND_ON, "wifi"),
            Some(_) if word == "lost" => match fault("Модуль Wi‑Fi перестал отвечать, система его возвращает") {
                r if r.cause.is_empty() => r.because("Он завис", OFF_AND_ON, "wifi"),
                r => r,
            },
            Some(_) => {
                // Последняя причина важнее старых.
                let last = network.iter().rev().find_map(|l| known(NETWORK, std::slice::from_ref(l)));
                match last.or(hardware) {
                    Some(k) => Report::new(How::Bad, "Модуль Wi‑Fi работает, сеть не подключена").told(k, "wifi"),
                    None => Report { fix: "wifi".into(), ..Report::new(How::Bad, "Модуль Wi‑Fi работает, сеть не подключена") },
                }
            }
        };
        report.with(&all)
    }

    pub fn crashes(&self) -> Vec<Crash> {
        crash::load(&self.root.join(crash::DIR.trim_start_matches('/')))
    }

    pub fn browser_log(&self) -> Vec<String> {
        self.tail(&self.home.join(".local/state/agos/browser.log"), self.human)
    }

    fn browser(&self) -> Report {
        let old = self.tail(&self.home.join(".local/state/agos/browser.log.old"), self.human);
        let mut log = self.browser_log();
        // Браузер уже открыли заново: прошлый раз лежит рядом.
        if fell(&log).is_none() && fell(&old).is_some() {
            log = old;
        }
        let kernel: Vec<String> = self.kernel().into_iter().filter(|l| { let l = l.to_lowercase(); ["firefox", "nouveau", "nvrm", "i915", "amdgpu", "drm", "out of memory", "oom"].iter().any(|w| l.contains(w)) }).collect();
        let crash = self.crashes().into_iter().find(|c| c.program.contains("firefox"));
        let ended = fell(&log);
        let all: Vec<String> = kernel.iter().cloned().chain(crash.iter().map(described)).chain(log.iter().cloned()).collect();
        let killed = kernel.iter().any(|l| { let l = l.to_lowercase(); l.contains("killed process") && l.contains("firefox") });
        if ended.is_none() && crash.is_none() && !killed {
            return Report::new(How::Well, "Сбоев браузера в записях нет").with(&all);
        }
        let hung = ended.is_some_and(|l| l.contains("не отвечает"));
        let bad = Report::new(How::Bad, if ended.is_none() && !killed { "Упала вкладка браузера" } else if hung { "Браузер завис, и система его закрыла" } else if ended.is_some_and(|l| l.contains("не запустился")) { "Браузер не запустился" } else { "Браузер упал" });
        let drawing = crash.as_ref().is_some_and(|c| ["nouveau", "gallium", "nvidia", "dri/", "libEGL", "libGL", "iris"].iter().any(|w| c.place.contains(w)));
        let full = log.iter().any(|l| l.contains("No space left on device"));
        match known(DRIVER, &kernel) {
            _ if killed => bad.because("Кончилась оперативная память, и система закрыла браузер", "Закройте лишние вкладки и программы, потом откройте браузер снова", ""),
            _ if full => bad.because("На диске кончилось место", "Удалите лишнее из «Загрузок» и корзины", ""),
            Some(k) => bad.told(k, "browser"),
            None if drawing => bad.told(&DRIVER[0], "browser"),
            None => Report { advice: "Можно открыть браузер заново без видеокарты: это помогает, если виноват её драйвер".into(), fix: "browser".into(), ..bad },
        }
        .with(&all)
    }

    fn program(&self, name: &str) -> Report {
        let name = name.to_lowercase();
        let crash = self.crashes().into_iter().find(|c| name.is_empty() || c.program.to_lowercase().contains(&name) || c.package.to_lowercase().starts_with(&name));
        let kernel: Vec<String> = self.kernel().into_iter().filter(|l| { let l = l.to_lowercase(); !name.is_empty() && l.contains(&name) || l.contains("killed process") }).collect();
        let Some(c) = crash else {
            let oom = kernel.iter().any(|l| { let l = l.to_lowercase(); l.contains("killed process") && l.contains(&name) });
            return if oom { Report::new(How::Bad, "Программу закрыла система").told(&SYSTEM[0], "") } else { Report::new(How::Well, "Сбоев этой программы после включения не записано") }.with(&kernel);
        };
        let lines = [kernel, vec![described(&c)]].concat();
        let bad = Report::new(How::Bad, format!("Программа {} упала в {}", crash::plain(&c.program), c.time));
        match c.free {
            1..=150 => bad.told(&SYSTEM[0], ""),
            _ => bad,
        }
        .with(&lines)
    }

    fn system(&self) -> Report {
        let Some(kernel) = self.said_by_kernel() else { return Report::new(How::Well, "Сообщения ядра прочитать не получилось, поэтому о сбоях сказать нечего") };
        let lines: Vec<String> = kernel.into_iter().filter(|l| { let l = l.to_lowercase(); ["error", "fail", "oops", "bug:", "panic", "out of memory", "oom-kill", "threshold", "critical", "timeout", "hang"].iter().any(|w| l.contains(w)) }).collect();
        match known(SYSTEM, &lines).or_else(|| known(DRIVER, &lines)) {
            Some(k) => Report::new(How::Bad, "В записях системы есть сбой").told(k, if std::ptr::eq(k, &DRIVER[0]) { "browser" } else { "" }),
            None if lines.is_empty() => Report::new(How::Well, "Ошибок в записях системы нет"),
            None => Report::new(How::Bad, "В записях системы есть ошибки"),
        }
        .with(&lines)
    }
}

/// Последний запуск браузера кончился не так. Код 0 и просьба закрыться это обычный конец.
fn fell(log: &[String]) -> Option<&String> {
    // Остальное в этом файле пишет сам Firefox.
    let ours: Vec<&String> = log.iter().filter(|l| l.contains(" agos: ")).collect();
    let from = ours.iter().rposition(|l| l.contains(" agos: запуск")).unwrap_or(0);
    let killed = |l: &&&String| l.contains("завершаю") && !l.contains("не закрылся");
    let closed = ours[from..].iter().any(|l| l.contains("завершаю"));
    let code = |l: &&&String| l.split_once(" конец, код ").is_some_and(|(_, c)| !["0", "129", "130", "143"].contains(&c.trim()) && !(closed && c.trim() == "137"));
    // После зависания браузер открывается сам: строка о нём стоит перед новым запуском.
    ours[from..].iter().rfind(killed).or_else(|| ours[from..].iter().rfind(code)).or_else(|| ours[..from].iter().rev().take(2).find(killed)).copied()
}

fn described(c: &Crash) -> String {
    format!("{} упала программа {}, пакет {}, сигнал {}, место {}, свободной памяти {} МБ, раз {}", c.time, c.program, c.package, crash::signal(c.signal), c.place, c.free, c.times)
}

/// Замечает, что отпал Wi‑Fi или упал браузер. Время в секундах с включения.
#[derive(Default)]
pub struct Watch {
    /// Wi‑Fi сегодня уже работал.
    worked: bool,
    since: Option<u64>,
    wifi: Option<Offer>,
    browser: Option<String>,
    started: bool,
    until: u64,
}

/// Драйверу и сети нужно время подняться.
const BOOT: u64 = 60;
const PATIENCE: u64 = 20;
/// Столько предложение о браузере остаётся на экране.
const STAYS: u64 = 600;

#[derive(Debug, PartialEq)]
pub enum News {
    Same,
    Gone,
    Offer(Offer),
}

impl Watch {
    pub fn look(&mut self, logs: &Logs, now: u64) -> News {
        let connected = logs.connected();
        // Что было до нас, человек уже видел.
        let marks = [fell(&logs.browser_log()).cloned(), logs.crashes().into_iter().find(|c| c.program.contains("firefox")).map(|c| c.id)];
        let mark = marks.iter().flatten().cloned().collect::<Vec<_>>().join(" ");
        let fresh = !mark.is_empty() && self.browser.as_ref() != Some(&mark);
        let first = !std::mem::replace(&mut self.started, true);
        self.browser = Some(mark);
        if fresh && !first {
            let r = logs.read("browser");
            if r.how == How::Bad {
                self.until = now + STAYS;
                self.wifi = None;
                return News::Offer(offer("browser", &r, now));
            }
        }
        if connected == Some(true) {
            self.worked = true;
            self.since = None;
            if self.wifi.take().is_some() {
                return News::Gone;
            }
        } else {
            let since = *self.since.get_or_insert(now);
            // Сеть, к которой ещё не подключались, это не сбой. Пропавший модуль сбой всегда.
            if now >= BOOT && now - since >= PATIENCE && now >= self.until && (self.worked || connected.is_none()) {
                // Причина могла проясниться: система сама возвращает модуль и под конец сдаётся.
                self.since = Some(now);
                let r = logs.read("wifi");
                if r.how == How::Bad {
                    let mut new = offer("wifi", &r, now);
                    if let Some(old) = &self.wifi {
                        new.id = old.id.clone();
                    }
                    if self.wifi.as_ref() != Some(&new) {
                        self.wifi = Some(new.clone());
                        return News::Offer(new);
                    }
                } else if self.wifi.take().is_some() {
                    return News::Gone;
                }
            }
        }
        if self.until != 0 && now >= self.until {
            self.until = 0;
            if self.wifi.is_none() {
                return News::Gone;
            }
        }
        News::Same
    }
}

fn offer(about: &str, r: &Report, now: u64) -> Offer {
    let (ask, fix) = match about {
        "wifi" => ("Почему не работает Wi‑Fi?", "Почини Wi‑Fi"),
        _ => ("Почему упал браузер?", "Почини браузер"),
    };
    let text = [&r.cause, &r.advice].iter().filter(|s| !s.is_empty()).map(|s| format!("{s}.")).collect::<Vec<_>>().join(" ");
    Offer { id: format!("{about}-{now}"), title: r.state.clone(), text, ask: ask.into(), fix: if r.fix.is_empty() { String::new() } else { fix.into() } }
}

/// Смотрит, пока работает служба. Читает файл предложения только человек.
pub fn watch(logs: Logs, path: &Path, human: u32) {
    let _ = fs::remove_file(path);
    let mut w = Watch::default();
    loop {
        let up = fs::read_to_string("/proc/uptime").ok().and_then(|t| t.split('.').next()?.parse().ok()).unwrap_or(0);
        let done = match w.look(&logs, up) {
            News::Same => Ok(()),
            News::Gone => fs::remove_file(path).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }),
            News::Offer(o) => put(path, &o, human),
        };
        if let Err(e) = done {
            eprintln!("agos-root: предложение: {e}");
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

fn put(path: &Path, o: &Offer, gid: u32) -> std::io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut f: File = OpenOptions::new().write(true).create_new(true).mode(0o640).open(&new)?;
    f.write_all(serde_json::to_string(o)?.as_bytes())?;
    chown(&new, None, Some(gid))?;
    fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn logs(name: &str) -> Logs {
        let root = std::env::temp_dir().join(format!("agos-trouble-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Logs { home: root.join("home"), root, human: None, kernel: Some(String::new()) }
    }

    fn put(l: &Logs, path: &str, text: &str) {
        let p = l.root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn card(l: &Logs, state: &str) {
        put(l, "sys/class/net/wlan0/wireless/x", "");
        put(l, "sys/class/net/wlan0/operstate", state);
        put(l, "sys/bus/pci/devices/0000:02:00.0/class", "0x028000\n");
    }

    const BROWSER: &str = "home/.local/state/agos/browser.log";

    #[test]
    fn wifi_causes() {
        let mut l = logs("wifi");
        assert_eq!(l.read("wifi").how, How::Well, "настольный компьютер без Wi‑Fi не сломан");
        put(&l, "sys/class/power_supply/BAT0/type", "Battery\n");
        let r = l.read("wifi");
        // То, что случилось у Марса: после перезагрузки модуля нет.
        assert!(r.how == How::Bad && r.cause.contains("после перезагрузки") && r.advice.contains("полностью") && r.fix == "wifi", "{r:?}");

        put(&l, "sys/bus/pci/devices/0000:02:00.0/class", "0x028000\n");
        let r = l.read("wifi");
        assert!(r.cause.is_empty() && r.fix == "wifi", "{r:?}");
        l.kernel = Some("[3.1] iwlwifi 0000:02:00.0: Direct firmware load for iwlwifi-8265-40.ucode failed with error -2\n[3.2] iwlwifi 0000:02:00.0: Microcode SW error detected. Restarting 0x2000000.\n[4] usb 1-1: new device\n".into());
        let r = l.read("wifi");
        assert!(r.cause.contains("сбилась его программа") && r.lines.len() == 2, "{r:?}");
        l.kernel = Some("[3.1] iwlwifi 0000:02:00.0: no suitable firmware found!\n".into());
        assert!(l.read("wifi").cause.contains("нет прошивки"));

        l.kernel = Some(String::new());
        card(&l, "down\n");
        put(&l, "var/log/messages", "Dec 26 NetworkManager[1]: device (wlan0): state change: (reason 'ssid-not-found')\nDec 27 syslogd started\nDec 27 NetworkManager[1]: (wlan0) connecting ssid='Дом тайный' 00:11:22:33:44:55\nDec 27 NetworkManager[1]: device (wlan0): state change: need-auth -> failed (reason 'no-secrets')\n");
        let r = l.read("wifi");
        assert!(r.cause.contains("пароль") && r.fix.is_empty(), "{r:?}");
        let said = r.lines.join("\n");
        assert!(!said.contains("тайный") && !said.contains("00:11") && !said.contains("ssid-not-found"), "{said}");

        put(&l, "run/agos/wifi", "dead Адаптер не отвечает\n");
        assert!(l.read("wifi").cause.contains("перезапуск не помог"));
        put(&l, "sys/class/rfkill/rfkill0/type", "wlan\n");
        put(&l, "sys/class/rfkill/rfkill0/soft", "1\n");
        assert_eq!(l.read("wifi").how, How::Off);
        fs::remove_dir_all(&l.root).unwrap();
    }

    #[test]
    fn browser_causes() {
        let mut l = logs("browser");
        assert_eq!(l.read("browser").how, How::Well);
        put(&l, BROWSER, "1 agos: запуск, видеокарта: включена\nJavaScript error: https://site.example/x\n2 agos: конец, код 0\n");
        assert_eq!(l.read("browser").how, How::Well);
        put(&l, BROWSER, "1 agos: запуск, видеокарта: включена\n2 agos: не отвечает, завершаю. Нагрузка 5\nошибка\nошибка\nошибка\n2 agos: конец, код 137\n3 agos: запуск, видеокарта: выключена\nещё https://site.example/x\n");
        let r = l.read("browser");
        assert!(r.state.contains("завис") && r.fix == "browser" && r.cause.is_empty(), "{r:?}");
        assert!(!r.lines.join(" ").contains("site.example"));
        l.kernel = Some("[9] nouveau 0000:01:00.0: fifo: fault 00 [READ]\n".into());
        assert!(l.read("browser").cause.contains("видеокарты"));
        l.kernel = Some("[9] Out of memory: Killed process 77 (firefox-esr) total-vm:1\n".into());
        let r = l.read("browser");
        assert!(r.cause.contains("память") && r.fix.is_empty(), "{r:?}");
        // Прошлый запуск упал, новый уже открыт.
        l.kernel = Some(String::new());
        put(&l, &format!("{BROWSER}.old"), "1 agos: запуск\n2 agos: конец, код 139\n");
        put(&l, BROWSER, "3 agos: запуск, видеокарта: включена\n");
        assert_eq!(l.read("browser").state, "Браузер упал");
        l.human = Some(u32::MAX);
        assert_eq!(l.read("browser").how, How::Well, "чужой файл не читаем");
        fs::remove_dir_all(&l.root).unwrap();
    }

    #[test]
    fn programs_and_system() {
        let mut l = logs("other");
        assert_eq!(l.read("gimp").how, How::Well);
        let c = Crash { id: "1-1".into(), program: "gimp-3.0".into(), signal: 11, free: 90, time: "2026-12-27 06:00".into(), ..Crash::default() };
        put(&l, "run/agos/crashes/1-1.json", &serde_json::to_string(&c).unwrap());
        let r = l.read("GIMP");
        assert!(r.state.contains("gimp-3.0") && r.cause.contains("память") && r.lines[0].contains("SIGSEGV"), "{r:?}");
        l.kernel = Some("[1] sda: I/O error, dev sda, sector 5\n[2] ok\n".into());
        assert!(l.read("system").cause.contains("флешка"));
        fs::remove_dir_all(&l.root).unwrap();
    }

    #[test]
    fn offers_come_by_themselves_and_leave() {
        let l = logs("watch");
        let mut w = Watch::default();
        put(&l, "sys/class/power_supply/BAT0/type", "Battery\n");
        card(&l, "down\n");
        // Ещё ни разу не подключались: это не сбой.
        for now in (0..200).step_by(5) {
            assert_eq!(w.look(&l, now), News::Same);
        }
        card(&l, "up\n");
        assert_eq!(w.look(&l, 200), News::Same);
        card(&l, "down\n");
        assert_eq!(w.look(&l, 205), News::Same);
        let News::Offer(o) = w.look(&l, 230) else { panic!() };
        assert_eq!((o.id.as_str(), o.ask.as_str(), o.fix.as_str()), ("wifi-230", "Почему не работает Wi‑Fi?", "Почини Wi‑Fi"));
        assert_eq!(w.look(&l, 255), News::Same);
        put(&l, "run/agos/wifi", "dead x\n");
        assert!(matches!(w.look(&l, 280), News::Offer(n) if n.id == o.id && n.text.contains("полностью")));
        put(&l, "run/agos/wifi", "ok\n");
        card(&l, "up\n");
        assert_eq!(w.look(&l, 285), News::Gone);
        put(&l, BROWSER, "1 agos: запуск\n2 agos: конец, код 139\n");
        assert!(matches!(w.look(&l, 290), News::Offer(n) if n.ask == "Почему упал браузер?"));
        assert_eq!(w.look(&l, 295), News::Same);
        assert_eq!(w.look(&l, 900), News::Gone);
        // Пропавший при включении модуль видно и без прошлого подключения, выключенный человеком не сбой.
        let l = logs("gone");
        put(&l, "sys/class/power_supply/BAT0/type", "Battery\n");
        let mut w = Watch::default();
        assert_eq!(w.look(&l, 10), News::Same);
        assert!(matches!(w.look(&l, 60), News::Offer(n) if n.title.contains("не видит")));
        put(&l, "sys/class/rfkill/rfkill0/type", "wlan\n");
        put(&l, "sys/class/rfkill/rfkill0/soft", "1\n");
        assert_eq!(w.look(&l, 90), News::Gone);
        fs::remove_dir_all(&l.root).unwrap();
    }
}
