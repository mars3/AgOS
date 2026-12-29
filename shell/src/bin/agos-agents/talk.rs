//! Разговоры с агентами: через `agos-agent`, а подключения через `agos-cloud`.

#[path = "../../../../cloud/src/vendors.rs"]
#[allow(dead_code)]
pub mod vendors;
#[path = "../../../../agent/src/wire.rs"]
#[allow(dead_code)]
mod wire;

use agos_shell::agents::rules::{self, Skill};
pub use agos_shell::agents::{OWN, cloud, manage};
use cloud::Agent;
use iced::Task;
use iced::futures::channel::mpsc;
use iced::task::Handle;
use std::collections::VecDeque;
use std::path::Path;
pub use wire::MAX_QUESTION;
use wire::State;

const LOCAL_AI: &str = "/run/agos/agent.sock";
const OUTSIDE: &str = "/run/agos/outside.sock";

#[derive(Clone, Debug, PartialEq)]
pub struct Bot {
    pub id: String,
    pub name: String,
    pub note: String,
}

impl Bot {
    pub fn own() -> Bot {
        Bot { id: OWN.into(), name: "ИИ компьютера".into(), note: "работает без интернета".into() }
    }

    pub fn is_own(&self) -> bool {
        self.id == OWN
    }
}

impl From<&Agent> for Bot {
    fn from(a: &Agent) -> Bot {
        Bot { id: a.id.clone(), name: a.name.clone(), note: a.model_name().into() }
    }
}

/// Ответ состоит из слов агента и слов самой AgOS: например, что заметка создана.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub parts: Vec<(bool, String)>,
    pub error: Option<String>,
    ours: bool,
}

impl Said {
    pub fn hear(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                '\u{1}' => self.error = Some(String::new()),
                '\u{2}' => self.ours = true,
                '\u{3}' => self.ours = false,
                c => {
                    if let Some(why) = &mut self.error {
                        why.push(c);
                    } else if let Some((_, last)) = self.parts.last_mut().filter(|(ours, _)| *ours == self.ours) {
                        last.push(c);
                    } else {
                        self.parts.push((self.ours, c.into()));
                    }
                }
            }
        }
    }

    /// Только слова агента: они уходят ему же в следующем вопросе.
    pub fn agent(&self) -> String {
        self.parts.iter().filter(|(ours, _)| !ours).map(|(_, t)| t.as_str()).collect::<String>().trim().into()
    }

    pub fn all(&self) -> String {
        self.parts.iter().map(|(_, t)| t.as_str()).collect::<String>().trim().into()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    Text(String),
    End(Option<String>),
}

/// Ответ одного собеседника.
pub struct Answer {
    pub bot: Bot,
    pub said: Said,
    pub best: bool,
    pub hidden: bool,
    running: Option<Handle>,
}

impl Answer {
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn stop(&mut self) {
        if self.running.take().is_some() && self.said.parts.is_empty() {
            self.said.error = Some("Остановлено".into());
        }
    }

    pub fn hear(&mut self, piece: Piece) {
        match piece {
            Piece::Text(t) => self.said.hear(&t),
            Piece::End(why) => {
                self.running = None;
                if self.said.error.is_none() {
                    self.said.error = why;
                }
            }
        }
    }
}

pub struct Round {
    /// Общий разговор: все видят слова друг друга.
    pub shared: bool,
    pub question: String,
    pub answers: Vec<Answer>,
}

#[derive(serde::Serialize)]
struct Outside<'a> {
    agent: &'a str,
    question: &'a str,
    turns: Vec<(&'a str, String)>,
    group: Vec<(bool, String)>,
    act: bool,
    trusted: bool,
    rules: &'a str,
    skills: &'a [Skill],
}

/// Прошлый разговор именно этого агента. Чужих ответов он не видит.
fn turns<'a>(rounds: &'a [Round], id: &str) -> Vec<(&'a str, String)> {
    rounds
        .iter()
        .filter_map(|r| {
            let said = r.answers.iter().find(|a| a.bot.id == id)?.said.agent();
            (!said.is_empty()).then_some((r.question.as_str(), said))
        })
        .collect()
}

fn explain(state: State) -> &'static str {
    match state {
        State::Loading | State::Ready => "ИИ компьютера ещё загружается, это до минуты",
        State::NoModel => "Модели ИИ нет в этом образе",
        State::LowMemory => "Для ИИ компьютера не хватает памяти, нужно от 4 ГБ",
        State::Busy => "ИИ компьютера занят прошлым вопросом",
        State::TooLong => "Вопрос слишком длинный",
        State::Failed => "ИИ компьютера не запустился",
        State::Off => "Модель компьютера выключена. Включить: «Локальная модель»",
    }
}

