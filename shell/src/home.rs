//! Домашний экран: приложения, состояние компьютера, сеть, выключение, строка ввода с диктовкой.
//! Отвечает ИИ в полоске поверх всех окон (`assist.rs`). Рисует его `shell/qml/Home.qml`.

use crate::ai;
use crate::assist;
use crate::link;
use crate::net::{self, Net, Wifi};
use crate::system::{self, Machine, State, bytes, uptime};
use crate::task::{Part, Task, blocking};
use crate::voice::{self, Answer, Hold, Talk};
use agos_shell::{apps, windows};
use serde_json::{Value, json};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Off,
    Reboot,
}

#[derive(Clone, Debug)]
pub enum Message {
    Tick,
    System(Box<State>),
    Net(Net),
    Machine(Machine),
    Pick(String),
    Connect(String),
    Connected(String, Result<(), String>),
    /// Включить Wi-Fi, выключенный клавишей.
    Enable,
    Enabled(bool),
    Cancel,
    Ask(Power),
    Do(Power),
    PowerFailed,
    Language,
    Press(Hold),
    Release(Hold),
    /// Правый Ctrl нажали (`true`) или отпустили. Приходит от композитора, над чем бы ни был человек.
    Ctrl(bool),
    /// Ctrl нажали ради сочетания клавиш.
    Combo,
    /// Показать строку ИИ: в запасном режиме клавиша приходит словом, а не нажатием.
    Show,
    Hide,
    /// Заблокировать экран.
    Lock,
    Voice(Answer),
    AiState(ai::State),
    Settings(Option<ai::Settings>),
    Set(&'static str),
    Send(String),
    /// Строку очистили: старая подсказка больше ни о чём.
    Clear,
    Windows(Vec<windows::Window>),
    Open(String),
    /// Кнопка виджета с адресом сайта.
    Visit(String),
    /// Программа закончилась. `false`: с ошибкой.
    Ended(String, bool),
}

pub struct Home {
    /// Голосовая полоска: ей уходят вопросы и просьбы начать разговор.
    strip: Sender<assist::Message>,
    ticks: u32,
    machine: Machine,
    state: State,
    load: f32,
    net: Net,
    net_seen: bool,
    picked: Option<String>,
    busy: bool,
    error: Option<String>,
    /// Кнопка «Включить Wi‑Fi» не помогла.
    stuck: bool,
    ask: Option<Power>,
    power_failed: bool,
    english: bool,
    /// Строка ИИ внизу. Её вызывает правый Ctrl, в остальное время главный экран без неё.
    line: bool,
    /// Строку открыло нажатие, которое ещё не кончилось.
    fresh: bool,
    talk: Option<Talk>,
    listening: bool,
    /// Когда нажали правый Ctrl.
    ctrl: Option<Instant>,
    /// Диктовка отменена: клавишу нажали коротко (`true`, нужен разговор) или ради сочетания.
    dropped: Option<bool>,
    /// Коротко нажали, пока разбиралась прошлая фраза: разговор начнётся сразу после неё.
    next: bool,
    voice_note: Option<&'static str>,
    ai: ai::State,
    settings: Option<ai::Settings>,
    apps: Vec<apps::App>,
    listed: Option<std::time::SystemTime>,
    windows: Vec<windows::Window>,
    /// Нажато, окна ещё нет.
    opening: Option<String>,
    failed: Option<String>,
}

fn load_net() -> Task<Message> {
    blocking(Net::load, Message::Net)
}

/// Строки карточки «Компьютер». Пустых не показываем.
fn facts(all: [(&str, &String); 9]) -> Vec<[String; 2]> {
    all.into_iter().filter(|(_, v)| !v.is_empty()).map(|(name, v)| [name.into(), v.clone()]).collect()
}

impl Home {
    pub fn new(strip: Sender<assist::Message>) -> (Home, Task<Message>) {
        let home = Home {
            strip,
            ticks: 0,
            machine: Machine::default(),
            state: State::default(),
            load: 0.0,
            net: Net::default(),
            net_seen: false,
            picked: None,
            busy: false,
            error: None,
            stuck: false,
            ask: None,
            power_failed: false,
            english: false,
            line: false,
            fresh: false,
            talk: None,
            listening: false,
            ctrl: None,
            dropped: None,
            next: false,
            voice_note: None,
            ai: ai::State::Loading,
            settings: None,
            listed: apps::changed(),
            apps: apps::load(),
            windows: vec![],
            opening: None,
            failed: None,
        };
        let start = Task::batch([
            blocking(Machine::load, Message::Machine),
            blocking(State::load, |s| Message::System(Box::new(s))),
            load_net(),
            blocking(ai::state, Message::AiState),
            blocking(|| ai::settings(None), Message::Settings),
        ]);
        (home, start)
    }

