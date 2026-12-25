//! `agos-tools`: единственный процесс, который что-то меняет по просьбе ИИ.
//!
//! Слушает только брокер. `prepare` честно говорит, что произойдёт, и ничего не меняет,
//! `run` выполняет и сообщает, как это отменить.

use crate::{clock, peer, wire};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufReader, Result, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use crate::journal::Undo;

/// Темнее экран уже не прочитать, а значит, и не вернуть яркость.
const MIN_BRIGHTNESS: u32 = 5;
const MAX_NOTE: usize = 2000;

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Prepare(Job),
    Run(Job),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    pub tool: String,
    pub object: String,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// Точное задание вместо пожелания и слова для человека.
    Ready { job: Job, details: String, reversible: bool },
    Done { said: String, undo: Option<Undo> },
    Error(String),
}

type Res<T> = std::result::Result<T, String>;

pub struct Tools {
    pub backlight: PathBuf,
    pub cards: PathBuf,
    pub amixer: PathBuf,
    pub notes: PathBuf,
    pub search: PathBuf,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            backlight: "/sys/class/backlight".into(),
            cards: "/proc/asound/cards".into(),
            amixer: "/usr/bin/amixer".into(),
            notes: "/home/agos/Заметки".into(),
            search: "/run/agos/search.sock".into(),
        }
    }
}

/// «60», «60%», «+10» или «-10». Знак означает сдвиг от текущего.
fn target(wish: &str, now: u32, min: u32) -> Res<u32> {
    let w = wish.trim().trim_end_matches('%').trim();
    let n: i64 = w.parse().map_err(|_| "Нужно число от 0 до 100".to_string())?;
    let v = if w.starts_with(['+', '-']) { i64::from(now) + n.clamp(-100, 100) } else if n <= 100 { n } else { return Err("Нужно число от 0 до 100".into()) };
    Ok(v.clamp(i64::from(min), 100) as u32)
}

fn exact(object: &str) -> Res<u32> {
    object.parse().ok().filter(|v| *v <= 100).ok_or_else(|| "Неверное задание".into())
}

fn output(cmd: &mut Command) -> Res<String> {
    let out = cmd.env("LC_ALL", "C.UTF-8").output().map_err(|e| e.to_string())?;
    if out.status.success() { Ok(String::from_utf8_lossy(&out.stdout).into_owned()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().into()) }
}

/// Громкость из строки amixer. Микрофон бывает в той же строке: `84 [80%] [-4.80dB] Capture [off]`.
fn playback(line: &str) -> Option<u32> {
    let ours = line.split("Capture").next()?;
    let percent = ours.split('[').find_map(|p| p.split_once("%]")?.0.parse().ok())?;
    Some(if ours.contains("[off]") { 0 } else { percent })
}

impl Tools {
    pub fn prepare(&self, job: &Job) -> Res<Reply> {
        let ready = |object: String, text: String, details: String, reversible| Ok(Reply::Ready { job: Job { tool: job.tool.clone(), object, text }, details, reversible });
        match job.tool.as_str() {
            "audio.volume" => {
                let now = self.volume()?.2;
                let want = target(&job.object, now, 0)?;
                ready(want.to_string(), String::new(), format!("Громкость: сейчас {now} %, станет {want} %"), true)
            }
            "display.brightness" => {
                let now = self.brightness()?.1;
                let want = target(&job.object, now, MIN_BRIGHTNESS)?;
                ready(want.to_string(), String::new(), format!("Яркость экрана: сейчас {now} %, станет {want} %"), true)
            }
            "notes.create" => {
                let text = tidy(&job.text)?;
                let [y, mo, d, h, m, s] = clock::parts(clock::now());
                // Имя не из слов ИИ: оно попадёт в журнал, а содержанию заметки там не место.
                let name = format!("Заметка {y:04}-{mo:02}-{d:02} {h:02}-{m:02}-{s:02}.txt");
                let details = format!("Файл «{name}» в папке «Заметки»");
                ready(self.notes.join(name).to_string_lossy().into_owned(), text, details, true)
            }
            "system.info" | "network.status" => ready(String::new(), String::new(), String::new(), false),
            // Слова поиска идут в text: object попал бы в журнал.
            "web.search" => ready(String::new(), job.text.clone(), String::new(), false),
            _ => Err("Этого AgOS пока не умеет".into()),
        }
    }