/// Служба спросила и ответила: один собеседник, один поток.
fn start(bot: Bot, socket: &'static str, request: String) -> (Answer, Task<Piece>) {
    let (tx, rx) = mpsc::unbounded();
    std::thread::spawn(move || {
        // Окно перестало слушать: сокет закрывается, и агент замолкает.
        let end = wire::call(Path::new(socket), &request, |t| tx.unbounded_send(Piece::Text(t.into())).is_ok());
        let _ = tx.unbounded_send(Piece::End(match end {
            Ok(State::Ready) => None,
            Ok(state) => Some(explain(state).into()),
            Err(_) => Some("Ответ оборвался. Попробуйте ещё раз".into()),
        }));
    });
    let (task, handle) = Task::stream(rx).abortable();
    (Answer { bot, said: Said::default(), best: false, hidden: false, running: Some(handle.abort_on_drop()) }, task)
}

/// Один вопрос всем сразу. Действия разрешены, только если спрашивают одного.
pub fn ask(rounds: &[Round], question: &str, bots: Vec<Bot>) -> (Round, Vec<Task<(usize, Piece)>>) {
    let act = bots.len() == 1;
    let mut tasks = vec![];
    let (rules, trusted) = (rules::rules(), rules::trusted());
    // Без функций навык прочитать нечем.
    let skills = if act { rules::skills() } else { vec![] };
    let answers = bots.into_iter().enumerate().map(|(i, bot)| {
        let (socket, request) = if bot.is_own() {
            (LOCAL_AI, format!("ask\n{question}"))
        } else {
            let ask = Outside { agent: &bot.id, question, turns: turns(rounds, &bot.id), group: vec![], act, trusted, rules: &rules, skills: &skills };
            (OUTSIDE, format!("ask\n{}", serde_json::to_string(&ask).expect("строки всегда JSON")))
        };
        let (answer, task) = start(bot, socket, request);
        tasks.push(task.map(move |p| (i, p)));
        answer
    });
    (Round { shared: false, question: question.into(), answers: answers.collect() }, tasks)
}

/// Столько раз за один вопрос человека ИИ могут позвать друг друга. Каждая реплика стоит денег.
const MAX_FOLLOW: usize = 4;

/// Очередь в общем разговоре (ADR 0065): кто говорит следующим.
pub struct Floor {
    queue: VecDeque<(Bot, bool)>,
    /// Все участники.
    bots: Vec<Bot>,
    follows: usize,
    /// Может ли своя модель звать подключённый ИИ.
    consult: bool,
}

/// Позвали ли собеседника: `@Имя` или `@` и первое слово имени.
fn called(text: &str, bot: &Bot) -> bool {
    let text = text.to_lowercase();
    let name = bot.name.to_lowercase();
    let first = name.split_whitespace().next().unwrap_or(&name);
    [name.as_str(), first].iter().any(|n| {
        let at = format!("@{n}");
        text.match_indices(&at).any(|(i, _)| !text[i + at.len()..].starts_with(char::is_alphanumeric))
    })
}

/// Своя модель говорит, что не знает.
fn unsure(text: &str) -> bool {
    let t: String = text.chars().take(200).collect::<String>().to_lowercase();
    ["не знаю", "не уверен", "затрудняюсь", "не могу ответить", "не могу сказать", "нет информации", "нет сведений", "нет данных", "мне неизвестно"].iter().any(|w| t.contains(w))
}

impl Floor {
    /// Отвечают все участники по очереди, а если человек кого-то назвал через `@`, только названные.
    pub fn open(question: &str, bots: Vec<Bot>, consult: bool) -> Floor {
        let named: Vec<_> = bots.iter().filter(|b| called(question, b)).cloned().collect();
        let first = if named.is_empty() { bots.clone() } else { named };
        // Дела по просьбе человека, когда подключённый ИИ один: иначе сделали бы дважды.
        let hands = first.iter().filter(|b| !b.is_own()).count() == 1;
        let queue = first.into_iter().map(|b| {
            let act = hands && !b.is_own();
            (b, act)
        });
        Floor { queue: queue.collect(), bots, follows: 0, consult }
    }

    /// Ещё один круг без нового вопроса. Только слова: человек ни о чём не просил.
    pub fn again(bots: Vec<Bot>, consult: bool) -> Floor {
        Floor { queue: bots.iter().map(|b| (b.clone(), false)).collect(), bots, follows: 0, consult }
    }

    pub fn waiting(&self) -> bool {
        !self.queue.is_empty()
    }

    pub fn next(&mut self) -> Option<(Bot, bool)> {
        self.queue.pop_front()
    }

