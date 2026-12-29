//! Голос поверх приложений: `agos-shell assist`. Полоска внизу экрана слушает, выполняет и показывает ответ.
//!
//! Правый Ctrl, Super+Пробел или микрофон на полосе включают запись. Конец фразы слышно самим, и просьба сразу
//! уходит ИИ. После короткого ответа полоска слушает ещё: разговор идёт без рук, пока человек не
//! замолчит или не скажет «хватит». Когда компьютер сам что-то играет, продолжения нет:
//! видео на сайте не должно отдавать команды. Клавиатуру полоска себе не берёт: человек продолжает печатать в приложении.
//! Сюда же приходит вопрос, набранный на домашнем экране.
//! Здесь же звонит будильник, а `desk.rs` открывает программы по просьбе службы инструментов.

use crate::ai::{self, Piece};
use crate::desk::{self, Ring};
use crate::say::Speech;
use crate::sound::{self, Bell};
use crate::voice::{self, Answer, Hold};
use crate::blocking;
use agos_shell::ui::{self, ACCENT, ICON, Look, MUTED, RED, SMALL, TEXT, TOUCH, label, press};
use agos_shell::windows;
use iced::futures::channel::mpsc::{UnboundedReceiver, unbounded};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length, Padding, Subscription, Task, border, time, window};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};
use iced_layershell::{daemon, to_layer_message};
use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const ALARM: (u32, u32) = (480, 236);
/// Полоска во всю ширину, как верхняя: высота с одной строкой ответа и сколько строк видно без прокрутки.
/// Скруглить её нельзя: программная отрисовка не умеет прозрачных углов.
const HEIGHT: u32 = 60;
const WIDTH: f32 = 1080.0;
const LINES: usize = 6;
/// Столько букв ответа помещается в строку. Ошибка не страшна: лишнее прокручивается.
const LETTERS: usize = 90;
/// На домашнем экране полоска встаёт прямо над строкой ввода.
const ABOVE_LINE: i32 = 113;
/// Ответ сам уходит с экрана, когда его успели прочесть: приложение под ним нужно человеку.
const STAY: Duration = Duration::from_secs(7);
const LETTER: Duration = Duration::from_millis(60);
const SHORT: usize = 160;
/// Дольше разговор сам не продолжается: про открытый микрофон могли забыть.
const TURNS: usize = 20;
const SNOOZE: Duration = Duration::from_secs(600);
/// Быстрее человек второй раз не нажимает: это одна и та же просьба.
const TWICE: Duration = Duration::from_millis(250);

fn socket() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("agos-assist.sock"))
}

/// Нажали клавишу или микрофон на полосе. Само подключение и есть просьба.
pub fn call() -> bool {
    socket().is_some_and(|p| UnixStream::connect(p).is_ok())
}

/// Вопрос, набранный руками.
pub fn ask(question: &str) -> bool {
    socket().is_some_and(|p| UnixStream::connect(p).and_then(|mut s| s.write_all(question.as_bytes())).is_ok())
}

#[to_layer_message(multi)]
#[derive(Clone, Debug)]
enum Message {
    Call,
    Typed(String),
    /// Тот же вопрос, но с поиском в интернете.
    Find(String),
    Windows,
    Voice(Answer),
    Ai(Piece),
    /// Источник ответа, который человек нажал.
    Visit(String),
    Cancel,
    Close,
    Ring(Ring),
    Silence,
    Later,
    Tick,
}