    pub fn run(&self, job: &Job) -> Res<Reply> {
        let done = |said: String, undo: Option<&str>| Ok(Reply::Done { said, undo: undo.map(|o| Undo { tool: job.tool.clone(), object: o.into() }) });
        match job.tool.as_str() {
            "audio.volume" => {
                let want = exact(&job.object)?;
                let (card, control, now) = self.volume()?;
                // «playback»: без него amixer меняет и чувствительность микрофона.
                output(Command::new(&self.amixer).args(["-M", "-c", &card, "sset", control, "playback", &format!("{want}%"), "unmute"]))
                    // У некоторых регуляторов нет выключателя, и amixer отказывается целиком.
                    .or_else(|_| output(Command::new(&self.amixer).args(["-M", "-c", &card, "sset", control, "playback", &format!("{want}%")])))?;
                done(format!("Громкость теперь {} %", self.volume()?.2), Some(&now.to_string()))
            }
            "display.brightness" => {
                let want = exact(&job.object)?.max(MIN_BRIGHTNESS);
                let (dir, now) = self.brightness()?;
                let max = number(&dir.join("max_brightness"))?;
                fs::write(dir.join("brightness"), ((max * u64::from(want)).div_ceil(100)).to_string()).map_err(|e| format!("Экран не дал изменить яркость: {e}"))?;
                done(format!("Яркость теперь {want} %"), Some(&now.to_string()))
            }
            "notes.create" => {
                let path = self.note(&job.object)?;
                let mut f = OpenOptions::new().write(true).create_new(true).open(&path).map_err(|e| format!("Заметка не создана: {e}"))?;
                // Без оглядки на umask: править заметку человеку можно.
                let shared = f.set_permissions(fs::Permissions::from_mode(0o664));
                if let Err(e) = shared.and_then(|()| f.write_all(job.text.as_bytes())).and_then(|()| f.write_all(b"\n")).and_then(|()| f.sync_all()) {
                    let _ = fs::remove_file(&path);
                    return Err(format!("Заметка не записана: {e}"));
                }
                let said = "Заметка лежит в папке «Заметки»".to_string();
                Ok(Reply::Done { said, undo: Some(Undo { tool: "files.delete".into(), object: job.object.clone() }) })
            }
            // Только отмена заметки. Файл не стирается: человек мог успеть его дополнить.
            "files.delete" => {
                let path = self.note(&job.object)?;
                let bin = self.notes.join(".Корзина");
                let _ = fs::create_dir(&bin);
                let to = bin.join(path.file_name().unwrap_or_default());
                fs::rename(&path, to).map_err(|e| format!("Заметка не убрана: {e}"))?;
                done("Заметка убрана в папку «.Корзина»".into(), None)
            }
            "system.info" => done(self.info(), None),
            "network.status" => done(network()?, None),
            "web.search" => done(self.search(&job.text)?, None),
            _ => Err("Этого AgOS пока не умеет".into()),
        }
    }

    /// Ищет agos-search: у самих инструментов сети нет. Найденное идёт дальше как есть, в JSON.
    fn search(&self, query: &str) -> Res<String> {
        let found: serde_json::Value = wire::call(&self.search, &serde_json::json!({"query": query}), Duration::from_secs(18)).map_err(|_| "Служба поиска не отвечает")?;
        match (found.get("found"), found.get("error").and_then(|e| e.as_str())) {
            (Some(list), _) => Ok(list.to_string()),
            (_, Some(why)) => Err(why.into()),
            _ => Err("Непонятный ответ поиска".into()),
        }
    }

    /// Файл прямо в папке заметок, больше нигде.
    fn note(&self, object: &str) -> Res<PathBuf> {
        let path = Path::new(object);
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
        if self.notes.join(name) != path || name.starts_with('.') || name.is_empty() {
            return Err("Это не заметка".into());
        }
        Ok(path.into())
    }

