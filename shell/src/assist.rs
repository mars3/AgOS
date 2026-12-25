//! Голос поверх приложений: `agos-shell assist`. Панель под полосой слушает, выполняет и показывает ответ.
//!
//! Правый Ctrl, Super+Пробел или микрофон на полосе включают запись. Конец фразы слышно самим, и просьба сразу
//! уходит ИИ. После короткого ответа панель слушает ещё: разговор идёт без рук, пока человек не
//! замолчит или не скажет «хватит». Когда компьютер сам что-то играет, продолжения нет:
//! видео на сайте не должно отдавать команды. Клавиатуру панель себе не берёт: человек продолжает печатать в приложении.
//! Здесь же звонит будильник, а `desk.rs` открывает программы по просьбе службы инструментов.

use crate::ai::{self, Piece};
use crate::desk::{self, Ring};
use crate::sound::{self, Bell};
use crate::voice::{self, Answer, Hold};
use crate::blocking;
use agos_shell::ui::{self, ACCENT, Look, MUTED, RED, TEXT, label, press, small};
use agos_shell::windows;
use iced::futures::channel::mpsc::{UnboundedReceiver, unbounded};
use iced::widget::{Space, column, container, row, scrollable, text};
use iced::{Alignment, Color, Element, Length, Padding, Subscription, Task, border, time, window};
use iced_layershell::reexport::{Anchor, KeyboardInteractivity, Layer, NewLayerShellSettings, OutputOption};
use iced_layershell::settings::{LayerShellSettings, Settings, StartMode};
use iced_layershell::{daemon, to_layer_message};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::time::{Duration, Instant};

const SIZE: (u32, u32) = (480, 236);
/// Короткий ответ сам уходит с экрана, длинный ждёт, пока его прочтут.
const STAY: Duration = Duration::from_secs(7);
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

#[to_layer_message(multi)]
#[derive(Clone, Debug)]
enum Message {
    Call,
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
    Failed(&'static str),
}

#[derive(Default)]
struct Assist {
    stage: Stage,
    panel: Option<window::Id>,
    until: Option<Instant>,
    called: Option<Instant>,
    /// Ответ, после которого панель слушает дальше.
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
        while l.accept().is_ok() && tx.unbounded_send(Message::Call).is_ok() {}
    });
    rx
}

/// Панель справа под микрофоном, будильник слева: друг друга они не закрывают.
fn surface(layer: Layer) -> NewLayerShellSettings {
    let side = if layer == Layer::Overlay { Anchor::Left } else { Anchor::Right };
    NewLayerShellSettings {
        size: Some(SIZE),
        layer,
        anchor: Anchor::Top | side,
        exclusive_zone: Some(0),
        margin: None,
        keyboard_interactivity: KeyboardInteractivity::None,
        output_option: OutputOption::Active,
        events_transparent: false,
        namespace: Some("agos-assist".into()),
    }
}

/// Показывает поверхность, если её ещё нет.
fn show(place: &mut Option<window::Id>, layer: Layer) -> Task<Message> {
    if place.is_some() {
        return Task::none();
    }
    let id = window::Id::unique();
    *place = Some(id);
    Task::done(Message::NewLayerShell { settings: surface(layer), id })
}

fn hide(place: &mut Option<window::Id>) -> Task<Message> {
    place.take().map_or_else(Task::none, |id| Task::done(Message::RemoveWindow(id)))
}

impl Assist {
    fn update(&mut self, message: Message) -> Task<Message> {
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
                let panel = show(&mut self.panel, Layer::Top);
                return Task::batch([panel, self.listen()]);
            }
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
                        let (talk, answer) = ai::Talk::start(t, false);
                        self.stage = Stage::Answering(talk);
                        return answer.map(Message::Ai);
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
                talk.hear(piece);
                if !talk.running() && talk.error.is_none() && talk.answer.chars().count() <= SHORT {
                    // Длинный список в строку: столбик в панель не помещается, а листать её нечем.
                    let said = if talk.answer.lines().count() > 4 { talk.answer.trim().replace('\n', "  ·  ") } else { talk.answer.clone() };
                    if self.turns < TURNS && self.ring.as_ref().is_none_or(|r| r.1.is_none()) && !sound::playing() && let Ok(next) = voice::Talk::free() {
                        self.turns += 1;
                        self.said = Some(said);
                        self.stage = Stage::Listening(next);
                        return self.listen();
                    }
                    self.until = Some(Instant::now() + STAY);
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
                return Task::batch([quiet, show(&mut self.bell, Layer::Overlay)]);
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
        hide(&mut self.panel)
    }

