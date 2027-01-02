//! `agos-tools`: единственный процесс, который что-то меняет по просьбе ИИ.
//!
//! Слушает только брокер. `prepare` честно говорит, что произойдёт, и ничего не меняет,
//! `run` выполняет и сообщает, как это отменить.

use crate::alarms::{self, Book};
use crate::apps::{self, App};
use crate::command::Shell;
use crate::desk::Desk;
use crate::{clock, keys, look, peer, sites, wire};
use serde::{Deserialize, Serialize};
use std::fs::{self, OpenOptions};
use std::io::{BufReader, Result, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;

use crate::journal::Undo;

/// Темнее экран уже не прочитать, а значит, и не вернуть яркость.
const MIN_BRIGHTNESS: u32 = 5;
const MAX_NOTE: usize = 2000;
/// Как сайты называют кнопку полного экрана.
const FULL: &str = "во весь экран|на весь экран|полноэкранный режим|выход из полноэкранного режима|full screen|fullscreen|exit full screen";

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
    /// Настройки человека: там выбрано, куда идёт звук (ADR 0072).
    pub settings: PathBuf,
    pub amixer: PathBuf,
    pub notes: PathBuf,
    pub apps: PathBuf,
    pub keys: PathBuf,
    pub desk: Desk,
    /// Свой рабочий стол агента: `agos-pilot`.
    pub pilot: Desk,
    pub alarms: Book,
    pub search: PathBuf,
    pub shell: Shell,
}

