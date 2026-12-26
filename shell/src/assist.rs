//! Голос поверх приложений. Полоска внизу экрана слушает, выполняет и показывает ответ.
//! Рисует её `shell/qml/Strip.qml`, а будильник `shell/qml/Alarm.qml`.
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
use crate::task::{Part, Task, blocking};
use crate::voice::{self, Answer, Hold};
use agos_shell::windows;
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Ответ сам уходит с экрана, когда его успели прочесть: приложение под ним нужно человеку.
const STAY: Duration = Duration::from_secs(7);
const LETTER: Duration = Duration::from_millis(60);
const SHORT: usize = 160;
/// Дольше разговор сам не продолжается: про открытый микрофон могли забыть.
const TURNS: usize = 20;
const SNOOZE: Duration = Duration::from_secs(600);
/// Быстрее человек второй раз не нажимает: это одна и та же просьба.
const TWICE: Duration = Duration::from_millis(250);

#[derive(Clone, Debug)]
pub enum Message {
    Call,
    Typed(String),
    /// Тот же вопрос, но с поиском в интернете.
    Find(String),
    /// Человек перешёл в другое окно.
    Windows,
    Voice(Answer),
    /// Номер ответа: кусок прошлого мог застрять в очереди.
    Ai(u64, Piece),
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
pub struct Assist {
    stage: Stage,
    asked: u64,
    until: Option<Instant>,
    called: Option<Instant>,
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
    later: Vec<(Instant, Ring)>,
}

impl Assist {
    /// `out`: сюда приходят звонки будильника.
    pub fn new(out: std::sync::mpsc::Sender<Message>) -> (Assist, Task<Message>) {
        desk::serve(move |r| out.send(Message::Ring(r)).is_ok());
        (Assist::default(), Task::none())
    }

    /// Ответ по памяти можно перепроверить: модель маленькая и в фактах ошибается.
    fn can_find(&self, talk: &ai::Talk) -> bool {
        self.web && self.typed && !talk.running() && talk.error.is_none() && ai::sources(&talk.answer).1.is_empty() && talk.answer.chars().count() > SHORT
    }

    /// Прежний ответ больше не нужен: соединение закрывается, модель и голос замолкают.
    fn think(&mut self, question: String, find: bool) -> Task<Message> {
        let front = windows::front().map_or(windows::HOME.into(), |w| w.app);
        self.asked += 1;
        let asked = self.asked;
        self.until = None;
        self.said = None;
        self.speech = if self.typed { None } else { Speech::start() };
        let (talk, answer) = ai::Talk::start(question, find, &front, move |p| Message::Ai(asked, p));
        self.stage = Stage::Answering(talk);
        answer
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

    /// Что видно в полоске. `None`: её нет.
    fn strip(&self) -> Option<Value> {
        // Слева что происходит, посередине слова, справа одна кнопка.
        let part = |state: &str, tone: &str, text: &str, muted: bool| json!({ "state": state, "tone": tone, "text": text, "muted": muted, "stop": "close" });
        Some(match &self.stage {
            Stage::Idle => return None,
            Stage::Listening(talk) if !talk.released => {
                let mut strip = match &self.said {
                    Some(said) => part("Слушаю", "accent", said, false),
                    None => part("Слушаю", "accent", "Скажите, что сделать: «Открой ютуб», «Прокрути вниз»", true),
                };
                (strip["stop"], strip["live"]) = ("cancel".into(), true.into());
                strip
            }
            Stage::Listening(_) => {
                let mut strip = part("Разбираю", "muted", "Превращаю речь в текст", true);
                strip["stop"] = "cancel".into();
                strip
            }
            Stage::Answering(talk) if talk.answer.is_empty() && talk.error.is_none() => {
                let mut strip = part("Думаю", "accent", &talk.question, false);
                strip["live"] = true.into();
                strip
            }
            Stage::Answering(talk) | Stage::Speaking(talk) => {
                let state = if matches!(self.stage, Stage::Speaking(_)) { "Говорю" } else if talk.running() { "Отвечаю" } else { "Ответ" };
                let (answer, links) = ai::sources(&talk.answer);
                let mut strip = part(state, "accent", talk.error.unwrap_or(answer.trim()), false);
                strip["question"] = talk.question.as_str().into();
                strip["bad"] = talk.error.is_some().into();
                strip["links"] = links.into_iter().map(|(_, url)| json!({ "site": ai::site(url), "url": url })).collect();
                strip["find"] = self.can_find(talk).into();
                strip
            }
            Stage::Failed(e) => part("Не вышло", "danger", e, false),
        })
    }

    fn alarm(&self) -> Option<Value> {
        let (ring, _) = self.ring.as_ref()?;
        Some(json!({ "time": ring.time, "text": ring.text, "late": ring.late }))
    }
}

impl Part for Assist {
    type Message = Message;
    const NAME: &'static str = "assist";