    fn at_home(&self) -> bool {
        !self.windows.iter().any(|w| w.active)
    }

    /// Короткое нажатие: разговор ведёт полоска (`assist.rs`), микрофон уже свободен.
    fn converse(&mut self) -> Task<Message> {
        self.voice_note = None;
        let _ = self.strip.send(assist::Message::Call);
        Task::none()
    }

    fn dictated(&mut self, end: Answer) -> Task<Message> {
        match end {
            // Строку правит человек, поэтому живёт она в QML. Новая фраза встаёт после набранного.
            Answer::Text(t) => link::event(Home::NAME, json!({ "insert": t })),
            Answer::Nothing(e) => self.voice_note = Some(e),
            _ => self.voice_note = Some("Удерживайте, пока говорите"),
        }
        Task::none()
    }

    fn connect(&mut self, password: String) -> Task<Message> {
        let Some(ssid) = self.picked.clone() else { return Task::none() };
        if self.busy {
            return Task::none();
        }
        self.busy = true;
        self.error = None;
        let password = (!password.is_empty()).then_some(password);
        let name = ssid.clone();
        blocking(move || net::connect(&ssid, password.as_deref()), move |r| Message::Connected(name, r))
    }

    fn relist(&mut self) {
        // Поставили или удалили программу.
        let changed = apps::changed();
        if changed != self.listed {
            (self.listed, self.apps) = (changed, apps::load());
        }
    }

    fn app(&self, id: &str) -> Option<&apps::App> {
        self.apps.iter().find(|a| a.id == id)
    }

    fn tiles(&self) -> Value {
        let tile = |app: &apps::App| {
            let is = |id: &Option<String>| id.as_ref() == Some(&app.id);
            let (note, tone) = if is(&self.failed) {
                ("Не открылось", "danger")
            } else if is(&self.opening) {
                ("Открываю", "accent")
            } else if self.windows.iter().any(|w| app.owns(&w.app)) {
                ("Открыто", "accent")
            } else {
                (app.note.as_str(), "muted")
            };
            json!({ "id": app.id, "name": app.name, "icon": app.icon, "picture": app.picture, "note": note, "tone": tone, "ready": !is(&self.opening) })
        };
        self.apps.iter().filter(|a| !a.hidden).map(tile).collect()
    }

    /// Главное обещание пробной версии: Windows не тронута.
    fn protection(&self) -> Value {
        let disks = &self.state.others;
        let open: Vec<_> = disks.iter().filter(|d| !d.read_only).collect();
        let (head, note, tone) = if self.state.clock.is_none() {
            ("Проверяю диски", String::new(), "muted")
        } else if disks.is_empty() {
            ("Других дисков не видно", "AgOS работает с флешки.".into(), "accent")
        } else if open.is_empty() {
            let list: Vec<_> = disks.iter().map(|d| format!("{}, {}", d.name, bytes(d.bytes))).collect();
            ("Ваши диски под защитой", format!("AgOS работает с флешки и не может на них писать: {}.", list.join("; ")), "accent")
        } else {
            let list: Vec<_> = open.iter().map(|d| d.name.as_str()).collect();
            ("Диск открыт для записи", format!("AgOS его не использует, но защита не включилась: {}.", list.join("; ")), "danger")
        };
        json!({ "head": head, "note": note, "tone": tone })
    }