#[derive(Default)]
enum Stage {
    #[default]
    Idle,
    /// Микрофон открыт или речь ещё разбирается.
    Listening(voice::Talk),
    Answering(ai::Talk),
    /// Ответ готов, его договаривает голос. Микрофон закрыт: он услышал бы сам компьютер.
    Speaking(ai::Talk),
    Failed(&'static str),
}

#[derive(Default)]
struct Assist {
    stage: Stage,
    panel: Option<window::Id>,
    until: Option<Instant>,
    called: Option<Instant>,
    /// Где и какого размера полоска сейчас.
    place: Option<Place>,
    /// Вопрос набран руками: слушать после ответа незачем, и прочтёт его человек сам.
    typed: bool,
    speech: Option<Speech>,
    /// Можно ли предложить поиск: он включён в настройках.
    web: bool,
    /// Ответ, после которого полоска слушает дальше.
    said: Option<String>,
    /// Сколько просьб подряд сказано без нажатия.
    turns: usize,
    ring: Option<(Ring, Option<Bell>)>,
    bell: Option<window::Id>,
    later: Vec<(Instant, Ring)>,
}

/// Просьбы снаружи: клавиша и звонки.
fn outside() -> UnboundedReceiver<Message> {
    let (tx, rx) = unbounded();
    let rings = tx.clone();
    desk::serve(move |r| rings.unbounded_send(Message::Ring(r)).is_ok());
    std::thread::spawn(move || {
        let Some(path) = socket() else { return };
        let _ = std::fs::remove_file(&path);
        let Ok(l) = UnixListener::bind(path) else { return };
        while let Ok((s, _)) = l.accept() {
            let mut typed = String::new();
            let _ = s.set_read_timeout(Some(Duration::from_secs(1)));
            let _ = s.take(20_000).read_to_string(&mut typed);
            if tx.unbounded_send(if typed.trim().is_empty() { Message::Call } else { Message::Typed(typed.trim().into()) }).is_err() {
                break;
            }
        }
    });
    rx
}

/// Размер, отступ снизу и слой полоски.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Place {
    height: u32,
    below: i32,
    layer: Layer,
}

fn surface(layer: Layer, anchor: Anchor, size: (u32, u32), below: i32) -> NewLayerShellSettings {
    NewLayerShellSettings {
        size: Some(size),
        layer,
        anchor,
        exclusive_zone: Some(0),
        margin: Some((0, 0, below, 0)),
        keyboard_interactivity: KeyboardInteractivity::None,
        output_option: OutputOption::Active,
        events_transparent: false,
        namespace: Some("agos-assist".into()),
    }
}

fn hide(place: &mut Option<window::Id>) -> Task<Message> {
    place.take().map_or_else(Task::none, |id| Task::done(Message::RemoveWindow(id)))
}

/// Окно перед человеком. Домашний экран тоже окно.
fn front() -> Option<windows::Window> {
    windows::list().into_iter().find(|w| w.active)
}

/// Сколько строк займёт ответ.
fn lines(text: &str) -> usize {
    text.trim().lines().map(|l| l.chars().count().div_ceil(LETTERS).max(1)).sum::<usize>().max(1)
}

impl Assist {
    fn update(&mut self, message: Message) -> Task<Message> {
        let task = self.act(message);
        Task::batch([task, self.settle()])
    }

    /// Ставит полоску туда, где ей сейчас место: ответ растёт, окна меняются.
    fn settle(&mut self) -> Task<Message> {
        if matches!(self.stage, Stage::Idle) {
            self.place = None;
            return hide(&mut self.panel);
        }
        let front = front();
        let want = Place {
            height: self.height(),
            below: if front.as_ref().is_some_and(|w| w.app == windows::HOME) { ABOVE_LINE } else { 0 },
            // Окно на весь экран закрывает обычный слой. В остальное время полоска ниже вопроса о правах.
            layer: if front.is_some_and(|w| w.full) { Layer::Overlay } else { Layer::Top },
        };
        let had = self.place.replace(want);
        let (Some(id), Some(had)) = (self.panel, had) else {
            let id = window::Id::unique();
            self.panel = Some(id);
            return Task::done(Message::NewLayerShell { settings: surface(want.layer, Anchor::Bottom | Anchor::Left | Anchor::Right, (0, want.height), want.below), id });
        };
        let mut all = vec![];
        if had.height != want.height {
            all.push(Task::done(Message::SizeChange { id, size: (0, want.height) }));
        }
        if had.below != want.below {
            all.push(Task::done(Message::MarginChange { id, margin: (0, 0, want.below, 0) }));
        }
        if had.layer != want.layer {
            all.push(Task::done(Message::LayerChange { id, layer: want.layer }));
        }
        Task::batch(all)
    }