    /// Карта, регулятор и громкость. Первой картой часто бывает HDMI без регулятора.
    fn volume(&self) -> Res<(String, &'static str, u32)> {
        let cards = fs::read_to_string(&self.cards).unwrap_or_default();
        let cards: Vec<_> = cards.lines().filter_map(|l| l.trim_start().split(' ').next()).filter(|c| c.parse::<u8>().is_ok()).collect();
        // Общий регулятор любой карты важнее, чем частный у первой.
        for control in ["Master", "Speaker", "PCM"] {
            for card in &cards {
                let Ok(out) = output(Command::new(&self.amixer).args(["-M", "-c", card, "sget", control])) else { continue };
                if let Some(now) = out.lines().find_map(playback) {
                    return Ok(((*card).into(), control, now));
                }
            }
        }
        Err("Регулятор громкости не найден".into())
    }

    fn brightness(&self) -> Res<(PathBuf, u32)> {
        let rank = |p: &Path| match fs::read_to_string(p.join("type")).unwrap_or_default().trim() {
            "firmware" => 0,
            "platform" => 1,
            _ => 2,
        };
        // Второй экран в тачпаде ASUS тоже числится подсветкой.
        let dirs = fs::read_dir(&self.backlight).into_iter().flatten().flatten().map(|d| d.path()).filter(|p| !p.to_string_lossy().contains("screenpad"));
        let dir = dirs.min_by_key(|p| (rank(p), p.clone())).ok_or("Яркостью этого экрана управлять нельзя")?;
        let (now, max) = (number(&dir.join("brightness"))?, number(&dir.join("max_brightness"))?.max(1));
        Ok((dir, (now * 100 / max).min(100) as u32))
    }

    fn info(&self) -> String {
        let read = |p: &str| fs::read_to_string(p).unwrap_or_default();
        let mem = read("/proc/meminfo");
        let kb = |name: &str| mem.lines().find_map(|l| l.strip_prefix(name)?.trim().strip_suffix(" kB")?.parse::<u64>().ok()).unwrap_or(0);
        let gb = |kb: u64| format!("{:.1} ГБ", kb as f64 / 1_048_576.0).replace('.', ",");
        let (total, free) = (kb("MemTotal:"), kb("MemAvailable:"));
        let mut lines = vec![format!("Оперативная память: свободно {} из {}", gb(free), gb(total))];
        if let Ok(df) = output(Command::new("df").args(["-kP", "/home"]))
            && let [_, size, _, left, ..] = df.lines().nth(1).unwrap_or("").split_whitespace().collect::<Vec<_>>()[..]
        {
            lines.push(format!("Место на диске для файлов: свободно {} из {}", gb(left.parse().unwrap_or(0)), gb(size.parse().unwrap_or(0))));
        }
        for bat in fs::read_dir("/sys/class/power_supply").into_iter().flatten().flatten().map(|d| d.path()) {
            if fs::read_to_string(bat.join("type")).is_ok_and(|t| t.trim() == "Battery")
                && let Ok(n) = number(&bat.join("capacity"))
            {
                let on = fs::read_to_string(bat.join("status")).unwrap_or_default();
                lines.push(format!("Батарея: {n} %, {}", if on.trim() == "Discharging" { "не заряжается" } else { "от сети" }));
            }
        }
        let up = read("/proc/uptime").split('.').next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) / 60;
        lines.push(format!("Включён: {} ч {} мин", up / 60, up % 60));
        lines.join("\n")
    }
}

fn number(path: &Path) -> Res<u64> {
    fs::read_to_string(path).ok().and_then(|s| s.trim().parse().ok()).ok_or_else(|| "Устройство не отвечает".into())
}

/// Текст, который человек увидит ровно таким, каким он сохранится.
fn tidy(text: &str) -> Res<String> {
    let hidden = |c: char| c != '\n' && c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let t: String = text.replace("\r\n", "\n").replace('\t', " ").chars().filter(|c| !hidden(*c)).collect();
    let t = t.trim();
    match t.chars().count() {
        0 => Err("Заметка пустая".into()),
        n if n > MAX_NOTE => Err("Заметка слишком длинная".into()),
        _ => Ok(t.into()),
    }
}