    fn network(&self) -> Value {
        let n = &self.net;
        let state = if !n.ready {
            if self.net_seen { "Служба сети не отвечает".into() } else { "Запускаю сеть".into() }
        } else if let Some(w) = n.active() {
            format!("Подключено к «{}»", w.ssid)
        } else if n.cable {
            "Подключено по кабелю".into()
        } else {
            "Нет подключения".to_string()
        };
        let off = n.trouble.as_ref().is_some_and(|t| t.off);
        let note = if let Some(t) = &n.trouble {
            if off && self.stuck { "Включить не получилось. Нажмите клавишу с самолётиком" } else { t.text.as_str() }
        } else if n.ready && !n.has_wifi {
            "Адаптер Wi‑Fi не найден. Подключите кабель или раздайте интернет с телефона по USB."
        } else if n.has_wifi && n.wifi.is_empty() {
            "Ищу сети Wi‑Fi"
        } else {
            ""
        };
        let address = if n.address.is_empty() { String::new() } else { format!("Адрес {}", n.address) };
        json!({ "state": state, "address": address, "note": note, "off": off, "busy": self.busy })
    }

    fn wifi(&self, w: &Wifi) -> Value {
        let picked = self.picked.as_ref() == Some(&w.ssid);
        let note = if w.active {
            "подключено"
        } else if picked && self.busy {
            "подключаюсь"
        } else if w.enterprise {
            "нужен логин, пока не поддержано"
        } else if w.known {
            "знакомая"
        } else {
            ""
        };
        let bars = [0, 30, 55, 75].iter().filter(|at| w.signal > **at).count();
        json!({
            "id": w.ssid,
            "bars": bars,
            "note": note,
            "locked": w.locked,
            "ready": !(w.active || w.enterprise || self.busy),
            "picked": picked,
            // Поле пароля видно, пока он нужен: новая сеть или прежний не подошёл.
            "password": picked && w.locked && !w.active && (!w.known || self.error.is_some()),
            "error": self.error.as_ref().filter(|_| picked),
        })
    }

    /// Подсказка под строкой ввода: пока строка пуста и когда в ней уже есть вопрос.
    fn hint(&self) -> (&'static str, &'static str, &'static str) {
        let both = |note, tone| (note, note, tone);
        if self.listening {
            both("Микрофон включён. Отпустите, когда закончите", "accent")
        } else if self.talk.as_ref().is_some_and(|t| t.released) {
            both("Микрофон выключен, превращаю речь в текст", "muted")
        } else if let Some(e) = self.voice_note {
            both(e, "danger")
        } else if self.ai != ai::State::Ready {
            both(ai::explain(self.ai), "muted")
        } else {
            let web = self.settings.is_some_and(|s| s.web);
            let typed = if web { "Enter отправит вопрос. ИИ на этом компьютере, в интернет уйдёт только то, что нужно искать" } else { "Enter отправит вопрос. ИИ работает на этом компьютере" };
            ("Правый Ctrl: нажать и попросить ИИ, удерживать и диктовать. Речь остаётся здесь", typed, "muted")
        }
    }
}

impl Part for Home {
    type Message = Message;
    const NAME: &'static str = "home";

    fn every(&self) -> Option<Duration> {
        Some(Duration::from_secs(2))
    }

    fn tick() -> Message {
        Message::Tick
    }