    fn height(&self) -> u32 {
        let (text, links) = match &self.stage {
            Stage::Answering(talk) | Stage::Speaking(talk) => {
                let (text, sources) = ai::sources(&talk.answer);
                (talk.error.unwrap_or(text), !sources.is_empty() || self.can_find(talk))
            }
            _ => (self.said.as_deref().unwrap_or(""), false),
        };
        HEIGHT + (lines(text).min(LINES) as u32 - 1) * 21 + if links { 46 } else { 0 }
    }

    /// Ответ по памяти можно перепроверить: модель маленькая и в фактах ошибается.
    fn can_find(&self, talk: &ai::Talk) -> bool {
        self.web && self.typed && !talk.running() && talk.error.is_none() && ai::sources(&talk.answer).1.is_empty() && talk.answer.chars().count() > SHORT
    }

    /// Прежний ответ больше не нужен: соединение закрывается, модель и голос замолкают.
    fn think(&mut self, question: String, find: bool) -> Task<Message> {
        let front = front().map_or(String::new(), |w| w.app);
        self.until = None;
        self.said = None;
        self.speech = if self.typed { None } else { Speech::start() };
        let (talk, answer) = ai::Talk::start(question, find, &front);
        self.stage = Stage::Answering(talk);
        answer.map(Message::Ai)
    }

    /// Ответ показан и договорён: слушать дальше или уйти с экрана.
    fn go_on(&mut self) -> Task<Message> {
        self.speech = None;
        let stage = std::mem::take(&mut self.stage);
        let (Stage::Answering(talk) | Stage::Speaking(talk)) = stage else { return Task::none() };
        let short = talk.error.is_none() && talk.answer.chars().count() <= SHORT;
        let quiet = self.ring.as_ref().is_none_or(|r| r.1.is_none()) && !sound::playing();
        if short && !self.typed && self.turns < TURNS && quiet && let Ok(next) = voice::Talk::free() {
            self.turns += 1;
            self.said = Some(result(&talk.answer));
            self.stage = Stage::Listening(next);
            return self.listen();
        }
        self.until = Some(Instant::now() + STAY + LETTER * talk.answer.chars().count() as u32);
        self.stage = Stage::Answering(talk);
        Task::none()
    }