fn network() -> Res<String> {
    let out = output(Command::new("nmcli").args(["-w", "5", "-t", "-e", "no", "-f", "TYPE,STATE,CONNECTION", "device"])).map_err(|_| "Служба сети не отвечает")?;
    let mut lines = vec![];
    for l in out.lines() {
        let [kind, state, name] = l.splitn(3, ':').collect::<Vec<_>>()[..] else { continue };
        let kind = match kind {
            "wifi" => "Wi-Fi",
            "ethernet" => "Кабель",
            _ => continue,
        };
        lines.push(if state == "connected" { format!("{kind}: подключено, {name}") } else { format!("{kind}: не подключено") });
    }
    if lines.is_empty() { Ok("Сетевых устройств не найдено".into()) } else { Ok(lines.join("\n")) }
}

pub fn serve(listener: &UnixListener, tools: &Tools, client: u32) {
    // По одному: два изменения одной настройки не перемешаются.
    for s in listener.incoming().flatten() {
        if peer::uid_of(&s).ok() == Some(client)
            && let Err(e) = answer(&s, tools)
        {
            eprintln!("agos-tools: {e}");
        }
    }
}

fn answer(s: &UnixStream, tools: &Tools) -> Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let reply = match wire::receive(&mut BufReader::new(s))? {
        Ask::Prepare(j) => tools.prepare(&j),
        Ask::Run(j) => tools.run(&j),
    };
    wire::send(s, &reply.unwrap_or_else(Reply::Error))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bench(name: &str) -> Tools {
        let d = std::env::temp_dir().join(format!("agos-tools-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("light/intel_backlight")).unwrap();
        fs::create_dir_all(d.join("light/asus_screenpad")).unwrap();
        fs::create_dir_all(d.join("Заметки")).unwrap();
        fs::write(d.join("light/intel_backlight/brightness"), "700").unwrap();
        fs::write(d.join("light/intel_backlight/max_brightness"), "1000").unwrap();
        // Карта 0 как HDMI: регулятора нет. Громкость карты 1 хранится в файле.
        fs::write(d.join("cards"), " 0 [HDMI           ]: HDA-Intel - HDA\n                      irq 1\n 1 [PCH            ]: HDA-Intel - HDA\n").unwrap();
        fs::write(d.join("level"), "40").unwrap();
        let mixer = format!(
            "#!/bin/sh\n[ \"$3 $5\" = '1 Master' ] || exit 1\n[ \"$4\" = sset ] && echo \"${{7%\\%}}\" > {0}/level\necho \"  Front Left: Playback 1 [$(cat {0}/level)%] [-1dB] [on]\"\n",
            d.display()
        );
        fs::write(d.join("amixer"), mixer).unwrap();
        fs::set_permissions(d.join("amixer"), fs::Permissions::from_mode(0o755)).unwrap();
        Tools { backlight: d.join("light"), cards: d.join("cards"), amixer: d.join("amixer"), notes: d.join("Заметки"), search: d.join("search") }
    }
    fn job(tool: &str, object: &str, text: &str) -> Job {
        Job { tool: tool.into(), object: object.into(), text: text.into() }
    }
    fn round_trip(t: &Tools, wish: Job, details: &str, back: &str) {
        let Ok(Reply::Ready { job, details: d, reversible: true }) = t.prepare(&wish) else { panic!("{:?}", t.prepare(&wish)) };
        assert_eq!(d, details);
        let Ok(Reply::Done { undo: Some(u), .. }) = t.run(&job) else { panic!() };
        assert_eq!(u.object, back);
        t.run(&Job { tool: u.tool, object: u.object, text: String::new() }).unwrap();
    }

    #[test]
    fn wishes() {
        assert_eq!(target("60", 40, 0), Ok(60));
        assert_eq!(target(" 60 % ", 40, 0), Ok(60));
        assert_eq!(target("+10", 40, 0), Ok(50));
        assert_eq!(target("-90", 40, 5), Ok(5));
        assert_eq!(target("+9999", 40, 0), Ok(100));
        assert!(target("600", 40, 0).is_err());
        assert!(target("громче", 40, 0).is_err());
    }

    #[test]
    fn microphone_is_not_the_volume() {
        assert_eq!(playback("  Front Left: 84 [80%] [-4.80dB] Capture [off]"), Some(80));
        assert_eq!(playback("  Mono: Playback 87 [100%] [0.00dB] [off]"), Some(0));
        assert_eq!(playback("  Front Left: Playback 40 [46%] [on] Capture 39 [62%] [off]"), Some(46));
        assert_eq!(playback("  Front Left: Capture 39 [62%] [12.00dB] [on]"), None);
        assert_eq!(playback("  Limits: -50 - 100"), None);
    }

    #[test]
    fn volume_and_brightness_come_back() {
        let t = bench("settings");
        round_trip(&t, job("audio.volume", "+20", ""), "Громкость: сейчас 40 %, станет 60 %", "40");
        assert_eq!(t.volume().unwrap(), ("1".into(), "Master", 40));
        round_trip(&t, job("display.brightness", "0", ""), "Яркость экрана: сейчас 70 %, станет 5 %", "70");
        assert_eq!(t.brightness().unwrap().1, 70);
        assert_eq!(fs::read_to_string(t.backlight.join("intel_backlight/brightness")).unwrap(), "700");
    }

    #[test]
    fn note_is_saved_and_undone_without_losing_it() {
        let t = bench("note");
        let Ok(Reply::Ready { job: j, .. }) = t.prepare(&job("notes.create", "../../etc/passwd", "Купить\u{202e} хлеб\r\nи молоко ")) else { panic!() };
        assert_eq!(j.text, "Купить хлеб\nи молоко");
        assert!(Path::new(&j.object).parent() == Some(&t.notes) && !j.object.contains("Купить"));
        t.run(&j).unwrap();
        assert_eq!(fs::read_to_string(&j.object).unwrap(), "Купить хлеб\nи молоко\n");
        assert!(t.run(&j).is_err(), "готовый файл не перезаписывается");
        t.run(&job("files.delete", &j.object, "")).unwrap();
        assert!(!Path::new(&j.object).exists());
        assert_eq!(fs::read_dir(t.notes.join(".Корзина")).unwrap().count(), 1);
        assert!(t.prepare(&job("notes.create", "", " \n")).is_err());
    }

    #[test]
    fn search_words_stay_out_of_the_journal() {
        let t = bench("search");
        let l = UnixListener::bind(&t.search).unwrap();
        std::thread::spawn(move || {
            for answer in [r#"{"found":[{"title":"А"}]}"#, r#"{"error":"Нет подключения к интернету"}"#] {
                let s = l.accept().unwrap().0;
                let ask: serde_json::Value = wire::receive(&mut BufReader::new(&s)).unwrap();
                assert_eq!(ask["query"], "курс");
                wire::send(&s, &serde_json::from_str::<serde_json::Value>(answer).unwrap()).unwrap();
            }
        });
        let Ok(Reply::Ready { job: j, .. }) = t.prepare(&job("web.search", "курс", "курс")) else { panic!() };
        assert_eq!((j.object.as_str(), j.text.as_str()), ("", "курс"));
        assert_eq!(t.run(&j), Ok(Reply::Done { said: r#"[{"title":"А"}]"#.into(), undo: None }));
        assert_eq!(t.run(&j), Err("Нет подключения к интернету".into()));
        fs::remove_file(&t.search).unwrap();
        assert_eq!(t.run(&j), Err("Служба поиска не отвечает".into()));
    }

    #[test]
    fn nothing_outside_notes_is_touched() {
        let t = bench("outside");
        let base = t.notes.display();
        for path in ["/etc/passwd".to_string(), format!("{base}/../cards"), format!("{base}/.Корзина"), format!("{base}/a/b"), format!("{base}/"), base.to_string(), format!("{base}/..")] {
            assert!(t.run(&job("files.delete", &path, "")).is_err(), "{path}");
            assert!(t.run(&job("notes.create", &path, "x")).is_err(), "{path}");
        }
        assert!(t.run(&job("system.reboot", "", "")).is_err());
    }
}