    /// Кто-то договорил: названный им встаёт в очередь. Позванному действий не дают.
    pub fn heard(&mut self, who: &Bot, said: &str) {
        let help = self.consult && who.is_own() && unsure(said);
        let may_call = !who.is_own() || self.consult;
        let mut more: Vec<Bot> = self.bots.iter().filter(|b| may_call && b.id != who.id && called(said, b)).cloned().collect();
        if help && more.is_empty() {
            more.extend(self.bots.iter().find(|b| !b.is_own()).cloned());
        }
        for bot in more {
            if self.follows < MAX_FOLLOW && !self.queue.iter().any(|(b, _)| b.id == bot.id) {
                self.follows += 1;
                self.queue.push_back((bot, false));
            }
        }
    }
}

/// Общий разговор по порядку: кто и что сказал. Слова самой AgOS и ошибки сюда не идут.
fn lines(rounds: &[Round]) -> Vec<(Option<&Bot>, String)> {
    let mut out = vec![];
    for r in rounds.iter().filter(|r| r.shared) {
        if !r.question.is_empty() {
            out.push((None, r.question.clone()));
        }
        out.extend(r.answers.iter().filter(|a| !a.running()).map(|a| (Some(&a.bot), a.said.agent())).filter(|(_, t)| !t.is_empty()));
    }
    out
}

fn signed(who: Option<&Bot>, text: &str) -> String {
    format!("{}: {text}", who.map_or("Человек", |b| b.name.as_str()))
}

/// Разговор для своей модели одним текстом. Длинный теряет самое старое: у неё маленькое окно.
fn for_own(rounds: &[Round], bots: &[Bot]) -> String {
    let others: Vec<_> = bots.iter().filter(|b| !b.is_own()).map(|b| b.name.as_str()).collect();
    let head = format!("Участники: человек, ты («ИИ компьютера»), {}.\n\n", others.join(", "));
    let mut room = MAX_QUESTION.saturating_sub(head.chars().count());
    let mut kept = vec![];
    for (who, text) in lines(rounds).into_iter().rev() {
        let line = signed(who, &text);
        let size = line.chars().count() + 2;
        if size > room {
            // Последняя реплика нужна всегда, хотя бы началом.
            if kept.is_empty() {
                kept.push(line.chars().take(room.saturating_sub(2)).collect());
            }
            break;
        }
        room -= size;
        kept.push(line);
    }
    kept.reverse();
    head + &kept.join("\n\n")
}

fn for_far(rounds: &[Round], id: &str) -> Vec<(bool, String)> {
    lines(rounds)
        .into_iter()
        .map(|(who, text)| match who {
            Some(b) if b.id == id => (true, text),
            _ => (false, signed(who, &text)),
        })
        .collect()
}

/// Следующая реплика общего разговора. Добавляет ответ в последний круг.
pub fn turn(rounds: &mut [Round], floor: &mut Floor) -> Option<Task<(usize, Piece)>> {
    let (bot, act) = floor.next()?;
    let (socket, request) = if bot.is_own() {
        (LOCAL_AI, format!("group\n{}", for_own(rounds, &floor.bots)))
    } else {
        let question = rounds.iter().rev().map(|r| r.question.as_str()).find(|q| !q.is_empty()).unwrap_or("Продолжите разговор");
        let (rules, trusted) = (rules::rules(), rules::trusted());
        let skills = if act { rules::skills() } else { vec![] };
        let ask = Outside { agent: &bot.id, question, turns: vec![], group: for_far(rounds, &bot.id), act, trusted, rules: &rules, skills: &skills };
        (OUTSIDE, format!("ask\n{}", serde_json::to_string(&ask).expect("строки всегда JSON")))
    };
    let round = rounds.last_mut()?;
    let (answer, task) = start(bot, socket, request);
    round.answers.push(answer);
    let i = round.answers.len() - 1;
    Some(task.map(move |p| (i, p)))
}