    fn press(&self, what: &str, arg: &Value) -> Option<Message> {
        let text = || arg.as_str().map(String::from);
        let power = || if arg == "off" { Power::Off } else { Power::Reboot };
        Some(match what {
            "open" => Message::Open(text()?),
            "visit" => Message::Visit(text().filter(|u| u.starts_with("https://"))?),
            "send" => Message::Send(text()?),
            "clear" => Message::Clear,
            "language" => Message::Language,
            "hold" => if arg == true { Message::Press(Hold::Button) } else { Message::Release(Hold::Button) },
            "ctrl" => Message::Ctrl(arg == true),
            "combo" => Message::Combo,
            "hide" => Message::Hide,
            "lock" => Message::Lock,
            "wifi" => Message::Pick(text()?),
            "connect" => Message::Connect(text()?),
            "cancel" => Message::Cancel,
            "enable" => Message::Enable,
            "power" => Message::Ask(power()),
            "do" => Message::Do(power()),
            "set" => Message::Set(["short=0", "short=1", "web=0", "web=1", "voice=0", "voice=1", "memory=0", "memory=1"].into_iter().find(|s| arg == s)?),
            _ => return None,
        })
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Tick => {
                self.relist();
                // Даты в виджетах, правки `look.json` руками.
                crate::looks::publish();
                self.ticks += 1;
                let state = blocking(State::load, |s| Message::System(Box::new(s)));
                if self.busy || !self.ticks.is_multiple_of(3) {
                    return state;
                }
                // Настройки могла поменять и консоль.
                return Task::batch([state, load_net(), blocking(ai::state, Message::AiState), blocking(|| ai::settings(None), Message::Settings)]);
            }
            Message::System(s) => {
                self.load = s.ticks.load_since(self.state.ticks);
                self.state = *s;
            }
            Message::Net(n) => {
                self.net_seen |= n.ready;
                self.stuck &= n.trouble.is_some();
                self.net = n;
            }
            Message::Machine(m) => self.machine = m,
            Message::Pick(ssid) => {
                self.error = None;
                let direct = self.net.wifi.iter().any(|w| w.ssid == ssid && (w.known || !w.locked));
                self.picked = Some(ssid);
                if direct {
                    return self.connect(String::new());
                }
            }
            Message::Connect(password) => return self.connect(password),
            Message::Connected(ssid, result) => {
                self.busy = false;
                match result {
                    Ok(()) => self.picked = None,
                    Err(e) if self.picked.as_ref() == Some(&ssid) => self.error = Some(e),
                    Err(_) => {}
                }
                return load_net();
            }
            Message::Enable => {
                self.busy = true;
                self.stuck = false;
                return blocking(net::enable, Message::Enabled);
            }
            Message::Enabled(ok) => {
                self.busy = false;
                self.stuck = !ok;
                return load_net();
            }
            Message::Cancel => {
                self.picked = None;
                self.error = None;
                self.ask = None;
            }
            Message::Ask(p) => {
                self.power_failed = false;
                self.ask = Some(p);
            }
            Message::Do(p) => {
                let cmd = if p == Power::Off { "/sbin/poweroff" } else { "/sbin/reboot" };
                return blocking(move || std::process::Command::new("doas").args(["-n", cmd]).status().is_ok_and(|s| s.success()), |ok| if ok { Message::Cancel } else { Message::PowerFailed });
            }
            Message::PowerFailed => {
                self.ask = None;
                self.power_failed = true;
            }
            Message::Show => self.line = self.at_home(),
            Message::Hide => self.line = false,
            Message::Lock => crate::desk::lock(),
            Message::Clear => self.voice_note = None,
            Message::AiState(s) => self.ai = s,
            Message::Settings(s) => self.settings = s,
            Message::Set(change) => return blocking(move || ai::settings(Some(change)), Message::Settings),
            Message::Send(line) => {
                let question = line.trim().to_string();
                // Пока ИИ не готов, вопрос остаётся в строке.
                // Без модели быстрые команды всё равно работают.
                if question.is_empty() || !matches!(self.ai, ai::State::Ready | ai::State::Off) {
                    return Task::none();
                }
                self.voice_note = None;
                link::event(Home::NAME, json!({ "sent": line }));
                let _ = self.strip.send(assist::Message::Typed(question));
            }
            Message::Windows(list) => {
                if self.opening.as_ref().and_then(|id| self.app(id)).is_some_and(|a| list.iter().any(|w| a.owns(&w.app))) {
                    self.opening = None;
                }
                // Набранное остаётся в строке до следующего вызова. Новое окно в labwc не станет активным,
                // пока строка держит клавиатуру, поэтому его видно по числу окон.
                let opened = list.len() > self.windows.len();
                self.windows = list;
                self.line &= self.at_home() && !opened;
            }
            Message::Open(id) => {
                self.failed = None;
                let Some(app) = self.app(&id).cloned() else { return Task::none() };
                if windows::show(|w| app.owns(&w.app)) {
                    return Task::none();
                }
                self.opening = Some(id.clone());
                return blocking(move || apps::run(&app, None), move |ok| Message::Ended(id, ok));
            }
            Message::Visit(url) => {
                return blocking(move || crate::desk::launch("agos-browser", Some(&url)).is_ok(), |ok| Message::Ended("agos-browser".into(), ok));
            }
            Message::Ended(id, ok) => {
                // Вторая копия могла передать просьбу первой и сразу закончиться.
                if self.opening.as_ref() == Some(&id) {
                    self.opening = None;
                    self.failed = (!ok).then_some(id);
                }
            }
            Message::Language => self.english = !self.english,
            Message::Ctrl(true) => {
                self.ctrl = Some(Instant::now());
                if self.at_home() {
                    self.fresh = !self.line;
                    self.line = true;
                    return self.update(Message::Press(Hold::Key));
                }
            }
            Message::Ctrl(false) => return self.update(Message::Release(Hold::Key)),
            Message::Press(hold) => {
                // Пока разбирается прошлая фраза, новую не начинаем.
                if self.talk.is_some() {
                    return Task::none();
                }
                self.dropped = None;
                match Talk::start(hold, self.english) {
                    Ok(talk) => {
                        let lines = talk.lines();
                        self.talk = Some(talk);
                        self.voice_note = None;
                        return blocking(move || voice::next(lines), Message::Voice);
                    }
                    Err(e) => self.voice_note = Some(e),
                }
            }
            Message::Combo => {
                if self.ctrl.take().is_none() {
                    return Task::none();
                }
                self.next = false;
                if std::mem::take(&mut self.fresh) {
                    self.line = false;
                }
                // Уже сказанную фразу сочетание не отменяет.
                self.dropped = self.talk.as_ref().is_some_and(|t| !t.released).then_some(false);
                if let Some(talk) = self.talk.as_mut().filter(|t| !t.released) {
                    talk.cancel();
                    self.listening = false;
                }
            }
            Message::Release(hold) => {
                if hold == Hold::Key {
                    // Сочетание вроде Ctrl+C уже забрало нажатие.
                    let Some(held) = self.ctrl.take() else { return Task::none() };
                    // Над приложением диктовать некуда, поэтому и долгое нажатие начинает разговор.
                    let tap = held.elapsed() < voice::TAP || !self.at_home();
                    match &self.talk {
                        // Прошлая фраза ещё разбирается, микрофон освободится сам.
                        Some(talk) if talk.released => self.next |= tap,
                        Some(_) => self.dropped = tap.then_some(true),
                        None if tap => return self.converse(),
                        None => {}
                    }
                }
                if let Some(talk) = &mut self.talk {
                    talk.release(hold);
                    self.listening &= !talk.released;
                }
            }
            Message::Voice(Answer::Listening) => {
                let Some(talk) = &self.talk else { return Task::none() };
                self.listening = !talk.released;
                let lines = talk.lines();
                return blocking(move || voice::next(lines), Message::Voice);
            }
            Message::Voice(end) => {
                self.talk = None;
                self.listening = false;
                let next = std::mem::take(&mut self.next);
                match (end, self.dropped.take()) {
                    (_, Some(false)) => {}
                    (Answer::Cancelled | Answer::Nothing(_), Some(true)) => return self.converse(),
                    (end, _) if next => return Task::batch([self.dictated(end), self.converse()]),
                    (end, _) => return self.dictated(end),
                }
            }
        }
        Task::none()
    }