    fn act(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Call => {
                if self.called.replace(Instant::now()).is_some_and(|t| t.elapsed() < TWICE) {
                    return Task::none();
                }
                self.until = None;
                if let Stage::Listening(talk) = &mut self.stage {
                    talk.release(Hold::Button);
                    return Task::none();
                }
                self.said = None;
                self.speech = None;
                self.typed = false;
                self.turns = 0;
                // Звонок мешал бы слушать. Окно будильника остаётся.
                if let Some((_, bell)) = &mut self.ring {
                    *bell = None;
                }
                // Прежний ответ больше не нужен: соединение закрывается, модель замолкает.
                self.stage = match voice::Talk::free() {
                    Ok(talk) => Stage::Listening(talk),
                    Err(e) => Stage::Failed(e),
                };
                return self.listen();
            }
            Message::Typed(question) => {
                self.typed = true;
                self.web = ai::settings(None).is_some_and(|s| s.web);
                return self.think(question, false);
            }
            Message::Find(question) => return self.think(question, true),
            // Место полоски пересчитает `settle`.
            Message::Windows => {}
            Message::Voice(answer) => {
                let Stage::Listening(talk) = &mut self.stage else { return Task::none() };
                match answer {
                    Answer::Listening => return self.listen(),
                    Answer::Heard => {
                        talk.released = true;
                        return self.listen();
                    }
                    Answer::Text(t) => {
                        match word(&t, self.ring.is_some()) {
                            Some(Word::Enough) if self.ring.is_none() => return self.close(),
                            Some(Word::Enough) => return Task::batch([self.close(), Task::done(Message::Silence)]),
                            Some(Word::Later) => return Task::batch([self.close(), Task::done(Message::Later)]),
                            None => {}
                        }
                        return self.think(t, false);
                    }
                    // Продолжения не последовало: разговор окончен.
                    Answer::Nothing(_) if self.said.is_some() => return self.close(),
                    Answer::Nothing(e) => {
                        self.stage = Stage::Failed(e);
                        self.until = Some(Instant::now() + STAY);
                    }
                    Answer::Cancelled => return self.close(),
                }
            }
            Message::Ai(piece) => {
                let Stage::Answering(talk) = &mut self.stage else { return Task::none() };
                if let (Some(speech), Piece::Text(t)) = (&mut self.speech, &piece) {
                    speech.push(t);
                }
                talk.hear(piece);
                if !talk.running() {
                    if let Some(speech) = &mut self.speech {
                        speech.finish();
                        if talk.error.is_none() && speech.speaking() {
                            let Stage::Answering(talk) = std::mem::take(&mut self.stage) else { return Task::none() };
                            self.stage = Stage::Speaking(talk);
                            return Task::none();
                        }
                    }
                    return self.go_on();
                }
            }
            Message::Visit(url) => {
                std::thread::spawn(move || desk::launch("agos-browser", Some(&url)));
                return self.close();
            }
            Message::Cancel => {
                if let Stage::Listening(talk) = &mut self.stage {
                    talk.cancel();
                }
                return self.close();
            }
            Message::Close => return self.close(),
            Message::Ring(ring) => {
                let quiet = if self.said.is_some() { self.close() } else { Task::none() };
                // Опоздавший будильник молчит: человек только что включил компьютер.
                let bell = (!ring.late).then(|| Bell::start(&ring.card));
                self.ring = Some((ring, bell));
                // Звонок важнее ответа, который ещё звучит.
                self.speech = None;
                if self.bell.is_some() {
                    return quiet;
                }
                let id = window::Id::unique();
                self.bell = Some(id);
                return Task::batch([quiet, Task::done(Message::NewLayerShell { settings: surface(Layer::Overlay, Anchor::Top | Anchor::Left, ALARM, 0), id })]);
            }
            Message::Silence => {
                self.ring = None;
                return hide(&mut self.bell);
            }
            Message::Later => {
                if let Some((ring, _)) = self.ring.take() {
                    self.later.push((Instant::now() + SNOOZE, ring));
                }
                return hide(&mut self.bell);
            }
            Message::Tick => {
                if matches!(self.stage, Stage::Speaking(_)) && !self.speech.as_ref().is_some_and(Speech::speaking) {
                    return self.go_on();
                }
                if self.said.is_some() && sound::playing() {
                    return self.close();
                }
                if self.until.is_some_and(|t| t <= Instant::now()) {
                    return self.close();
                }
                if let Some(i) = self.later.iter().position(|l| l.0 <= Instant::now()) {
                    let ring = self.later.remove(i).1;
                    return Task::done(Message::Ring(ring));
                }
            }
            _ => {}
        }
        Task::none()
    }

    fn listen(&self) -> Task<Message> {
        let Stage::Listening(talk) = &self.stage else { return Task::none() };
        let lines = talk.lines();
        blocking(move || voice::next(lines), Message::Voice)
    }

    fn close(&mut self) -> Task<Message> {
        self.stage = Stage::Idle;
        self.until = None;
        self.said = None;
        self.speech = None;
        Task::none()
    }

    fn subscription(&self) -> Subscription<Message> {
        // Список окон нужен и `desk.rs`.
        let mut all = vec![Subscription::run(outside), Subscription::run(windows::watch).map(|_| Message::Windows)];
        if matches!(self.stage, Stage::Speaking(_)) {
            all.push(time::every(Duration::from_millis(150)).map(|_| Message::Tick));
        }
        if self.until.is_some() || self.said.is_some() || !self.later.is_empty() {
            all.push(time::every(Duration::from_millis(500)).map(|_| Message::Tick));
        }
        Subscription::batch(all)
    }

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if Some(id) == self.bell { self.alarm() } else { self.strip() }
    }

    fn strip(&self) -> Element<'_, Message> {
        let part = |s, color| text(s).size(ui::BODY).font(ui::REGULAR).color(color);
        // Слева что происходит, посередине слова, справа одна кнопка.
        let (state, color, words, stop): (_, _, Element<'_, Message>, _) = match &self.stage {
            Stage::Idle => return Space::new().into(),
            Stage::Listening(talk) if !talk.released => (
                "Слушаю",
                ACCENT,
                match &self.said {
                    Some(said) => part(said.as_str(), TEXT).into(),
                    None => part("Скажите, что сделать: «Открой ютуб», «Прокрути вниз»", MUTED).into(),
                },
                Message::Cancel,
            ),
            Stage::Listening(_) => ("Разбираю", MUTED, part("Превращаю речь в текст", MUTED).into(), Message::Cancel),
            Stage::Answering(talk) if talk.answer.is_empty() && talk.error.is_none() => ("Думаю", ACCENT, part(talk.question.as_str(), TEXT).into(), Message::Close),
            Stage::Answering(talk) | Stage::Speaking(talk) => {
                let answer = ai::sources(&talk.answer).0;
                let said = match talk.error {
                    Some(e) => part(e, RED),
                    None => part(answer.trim(), TEXT),
                };
                let question = container(text(talk.question.as_str()).size(SMALL).font(ui::REGULAR).color(MUTED).wrapping(text::Wrapping::None)).height(18).clip(true);
                let state = if matches!(self.stage, Stage::Speaking(_)) { "Говорю" } else if talk.running() { "Отвечаю" } else { "Ответ" };
                (state, ACCENT, column![question, said].spacing(3).into(), Message::Close)
            }
            Stage::Failed(e) => ("Не вышло", RED, part(e, TEXT).into(), Message::Close),
        };
        let words = scrollable(container(words).padding(Padding::ZERO.right(10)).width(Length::Fill)).direction(ui::thin()).height(Length::Shrink).anchor_bottom();
        let state = row![ui::icon("mic", ICON, color), text(state).size(SMALL).font(ui::MEDIUM).color(color)].spacing(10).align_y(Alignment::Center);
        let close = press(container(ui::icon("close", ICON, MUTED)).center(TOUCH), Look::Row { selected: false }, Some(stop)).padding(0);
        let line = row![container(state).width(124), container(words).width(Length::Fill).center_y(Length::Fill), close].spacing(12).align_y(Alignment::Center).height(Length::Fill);
        let mut all = column![line].spacing(4);
        if let Stage::Answering(talk) | Stage::Speaking(talk) = &self.stage {
            let chip = |s, message| press(text(s).size(SMALL).font(ui::BOLD).color(ACCENT), Look::Row { selected: false }, Some(message)).padding([11, 12]);
            let links = ai::sources(&talk.answer).1;
            if !links.is_empty() {
                all = all.push(container(row(links.into_iter().map(|(_, url)| chip(ai::site(url), Message::Visit(url.into())).into())).spacing(4)).height(42).clip(true).padding(Padding::ZERO.left(124)));
            } else if self.can_find(talk) {
                all = all.push(container(chip("Найти в интернете", Message::Find(talk.question.clone()))).padding(Padding::ZERO.left(124)));
            }
        }
        let edge = container(Space::new()).width(Length::Fill).height(1).style(|_| container::background(ui::EDGE));
        let inner = container(container(all).max_width(WIDTH)).padding([7, 20]).center_x(Length::Fill).height(Length::Fill);
        container(column![edge, inner]).width(Length::Fill).height(Length::Fill).style(|_| container::background(ui::BAR)).into()
    }

    fn alarm(&self) -> Element<'_, Message> {
        let Some((ring, _)) = &self.ring else { return Space::new().into() };
        let title = if ring.late { "Будильник пропущен: компьютер был выключен" } else { "Будильник" };
        let mut body = column![text(ring.time.as_str()).size(44).font(ui::LIGHT).color(TEXT)].spacing(4);
        if !ring.text.is_empty() {
            body = body.push(ui::body(ring.text.as_str()));
        }
        let mut buttons = row![press(label(if ring.late { "Понятно" } else { "Выключить" }), Look::Accent, Some(Message::Silence))].spacing(8);
        if !ring.late {
            buttons = buttons.push(press(label("Через 10 минут"), Look::Glass, Some(Message::Later)));
        }
        frame(text(title).size(ui::SMALL).font(ui::MEDIUM).color(ACCENT).into(), body.into(), buttons.into())
    }
}