/// Настройка «своя модель спрашивает подключённый ИИ»: без просьбы читает, с просьбой меняет.
/// `None`: служба ИИ не отвечает.
pub fn consult(change: Option<bool>) -> Option<bool> {
    let request = change.map_or("settings\n".into(), |on| format!("set\nconsult={}", u8::from(on)));
    let mut line = String::new();
    wire::call(Path::new(LOCAL_AI), &request, |t| {
        line += t;
        true
    })
    .ok()?;
    line.split_whitespace().find_map(|w| w.strip_prefix("consult=")).map(|v| v == "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(pieces: &[&str]) -> Said {
        let mut s = Said::default();
        pieces.iter().for_each(|p| s.hear(p));
        s
    }

    #[test]
    fn own_words_of_the_system_are_not_sent_back() {
        let s = said(&["Сейчас ", "сделаю.\u{2}\nГотово.", " Заметка\u{3}"]);
        assert_eq!((s.agent().as_str(), s.all().as_str(), &s.error), ("Сейчас сделаю.", "Сейчас сделаю.\nГотово. Заметка", &None));
    }

    #[test]
    fn reason_of_failure_is_separate() {
        let s = said(&["Нача", "ло\u{1}Нет ", "связи"]);
        assert_eq!((s.agent().as_str(), s.error.as_deref()), ("Начало", Some("Нет связи")));
    }

    #[test]
    fn each_agent_remembers_only_its_own_talk() {
        let answer = |id: &str, text: &str| Answer { bot: Bot { id: id.into(), ..Bot::own() }, said: said(&[text]), best: false, hidden: false, running: None };
        let rounds = [
            Round { shared: false, question: "а".into(), answers: vec![answer("1", "раз"), answer("2", "два")] },
            Round { shared: false, question: "б".into(), answers: vec![answer("2", "\u{1}сбой")] },
            Round { shared: false, question: "в".into(), answers: vec![answer("1", "три")] },
        ];
        assert_eq!(turns(&rounds, "1"), [("а", "раз".to_string()), ("в", "три".into())]);
        assert_eq!(turns(&rounds, "2"), [("а", "два".to_string())]);
    }

    fn claude() -> Bot {
        Bot { id: "1".into(), name: "Claude Sonnet".into(), note: String::new() }
    }

    fn order(floor: &mut Floor) -> Vec<(String, bool)> {
        std::iter::from_fn(|| floor.next()).map(|(b, act)| (b.id, act)).collect()
    }

    #[test]
    fn floor_goes_round_or_to_the_named_one() {
        let both = vec![Bot::own(), claude()];
        assert_eq!(order(&mut Floor::open("Привет", both.clone(), false)), [(OWN.into(), false), ("1".into(), true)]);
        assert_eq!(order(&mut Floor::open("@claude сделай тише", both.clone(), false)), [("1".into(), true)]);
        assert_eq!(order(&mut Floor::open("@ИИ, а ты?", both.clone(), false)), [(OWN.into(), false)]);
        // Двое подключённых: дел не делает никто. Без вопроса человека тоже.
        let three = vec![Bot::own(), claude(), Bot { id: "2".into(), name: "Gemini".into(), note: String::new() }];
        assert!(order(&mut Floor::open("Сделай тише", three, false)).iter().all(|(_, act)| !act));
        assert!(order(&mut Floor::again(both, true)).iter().all(|(_, act)| !act));
        assert!(!called("напиши на @claudex", &claude()));
    }

    #[test]
    fn they_call_each_other_but_not_forever() {
        let both = vec![Bot::own(), claude()];
        let mut floor = Floor::open("@Claude привет", both.clone(), false);
        floor.next();
        floor.heard(&claude(), "@ИИ компьютера, что скажешь?");
        assert_eq!(order(&mut floor), [(OWN.into(), false)]);
        // Своя модель зовёт наружу только с разрешения в настройке.
        floor.heard(&Bot::own(), "@Claude, помоги");
        assert!(!floor.waiting());
        let mut floor = Floor::open("@ИИ вопрос", both.clone(), true);
        floor.next();
        floor.heard(&Bot::own(), "Не уверен в этом.");
        assert_eq!(order(&mut floor), [("1".into(), false)]);
        for _ in 0..10 {
            floor.heard(&claude(), "@ИИ ещё раз?");
            floor.next();
        }
        assert_eq!(floor.follows, MAX_FOLLOW);
    }

    #[test]
    fn everyone_reads_everyone_in_a_shared_talk_only() {
        let answer = |bot: Bot, text: &str| Answer { bot, said: said(&[text]), best: false, hidden: false, running: None };
        let rounds = [
            Round { shared: false, question: "секрет".into(), answers: vec![answer(Bot::own(), "из файла")] },
            Round { shared: true, question: "привет".into(), answers: vec![answer(Bot::own(), "да\u{2} Готово\u{3}"), answer(claude(), "здравствуй")] },
        ];
        assert_eq!(
            for_far(&rounds, "1"),
            [(false, "Человек: привет".to_string()), (false, "ИИ компьютера: да".into()), (true, "здравствуй".into())]
        );
        let own = for_own(&rounds, &[Bot::own(), claude()]);
        assert!(own.ends_with("Человек: привет\n\nИИ компьютера: да\n\nClaude Sonnet: здравствуй"), "{own}");
        assert!(!own.contains("секрет") && !own.contains("из файла"));
        let long = [Round { shared: true, question: "я".repeat(MAX_QUESTION), answers: vec![] }];
        assert!(for_own(&long, &[Bot::own(), claude()]).chars().count() <= MAX_QUESTION);
    }
}