    fn view(&self) -> Value {
        let of = |u: system::Usage| format!("{} из {}", bytes(u.used), bytes(u.total));
        let ring = |id: &str, share: f32, note: String| json!({ "id": id, "share": (share.clamp(0.0, 1.0) * 100.0).round() / 100.0, "note": note });
        let m = &self.machine;
        let mut status = vec![format!("AgOS, {}", m.version)];
        if let Some(b) = self.state.battery {
            status.push(format!("Батарея {}%{}", b.percent, if b.charging { ", от сети" } else { "" }));
        }
        status.push(format!("Включён {}", uptime(self.state.uptime_min)));
        let (hint, typed, tone) = self.hint();
        let talk = if self.listening { "listening" } else if self.talk.as_ref().is_some_and(|t| t.released) { "thinking" } else { "" };
        json!({
            "time": self.state.clock.map_or("--:--".into(), |c| c.time()),
            "date": self.state.clock.map_or(String::new(), |c| c.date()),
            "status": status,
            "apps": self.tiles(),
            "protection": self.protection(),
            "rings": [
                ring("Процессор", self.load, "нагрузка сейчас".into()),
                ring("Память", self.state.memory.share(), of(self.state.memory)),
                ring("Флешка", self.state.disk.share(), of(self.state.disk)),
            ],
            "facts": facts([
                ("Модель", &m.model),
                ("Процессор", &m.cpu),
                ("Видео", &m.graphics),
                ("Экран рисует", &m.painter),
                ("Драйвер", &m.driver),
                ("Диск системы", &m.system),
                ("Wi‑Fi", &m.wifi),
                ("Звук", &m.sound),
                ("Ядро", &format!("Linux {}", m.kernel)),
            ]),
            "net": self.network(),
            "wifi": self.net.wifi.iter().map(|w| self.wifi(w)).collect::<Vec<_>>(),
            "busy": self.busy,
            "ask": match self.ask { Some(Power::Off) => "off", Some(Power::Reboot) => "reboot", None => "" },
            "powerFailed": self.power_failed,
            "english": self.english,
            "talk": talk,
            "line": self.line,
            "talking": self.talk.is_some(),
            "hint": hint,
            "hintTyped": typed,
            "hintTone": tone,
            "ready": matches!(self.ai, ai::State::Ready | ai::State::Off),
            "settings": self.settings.map(|s| json!({ "short": s.short, "web": s.web, "voice": s.voice, "memory": s.memory })),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    fn window(app: &str, active: bool) -> windows::Window {
        windows::Window { id: wayland_client::backend::ObjectId::null(), app: app.into(), title: String::new(), active, full: false, max: false }
    }

    #[test]
    fn right_ctrl_over_an_app_starts_a_talk_but_a_combo_does_not() {
        let (strip, asked) = channel();
        let (mut home, _) = Home::new(strip);
        let _ = home.update(Message::Windows(vec![window("files", true)]));
        let calls = |home: &mut Home, messages: Vec<Message>| {
            messages.into_iter().for_each(|m| drop(home.update(m)));
            asked.try_iter().count()
        };
        assert_eq!(calls(&mut home, vec![Message::Ctrl(true), Message::Ctrl(false)]), 1);
        assert_eq!(calls(&mut home, vec![Message::Ctrl(true), Message::Combo, Message::Ctrl(false)]), 0);
        // Левый Ctrl с буквой к правому отношения не имеет.
        assert_eq!(calls(&mut home, vec![Message::Combo, Message::Ctrl(false)]), 0);
    }

    #[test]
    fn the_line_comes_with_right_ctrl_and_leaves_with_a_window() {
        let (mut home, _) = Home::new(channel().0);
        let _ = home.update(Message::Windows(vec![]));
        assert!(!home.line);
        let _ = home.update(Message::Ctrl(true));
        assert!(home.line);
        let _ = home.update(Message::Combo);
        assert!(!home.line);
        for m in [Message::Show, Message::Ctrl(true), Message::Combo] {
            let _ = home.update(m);
        }
        assert!(home.line, "строка была открыта до сочетания");
        let _ = home.update(Message::Windows(vec![window("files", true)]));
        assert!(!home.line);
        let _ = home.update(Message::Ctrl(true));
        assert!(!home.line, "над приложением строки нет");
    }

    #[test]
    fn a_question_waits_until_the_ai_is_ready() {
        let (strip, asked) = channel();
        let (mut home, _) = Home::new(strip);
        let _ = home.update(Message::Send("Привет".into()));
        assert_eq!(asked.try_iter().count(), 0);
        let _ = home.update(Message::AiState(ai::State::Ready));
        let _ = home.update(Message::Send(" Привет ".into()));
        assert!(matches!(asked.try_recv(), Ok(assist::Message::Typed(q)) if q == "Привет"));
    }

    #[test]
    fn unknown_words_from_the_screen_are_ignored() {
        let (home, _) = Home::new(channel().0);
        assert!(home.press("set", &json!("web=0")).is_some());
        for (what, arg) in [("set", json!("rm -rf")), ("open", json!(1)), ("пляши", Value::Null)] {
            assert!(home.press(what, &arg).is_none(), "{what}");
        }
    }
}