#[derive(Debug, PartialEq)]
enum Word {
    Enough,
    Later,
}

/// Ответ без вопроса о правах: на него уже ответили.
fn result(answer: &str) -> String {
    answer.trim().lines().filter(|l| !l.ends_with("Жду вашего ответа")).collect::<Vec<_>>().join("\n")
}

/// Слова для самой полоски: до ИИ они не доходят. Пока звонит будильник, они о нём.
fn word(said: &str, ringing: bool) -> Option<Word> {
    let said = crate::apps::plain(said);
    let said: Vec<&str> = said.iter().map(String::as_str).filter(|w| !["все", "будильник", "звонок", "пожалуйста", "его"].contains(w)).collect();
    match said[..] {
        ["хватит" | "стоп" | "спасибо" | "достаточно"] | ["хватит" | "стоп", "спасибо"] => Some(Word::Enough),
        ["выключи" | "отключи" | "заткнись" | "тихо" | "встаю" | "проснулся" | "проснулась"] | ["я", "встаю" | "проснулся" | "проснулась"] if ringing => Some(Word::Enough),
        ["отложи" | "позже" | "попозже"] | ["еще", "десять" | "10", "минут"] | ["отложи", "на", "десять" | "10", "минут"] | ["через", "десять" | "10", "минут"] if ringing => Some(Word::Later),
        _ => None,
    }
}