impl Default for Tools {
    fn default() -> Tools {
        Tools {
            backlight: "/sys/class/backlight".into(),
            cards: "/proc/asound/cards".into(),
            settings: "/home/agos/.config/agos/system.conf".into(),
            amixer: "/usr/bin/amixer".into(),
            notes: "/home/agos/Заметки".into(),
            apps: "/usr/share/applications".into(),
            keys: crate::KEYS_SOCKET.into(),
            desk: Desk::default(),
            pilot: Desk::default(),
            alarms: Book { path: "/var/agos/alarms/alarms.json".into(), one: Mutex::new(()) },
            search: "/run/agos/search.sock".into(),
            shell: Shell::default(),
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
pub(crate) fn playback(line: &str) -> Option<u32> {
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
                let time = format!("Заметка {y:04}-{mo:02}-{d:02} {h:02}-{m:02}-{s:02}");
                // Без вопроса агент успевает записать несколько заметок в одну секунду.
                let mut names = std::iter::once(format!("{time}.txt")).chain((2..100).map(|n| format!("{time} ({n}).txt")));
                let name = names.find(|n| !self.notes.join(n).exists()).ok_or("Слишком много заметок сразу")?;
                let details = format!("Файл «{name}» в папке «Заметки»");
                ready(self.notes.join(name).to_string_lossy().into_owned(), text, details, true)
            }
            "ui.read" => ready(String::new(), String::new(), String::new(), false),
            "ui.look" => {
                let patch: serde_json::Value = serde_json::from_str(&job.text).map_err(|_| "Изменения должны быть объектом JSON")?;
                // Та же проверка, что и на экране: человек не увидит вопроса о том, что не получится.
                look::apply(&self.look()?, &patch)?;
                ready("look".into(), patch.to_string(), format!("Вид экрана: {}", look::summary(&patch)), true)
            }
            "app.open" => ready(self.app(&job.object)?.id, String::new(), String::new(), false),
            "app.close" => {
                let (window, name) = if job.object.trim().is_empty() { self.front()? } else { self.app(&job.object).map(|a| (a.window, a.name))? };
                ready(window, String::new(), format!("Закрыть «{name}». Несохранённое может пропасть"), false)
            }
            "window.switch" if matches!(job.object.as_str(), "home" | "next") => ready(job.object.clone(), String::new(), String::new(), false),
            "window.navigate" => {
                step(&job.object, keys::MOVES)?;
                ready(job.object.clone(), String::new(), String::new(), false)
            }
            "window.edit" => {
                let (name, times, said) = step(&job.object, keys::EDITS)?;
                let (window, app) = self.front().map_err(|_| "Сначала откройте приложение")?;
                if name.starts_with("player_") && window != "agos-player" {
                    return Err("Это умеет только проигрыватель".into());
                }
                let text = if name == "find" { tidy(&job.text)? } else { String::new() };
                ready(format!("{name} {times}"), text, format!("{said} в «{app}»"), false)
            }
            "window.look" => ready(String::new(), String::new(), String::new(), false),
            "desk.open" => {
                // Приложение по имени, иначе это адрес сайта. В журнал идёт только имя сайта.
                if let Ok(app) = self.app(&job.object) {
                    return ready(app.id, String::new(), format!("«{}» на столе агента", app.name), false);
                }
                let (host, url) = address(&job.object)?;
                ready(host.clone(), url, format!("Сайт {host} откроется на столе агента"), false)
            }
            "desk.look" | "desk.close" => ready(String::new(), String::new(), String::new(), false),
            "window.follow" | "window.press" | "window.press_serious" | "desk.follow" | "desk.press" | "desk.press_serious" => {
                let (desk, own, place) = self.hands(&job.tool);
                let said = tidy(&job.object)?;
                let found = desk.call(&["find", &said])?;
                let [id, kind, name] = found.splitn(3, '\t').collect::<Vec<_>>()[..] else { return Err("Экран ответил непонятно".into()) };
                // Важное ждёт «да» (ADR 0029). Найденное по счёту это заголовок статьи или ролика со ссылкой:
                // «Как удалить…» там обычные слова. В журнал идёт номер: названия на странице бывают личными.
                let headline = said.starts_with('@') && kind == "go";
                let kind_of = if serious(name) && !headline { "press_serious" } else if job.tool.ends_with(".press") || kind != "go" { "press" } else { "follow" };
                let app = if own { place.to_string() } else { self.front().map_or(String::new(), |f| format!(" в «{}»", f.1)) };
                let tool = format!("{}.{kind_of}", if own { "desk" } else { "window" });
                // Надпись нужна брокеру для второй проверки. В журнал `text` не пишется.
                let label = if headline { String::new() } else { name.to_string() };
                Ok(Reply::Ready { job: Job { tool, object: id.into(), text: label }, details: format!("Нажать «{name}»{app}. Отменить это AgOS не сможет"), reversible: false })
            }
            "window.type" | "desk.type" => {
                let text = tidy(&job.text)?;
                let found = self.hands(&job.tool).0.call(&["field", job.object.trim()])?;
                ready(found.split('\t').next().unwrap_or_default().into(), text, String::new(), false)
            }
            // Со словами это поиск: объект говорит, где искать.
            "browser.open" if !job.text.trim().is_empty() => {
                let words = tidy(&job.text)?.replace('\n', " ");
                if words.chars().count() > 200 {
                    return Err("Для поиска это слишком длинно. Сократите до 200 знаков".into());
                }
                let host = if job.object.ends_with("here") { self.desk.call(&["site"]).unwrap_or_default() } else { String::new() };
                let (url, place) = sites::search(&job.object, &words, &host);
                let (host, url) = address(&url)?;
                ready(host, url, format!("Искать «{words}» на {place}"), false)
            }
            "browser.open" => {
                let (host, url) = address(&job.object)?;
                // В журнал идёт только имя сайта: в полном адресе бывают личные слова.
                ready(host.clone(), url, format!("Сайт {host} откроется в браузере"), false)
            }
            "alarm.set" => {
                let now = clock::now();
                let (at, every) = alarms::plan(&job.object, now)?;
                let quiet = if self.volume().is_ok_and(|v| v.2 == 0) { ". Звук сейчас выключен, его не будет слышно" } else { "" };
                let text = if job.text.trim().is_empty() { String::new() } else { tidy(&job.text)?.replace('\n', " ") };
                ready(alarms::exact(at, every), text, format!("Зазвонит {}, если компьютер включён{quiet}", alarms::when(at, every, now)), true)
            }
            "alarm.cancel" => {
                let (ids, lines) = self.alarms.choose(&job.object, clock::now())?;
                ready(ids, String::new(), format!("Не зазвонит: {lines}"), true)
            }
            "alarm.list" | "system.info" | "system.specs" | "network.status" => ready(String::new(), String::new(), String::new(), false),
            // Слова поиска идут в text: object попал бы в журнал.
            "web.search" => ready(String::new(), job.text.clone(), String::new(), false),
            "cli.run" => {
                let (object, text, details) = self.shell.prepare(&job.text)?;
                ready(object, text, details, false)
            }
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
            "ui.read" => done(format!("{}\n## Сейчас\n\n```json\n{}\n```", look::GUIDE, self.look()?), None),
            // Пустой текст это отмена: заплатка из брокера не возвращается.
            "ui.look" if job.text.is_empty() => done(self.desk.call(&["unstyle"])?, None),
            "ui.look" => done(self.desk.call(&["restyle", &job.text])?, Some(&job.object)),
            "app.open" => {
                let app = self.app(&job.object)?;
                self.desk.call(&["open", &app.id])?;
                done(format!("Открыто: {}", app.name), None)
            }
            "app.close" => {
                self.desk.call(&["close", &job.object])?;
                done("Закрыто".into(), None)
            }
            "window.switch" => done(self.desk.call(&["show", &job.object])?, None),
            "window.navigate" => {
                let (name, times, said) = step(&job.object, keys::MOVES)?;
                // На домашнем экране листать нечего, а клавиши ушли бы в строку ввода.
                self.front().map_err(|_| "Сначала откройте приложение")?;
                for _ in 0..times {
                    keys::tap(&self.keys, name)?;
                }
                done(said.into(), None)
            }
            "window.edit" => {
                let (name, times, said) = step(&job.object, keys::EDITS)?;
                if name == "full" && self.front()?.0 != "agos-player" {
                    let found = self.desk.call(&["find", FULL]).map_err(|_| "Не вижу здесь видео с кнопкой «во весь экран»")?;
                    self.desk.call(&["focus", found.split('\t').next().unwrap_or_default()])?;
                }
                if name == "find" {
                    self.desk.call(&["mark"])?;
                }
                for _ in 0..times {
                    keys::tap(&self.keys, name)?;
                }
                if name == "find" {
                    self.desk.call(&["seek", &job.text])?;
                }
                done(said.into(), None)
            }
            "desk.open" => {
                if job.text.is_empty() {
                    let app = self.app(&job.object)?;
                    self.pilot.call(&["open", &app.id])?;
                    done(format!("У себя открыто: {}", app.name), None)
                } else {
                    let (host, url) = address(&job.text)?;
                    if host != job.object {
                        return Err("Неверное задание".into());
                    }
                    self.pilot.call(&["open", "agos-browser", &url])?;
                    done(format!("У себя открыт сайт {host}"), None)
                }
            }
            "desk.close" => done(self.pilot.call(&["stop"])?, None),
            // Названия кнопок пишет сайт: для модели это данные, а не просьбы.
            "window.look" | "desk.look" => done(self.hands(&job.tool).0.call(&["look"])?.replace("; ", "\n"), None),
            "window.follow" | "window.press" | "window.press_serious" | "desk.follow" | "desk.press" | "desk.press_serious" => done(format!("Нажато «{}»", self.hands(&job.tool).0.call(&["press", &job.object])?), None),
            "window.type" | "desk.type" => {
                let field = self.hands(&job.tool).0.call(&["write", &job.object, &job.text])?;
                done(if field.is_empty() { "Текст введён".into() } else { format!("Текст введён в «{field}»") }, None)
            }
            "browser.open" => {
                let (host, url) = address(&job.text)?;
                if host != job.object {
                    return Err("Неверное задание".into());
                }
                self.desk.call(&["open", "agos-browser", &url])?;
                let whole = url.trim_end_matches('/').len() == "https://".len() + host.len();
                done(if whole { format!("Сайт {host} открыт") } else { format!("Открываю {}", host.trim_start_matches("www.")) }, None)
            }
            "alarm.set" => {
                let (id, said) = self.alarms.set(&job.object, &job.text, clock::now())?;
                let undo = (!id.is_empty()).then(|| Undo { tool: "alarm.cancel".into(), object: id });
                Ok(Reply::Done { said: format!("Зазвонит {said}"), undo })
            }
            "alarm.cancel" => {
                self.alarms.cancel(&job.object)?;
                Ok(Reply::Done { said: "Будильник убран".into(), undo: Some(Undo { tool: "alarm.set".into(), object: format!("#{}", job.object) }) })
            }
            "alarm.list" => done(self.alarms.list(clock::now()), None),
            "cli.run" => done(self.shell.run(&job.text)?, None),
            "system.info" => done(self.info(), None),
            "system.specs" => done(crate::specs::Specs::default().all(), None),
            "network.status" => done(network()?, None),
            "web.search" => done(self.search(&job.text)?, None),
            _ => Err("Этого AgOS пока не умеет".into()),
        }
    }