    fn every(&self) -> Option<Duration> {
        if matches!(self.stage, Stage::Speaking(_)) {
            return Some(Duration::from_millis(150));
        }
        (self.until.is_some() || self.said.is_some() || !self.later.is_empty()).then_some(Duration::from_millis(500))
    }

    fn tick() -> Message {
        Message::Tick
    }

    fn press(&self, what: &str, arg: &Value) -> Option<Message> {
        Some(match what {
            "call" => Message::Call,
            "cancel" => Message::Cancel,
            "close" => Message::Close,
            "silence" => Message::Silence,
            "later" => Message::Later,
            // Адрес и вопрос берём из ответа, а не из просьбы: рисование решает только, что нажато.
            "visit" | "find" => {
                let (Stage::Answering(talk) | Stage::Speaking(talk)) = &self.stage else { return None };
                if what == "find" {
                    return self.can_find(talk).then(|| Message::Find(talk.question.clone()));
                }
                Message::Visit(ai::sources(&talk.answer).1.into_iter().map(|l| l.1).find(|url| arg == url)?.into())
            }
            _ => return None,
        })
    }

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
            // Вид пересчитается сам: где стоит полоска, зависит от окна.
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
            Message::Ai(asked, _) if asked != self.asked => {}
            Message::Ai(_, piece) => {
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
                return quiet;
            }
            Message::Silence => self.ring = None,
            Message::Later => {
                if let Some((ring, _)) = self.ring.take() {
                    self.later.push((Instant::now() + SNOOZE, ring));
                }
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
        }
        Task::none()
    }

    fn view(&self) -> Value {
        let front = windows::front();
        json!({
            "strip": self.strip(),
            "alarm": self.alarm(),
            // На домашнем экране полоска встаёт над строкой ввода.
            "home": front.is_none(),
            // Окно на весь экран закрывает обычный слой. В остальное время полоска ниже вопроса о правах.
            "full": front.is_some_and(|w| w.full),
        })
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
    let said = agos_shell::apps::plain(said);
    let said: Vec<&str> = said.iter().map(String::as_str).filter(|w| !["все", "будильник", "звонок", "пожалуйста", "его"].contains(w)).collect();
    match said[..] {
        ["хватит" | "стоп" | "спасибо" | "достаточно"] | ["хватит" | "стоп", "спасибо"] => Some(Word::Enough),
        ["выключи" | "отключи" | "заткнись" | "тихо" | "встаю" | "проснулся" | "проснулась"] | ["я", "встаю" | "проснулся" | "проснулась"] if ringing => Some(Word::Enough),
        ["отложи" | "позже" | "попозже"] | ["еще", "десять" | "10", "минут"] | ["отложи", "на", "десять" | "10", "минут"] | ["через", "десять" | "10", "минут"] if ringing => Some(Word::Later),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asked_permission_is_not_repeated() {
        assert_eq!(result("Нажать «Удалить». Жду вашего ответа\nГотово. Нажато «Удалить»\n"), "Готово. Нажато «Удалить»");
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