    fn subscription(&self) -> Subscription<Message> {
        let mut all = vec![Subscription::run(outside)];
        if self.until.is_some() || self.said.is_some() || !self.later.is_empty() {
            all.push(time::every(Duration::from_millis(500)).map(|_| Message::Tick));
        }
        Subscription::batch(all)
    }

    fn view(&self, id: window::Id) -> Element<'_, Message> {
        if Some(id) == self.bell { self.alarm() } else { self.panel() }
    }

    fn panel(&self) -> Element<'_, Message> {
        let line = |s: &'static str, color| text(s).size(ui::BODY).font(ui::MEDIUM).color(color);
        let glass = |name, message| press(label(name), Look::Glass, Some(message));
        match &self.stage {
            Stage::Idle => Space::new().into(),
            Stage::Listening(talk) if !talk.released => frame(
                head("mic", line("Слушаю", ACCENT)),
                if let Some(said) = &self.said { column![scrollable(text(said.as_str()).size(ui::BODY).font(ui::REGULAR).width(Length::Fill)).height(Length::Fill), small("Говорите дальше или скажите «хватит».")] } else { column![
                    ui::body("Например: «Открой браузер», «Поставь будильник на 7 утра», «Прокрути вниз»."),
                    small("Микрофон включён. Договорите и замолчите или нажмите правый Ctrl."),
                ] }
                .spacing(8)
                .into(),
                row![press(label("Готово"), Look::Accent, Some(Message::Call)), glass("Отмена", Message::Cancel)].spacing(8).into(),
            ),
            Stage::Listening(_) => frame(head("mic", line("Разбираю речь", MUTED)), small("Микрофон выключен."), glass("Отмена", Message::Cancel).into()),
            Stage::Answering(talk) => {
                let (answer, sources) = ai::sources(&talk.answer);
                let said = if let Some(e) = talk.error {
                    text(e).size(ui::BODY).font(ui::REGULAR).color(RED).into()
                } else if talk.answer.is_empty() {
                    small("Думаю")
                } else {
                    ui::body(answer)
                };
                let said = scrollable(container(said).padding(Padding::ZERO.right(14)).width(Length::Fill)).height(Length::Fill).anchor_bottom();
                let links = sources.into_iter().map(|(_, url)| press(text(ai::site(url)).size(ui::SMALL).font(ui::BOLD).color(ACCENT), Look::Glass, Some(Message::Visit(url.to_string()))).into());
                frame(head("mic", text(talk.question.as_str()).size(ui::SMALL).font(ui::REGULAR).color(MUTED)), said.into(), row(links).push(glass(if talk.running() { "Остановить" } else { "Закрыть" }, Message::Close)).spacing(8).wrap().into())
            }
            Stage::Failed(e) => frame(head("mic", line("Не получилось", TEXT)), text(*e).size(ui::BODY).font(ui::REGULAR).color(RED).into(), glass("Закрыть", Message::Close).into()),
        }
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

/// Слова для самой панели: до ИИ они не доходят. Пока звонит будильник, они о нём.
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

fn head<'a>(icon: &str, words: iced::widget::Text<'a>) -> Element<'a, Message> {
    row![ui::icon(icon, ui::ICON, ACCENT), container(words).max_height(40).clip(true)].spacing(10).align_y(Alignment::Center).into()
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
    // Список окон нужен `desk.rs`. Сами события здесь не важны.
    drop(windows::watch());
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
    fn panel_words() {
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