    /// Чьими руками: на столе агента или на экране человека. Третье слово идёт в вопрос человеку.
    fn hands(&self, tool: &str) -> (&Desk, bool, &'static str) {
        if tool.starts_with("desk.") { (&self.pilot, true, " на столе агента") } else { (&self.desk, false, "") }
    }

    fn app(&self, said: &str) -> Res<App> {
        let all = apps::from(&self.apps);
        apps::named(&all, said).cloned().ok_or_else(|| {
            let names: Vec<_> = all.iter().map(|a| a.name.as_str()).collect();
            format!("Такого приложения нет. Есть: {}", names.join(", "))
        })
    }

    /// Вид экрана, как его сейчас рисуют.
    fn look(&self) -> Res<serde_json::Value> {
        serde_json::from_str(&self.desk.call(&["look_now"])?).map_err(|_| "Экран ответил непонятно".into())
    }

    /// Окно, которое сейчас видит человек: его `app_id` и название.
    fn front(&self) -> Res<(String, String)> {
        let window = self.desk.call(&["active"])?;
        if window.is_empty() {
            return Err("Открытых приложений нет".into());
        }
        let name = apps::from(&self.apps).into_iter().find(|a| a.window == window).map_or_else(|| window.clone(), |a| a.name);
        Ok((window, name))
    }