fn frame<'a>(head: Element<'a, Message>, body: Element<'a, Message>, buttons: Element<'a, Message>) -> Element<'a, Message> {
    let inner = column![head, container(body).height(Length::Fill), buttons].spacing(12);
    container(inner)
        .padding(20)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| container::Style { background: Some(ui::SURFACE.into()), border: border::width(1).color(ui::EDGE), ..container::Style::default() })
        .into()
}

pub fn run() -> Result<(), iced_layershell::Error> {
    daemon(Assist::default, || "agos-assist".to_string(), Assist::update, Assist::view)
        .subscription(Assist::subscription)
        .theme(|_: &Assist, _| ui::theme())
        .style(|_, _| iced::theme::Style { background_color: Color::TRANSPARENT, text_color: TEXT })
        .settings(Settings {
            id: Some("agos-assist".into()),
            fonts: ui::FONTS.into_iter().map(Into::into).collect(),
            default_font: ui::REGULAR,
            layer_settings: LayerShellSettings { start_mode: StartMode::Background, ..LayerShellSettings::default() },
            ..Settings::default()
        })
        .run()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_answers_take_more_lines() {
        assert_eq!(result("Нажать «Удалить». Жду вашего ответа\nГотово. Нажато «Удалить»\n"), "Готово. Нажато «Удалить»");
        assert_eq!(lines(""), 1);
        assert_eq!(lines("Готово. Сайт открыт\n"), 1);
        assert_eq!(lines("раз\nдва\n\nтри"), 4);
        assert_eq!(lines(&"я".repeat(LETTERS + 1)), 2);
    }

    #[test]
    fn strip_words() {
        for (said, ringing, want) in [
            ("Хватит.", false, Some(Word::Enough)),
            ("Всё, спасибо!", false, Some(Word::Enough)),
            ("Выключи будильник.", true, Some(Word::Enough)),
            ("Выключи будильник.", false, None),
            ("Отложи на 10 минут", true, Some(Word::Later)),
            ("Ещё десять минут", true, Some(Word::Later)),
            ("Отложи", false, None),
            ("Открой браузер", true, None),
            ("Напечатай спасибо", false, None),
        ] {
            assert_eq!(word(said, ringing), want, "{said}");
        }
    }
}