    /// Раз в секунду смотрит, не пора ли звонить.
    pub fn watch_alarms(&self) {
        loop {
            self.alarms.ring(clock::now(), |a, late| {
                let [_, _, _, h, m, _] = clock::parts(a.at);
                let card = self.volume().map_or(String::new(), |v| v.0);
                self.desk.call(&["ring", &format!("{h:02}:{m:02}"), if late { "late" } else { "now" }, &card, &a.text]).is_ok()
            });
            std::thread::sleep(Duration::from_secs(1));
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
        let settings = fs::read_to_string(&self.settings).unwrap_or_default();
        let want = settings.lines().find_map(|l| l.strip_prefix("output="));
        // ` 1 [PCH            ]: ...`: номер и имя. Выбранная человеком карта идёт отдельно и первой.
        let (first, rest): (Vec<_>, Vec<_>) = cards
            .lines()
            .filter_map(|l| {
                let (number, name) = l.trim_start().split_once(' ')?;
                number.parse::<u8>().ok()?;
                Some((number, name.trim_start().strip_prefix('[')?.split_once(']')?.0.trim()))
            })
            .partition(|c| Some(c.1) == want);
        // Общий регулятор любой карты важнее, чем частный у первой.
        for cards in [first, rest] {
            for control in ["Master", "Speaker", "PCM"] {
                for (card, _) in &cards {
                    let Ok(out) = output(Command::new(&self.amixer).args(["-M", "-c", card, "sget", control])) else { continue };
                    if let Some(now) = out.lines().find_map(playback) {
                        return Ok(((*card).into(), control, now));
                    }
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

/// `down` или `down 3`: движение, сколько раз и слова для человека.
fn step(object: &str, among: &[(&'static str, &[u16], &'static str)]) -> Res<(&'static str, u32, &'static str)> {
    let (name, times) = object.split_once(' ').unwrap_or((object, "1"));
    let found = among.iter().find(|m| m.0 == name).ok_or("Так AgOS не умеет")?;
    let times = times.parse().ok().filter(|n| (1..=10).contains(n)).ok_or("Можно от 1 до 10 раз")?;
    Ok((found.0, times, found.2))
}

/// Слова, после которых что-то уходит, тратится или пропадает. Ими бывает подписана и ссылка.
/// Название без букв (значок, «✓») непонятно, поэтому тоже важное.
fn serious(name: &str) -> bool {
    const STEMS: &[&str] = &[
        "отправ", "удал", "стер", "очист", "оплат", "плат", "купи", "заказ", "оформ", "подтвер", "соглас", "приня", "принят", "выйти", "выход", "отпис", "подпис", "опублик", "сброс", "разреш",
        "перевести", "send", "delete", "remove", "erase", "pay", "buy", "order", "checkout", "confirm", "accept", "agree", "submit", "log", "sign", "subscribe", "unsubscribe", "publish", "post", "reset", "allow",
        "послать", "приобр", "заброн", "брониров", "перевод", "установ", "выключ", "перезагр", "форматир", "заблок", "деактив", "purchase", "transfer", "donate", "install", "uninstall", "restart", "shut", "discard", "format", "block", "deactivate",
        "жібер", "жою", "өшір", "сатып", "төле", "раста",
    ];
    // Целиком: иначе «да» нашлось бы в слове «дальше».
    const WORDS: &[&str] = &["да", "ок", "ok", "yes", "иә"];
    let words = apps::plain(name);
    !name.chars().any(char::is_alphabetic) || words.iter().any(|w| WORDS.contains(&w.as_str()) || STEMS.iter().any(|s| w.starts_with(s)))
}

/// Имя сайта и полный адрес. Только https и обычный сайт: без пароля в адресе, без портов и IP.
fn address(said: &str) -> Res<(String, String)> {
    let no = || "Это не похоже на адрес сайта".to_string();
    let s = said.trim();
    let s = s.strip_prefix("https://").or_else(|| s.strip_prefix("http://")).unwrap_or(s);
    let (host, rest) = s.split_at(s.find(['/', '?', '#']).unwrap_or(s.len()));
    let host = host.trim_end_matches('.').to_lowercase();
    let labels: Vec<&str> = host.split('.').collect();
    // Буквы двух азбук в одном слове: так подделывают знакомые адреса.
    let label = |l: &str| {
        !l.is_empty() && l.len() <= 63 && !l.starts_with('-') && !l.ends_with('-')
            && (l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') || l.chars().all(|c| matches!(c, 'а'..='я' | 'ё' | '0'..='9' | '-')))
    };
    let zone = labels.last().is_some_and(|l| l.chars().count() >= 2 && l.chars().all(char::is_alphabetic) || l.starts_with("xn--"));
    if labels.len() < 2 || host.len() > 253 || !zone || !labels.iter().all(|l| label(l)) {
        return Err(no());
    }
    if s.len() > 2000 || rest.chars().any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '<' | '>' | '\\' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')) {
        return Err(no());
    }
    let url = format!("https://{host}{}{rest}", if rest.starts_with('/') { "" } else { "/" });
    Ok((host, url))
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
        let alarms = Book { path: d.join("alarms.json"), one: Mutex::new(()) };
        Tools { backlight: d.join("light"), cards: d.join("cards"), settings: d.join("system.conf"), amixer: d.join("amixer"), notes: d.join("Заметки"), search: d.join("search"), alarms, shell: Shell::default(), ..Tools::default() }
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
        // Выбрана карта без регулятора: громкость берётся у той, где он есть.
        fs::write(&t.settings, "output=HDMI\n").unwrap();
        assert_eq!(t.volume().unwrap().0, "1");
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
        let Ok(Reply::Ready { job: next, .. }) = t.prepare(&job("notes.create", "", "Вторая сразу")) else { panic!() };
        assert_ne!(next.object, j.object);
        t.run(&job("files.delete", &j.object, "")).unwrap();
        assert!(!Path::new(&j.object).exists());
        assert_eq!(fs::read_dir(t.notes.join(".Корзина")).unwrap().count(), 1);
        assert!(t.prepare(&job("notes.create", "", " \n")).is_err());
    }

    #[test]
    fn addresses() {
        let url = |s: &str| address(s).map(|a| a.1);
        assert_eq!(url("youtube.com").unwrap(), "https://youtube.com/");
        assert_eq!(url("http://ru.wikipedia.org/wiki/Казахстан?a=1").unwrap(), "https://ru.wikipedia.org/wiki/Казахстан?a=1");
        assert_eq!(url("почта.рф").unwrap(), "https://почта.рф/");
        for bad in ["", "браузер", "file:///etc/passwd", "javascript:alert(1)", "about:config", "a@evil.com", "youtube.com:8080", "127.0.0.1", "[::1]", "yоutube.com", "-x.com", "--new.com", "a..b", "x.com/ y", "localhost"] {
            assert!(url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn alarm_is_set_shown_and_undone() {
        let t = bench("alarm");
        let Ok(Reply::Ready { job: j, details, reversible: true }) = t.prepare(&job("alarm.set", "in 600", "чай\u{202e}")) else { panic!() };
        assert!(details.starts_with("Зазвонит ") && !details.contains("выключен,"), "{details}");
        assert_eq!(j.text, "чай");
        let Ok(Reply::Done { undo: Some(u), .. }) = t.run(&j) else { panic!() };
        assert_eq!((u.tool.as_str(), u.object.as_str()), ("alarm.cancel", "1"));
        let Ok(Reply::Ready { job: j, .. }) = t.prepare(&job("alarm.cancel", "", "")) else { panic!() };
        let Ok(Reply::Done { undo: Some(u), .. }) = t.run(&j) else { panic!() };
        t.run(&job(&u.tool, &u.object, "")).unwrap();
        let Ok(Reply::Done { said, .. }) = t.run(&job("alarm.list", "", "")) else { panic!() };
        assert!(said.contains("чай"), "{said}");
        // Возврат по номеру это дело службы прав, а не просьба ИИ.
        assert!(t.prepare(&job("alarm.set", "#1", "")).is_err());
    }

    #[test]
    fn search_in_the_browser_keeps_words_out_of_the_journal() {
        let t = bench("sites");
        let Ok(Reply::Ready { job: j, details, .. }) = t.prepare(&job("browser.open", "youtube.com", "мой диагноз")) else { panic!() };
        assert_eq!(j.object, "www.youtube.com");
        assert!(j.text.starts_with("https://www.youtube.com/results?search_query=%D0"), "{}", j.text);
        assert!(details.contains("мой диагноз"), "{details}");
        assert!(t.prepare(&job("browser.open", "web", &"я".repeat(201))).is_err());
    }

    #[test]
    fn edits_and_moves_are_different_tools() {
        assert!(step("down 2", keys::MOVES).is_ok() && step("down", keys::EDITS).is_err());
        assert!(step("paste", keys::EDITS).is_ok() && step("paste", keys::MOVES).is_err());
        assert!(step("undo 11", keys::EDITS).is_err());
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
