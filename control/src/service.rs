//! `agos-broker`: принимает просьбы ИИ, решает по правилам, спрашивает человека, зовёт инструмент.

use crate::journal::{self, Record, Undo};
use crate::tools::{self, Job};
use crate::{clock, peer, root, wire};
use agos_broker::{Actor, Broker, Decision, Entry, Error, Facts, Input, Inverse, Journal, Question, Request, Verdict, registry};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{BufReader, Result};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Просьба ИИ. Поля «кто» нет: это говорит ядро.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Ask {
    pub tool: String,
    pub object: String,
    pub text: String,
    pub reason: String,
    /// Имя внешнего агента (ADR 0027). Пусто у своего ИИ.
    pub by: String,
    /// Человек разрешил подключённым агентам мелкое и команды без вопроса (ADR 0030).
    /// Программы через MCP и команда `agos` этого поля не ставят.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub trusted: bool,
    /// Номер просьбы человека, ради которой это делается. Ставит `agos-agent`, а не модель.
    #[serde(skip_serializing_if = "is_zero")]
    pub task: u64,
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// Всё, о чём может просить внешний агент. Его слова пришли из интернета, поэтому новые
/// инструменты сами ему не достаются, даже те, что своему ИИ разрешены без вопроса.
const OUTSIDE: &[&str] = &["audio.volume", "display.brightness", "ui.read", "ui.look", "notes.create", "journal.undo", "system.info", "network.status", "cli.run", "mcp.call", "program.install", "program.remove", "system.run", "kernel.read", "kernel.change", "kernel.build", "system.repair", "system.doctor.check", "system.doctor.sound", "system.doctor.services"];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    /// Вопрос показан человеку, решение придёт следующей строкой.
    Waiting { what: String, details: String },
    Done { said: String, undoable: bool },
    Denied(String),
    /// Разрешено, но не получилось.
    Failed(String),
}

/// То, что рисует экран доверия. Слова ИИ лежат отдельно, в `reason`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Card {
    pub id: u64,
    pub what: String,
    pub details: String,
    pub text: String,
    pub reason: String,
    pub by: String,
    pub reversible: bool,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub id: u64,
    pub yes: bool,
}

/// Всё, что экран доверия говорит службе прав: ответ, отзыв права или блокировку экрана.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Say {
    Answer(Answer),
    Revoke { revoke: u64 },
    Lock { locked: bool },
}

/// Право, которое действует сейчас без нового вопроса (ADR 0062).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Held {
    pub id: u64,
    pub what: String,
}

/// Строка службы экрану доверия: изменившийся вопрос или список действующих прав.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Show {
    Held { held: Vec<Held> },
    Card(Option<Card>),
}

/// Журнал в другом процессе.
pub struct Client(pub PathBuf);

impl Client {
    fn ask(&self, ask: &journal::Ask) -> std::result::Result<journal::Reply, String> {
        match wire::call(&self.0, ask, Duration::from_secs(5)) {
            Ok(journal::Reply::Error(e)) => Err(e),
            Ok(r) => Ok(r),
            Err(e) => Err(e.to_string()),
        }
    }

    fn write(&self, r: Record) -> std::result::Result<u64, String> {
        match self.ask(&journal::Ask::Append(r))? {
            journal::Reply::Written(id) => Ok(id),
            _ => Err("непонятный ответ журнала".into()),
        }
    }
}

impl Journal for Client {
    fn append(&mut self, e: Entry) -> std::result::Result<u64, String> {
        self.write(Record {
            actor: e.actor.into(),
            case: e.case,
            tool: e.tool,
            object: e.object,
            level: e.level,
            decision: Some(match e.verdict { Verdict::Allowed => "allowed", Verdict::Denied => "denied", Verdict::Waiting => "waiting" }.into()),
            confirmed_by: e.confirmed_by.map(|b| match b { Input::Touch => "human:touch", Input::Voice => "human:voice" }.into()),
            grant: e.grant,
            note: e.note,
            ..Record::default()
        })
    }
}

struct Inner {
    broker: Broker<Client>,
    card: Option<Card>,
    answer: Option<Answer>,
    /// Что сделано, словами для человека: нужно вопросу об отмене.
    done: BTreeMap<u64, String>,
}

pub struct Service {
    inner: Mutex<Inner>,
    changed: Condvar,
    /// Просьбы идут по одной, поэтому и вопрос на экране один.
    one: Mutex<()>,
    /// Долгие дела идут по одному, но остального не держат: во время установки громкость меняется.
    long: Mutex<()>,
    tools: PathBuf,
    root: PathBuf,
    mcp: PathBuf,
    patience: Duration,
}

/// Человек должен знать, что разрешает не один шаг (решение Марса, ADR 0038).
const WHOLE: &str = "«Да» разрешает и остальные системные шаги этой просьбы";
const NO_JOURNAL: &str = "Журнал не отвечает, поэтому ничего не сделано";

fn why(e: Error) -> String {
    match e {
        Error::Journal(e) => {
            eprintln!("agos-broker: журнал: {e}");
            NO_JOURNAL.into()
        }
        Error::NoQuestion => "Вопрос уже закрыт".into(),
        Error::NeedsTouch => "Нужно ответить на экране".into(),
        Error::Refused(why) => why.into(),
    }
}

/// Как просьба записана: точное задание для инструмента и слова для экрана.
struct Plan {
    job: Job,
    details: String,
    reversible: bool,
    by: String,
}

impl Service {
    pub fn new(journal: PathBuf, tools: PathBuf, root: PathBuf, patience: Duration) -> Arc<Service> {
        let inner = Inner { broker: Broker::new(Client(journal)), card: None, answer: None, done: BTreeMap::new() };
        Arc::new(Service { inner: Mutex::new(inner), changed: Condvar::new(), one: Mutex::new(()), long: Mutex::new(()), tools, root, mcp: crate::MCP_SOCKET.into(), patience })
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn tool(&self, ask: &tools::Ask, gone: &dyn Fn() -> bool) -> std::result::Result<tools::Reply, String> {
        let (tools::Ask::Prepare(job) | tools::Ask::Run(job)) = ask;
        // Команда и чужой сервер работают дольше, чем регулятор громкости.
        let (socket, wait) = match job.tool.as_str() {
            "mcp.call" => (&self.mcp, 120),
            "cli.run" => (&self.tools, 90),
            // Сам предел у `agos-root`, здесь только запас на ответ.
            t if root::ours(t) => (&self.root, root::patience(t).as_secs() + 10),
            _ => (&self.tools, 20),
        };
        match wire::call_while(socket, ask, Duration::from_secs(wait), gone) {
            Ok(tools::Reply::Error(e)) => Err(e),
            Ok(r) => Ok(r),
            Err(e) => {
                eprintln!("agos-broker: инструменты: {e}");
                Err("Служба инструментов не отвечает".into())
            }
        }
    }

    fn plan(&self, ask: &Ask) -> std::result::Result<Plan, String> {
        let job = Job { tool: ask.tool.clone(), object: ask.object.clone(), text: ask.text.clone() };
        match ask.tool.as_str() {
            "journal.read" => Ok(Plan { job: Job { object: String::new(), text: String::new(), ..job }, details: String::new(), reversible: false, by: String::new() }),
            "journal.undo" => {
                let inner = self.lock();
                let id = if ask.object.is_empty() { inner.broker.last_undoable() } else { ask.object.parse().ok() }.ok_or("Отменять нечего")?;
                let details = inner.done.get(&id).map(|d| format!("Убрать это изменение. {d}")).ok_or("Отменять нечего")?;
                Ok(Plan { job: Job { object: id.to_string(), text: String::new(), ..job }, details, reversible: false, by: ask.by.clone() })
            }
            _ => match self.tool(&tools::Ask::Prepare(job), &|| false)? {
                tools::Reply::Ready { job, details, reversible } => Ok(Plan { job, details, reversible, by: ask.by.clone() }),
                _ => Err("Непонятный ответ инструмента".into()),
            },
        }
    }

    /// Одна просьба ИИ от начала до конца.
    pub fn handle(&self, ask: &Ask, mut waiting: impl FnMut(&Reply) -> Result<()>, gone: impl Fn() -> bool) -> Reply {
        if ask.tool == "cloud.send" {
            return self.sent(ask);
        }
        if ask.tool == "cli.told" {
            return self.told(ask);
        }
        if ask.tool == "task.done" {
            return self.finished(ask);
        }
        if ask.tool == "model.learned" {
            return self.learned(ask);
        }
        if ask.tool == "harness.changed" {
            return self.tuned(ask);
        }
        let Ok(one) = self.one.try_lock() else { return Reply::Denied("Предыдущая просьба ещё не закончена".into()) };
        let mut request = Request { case: None, tool: ask.tool.clone(), object: ask.object.clone(), object_to: None, reason: ask.reason.clone() };
        // Чего ИИ нельзя никогда, до инструмента не доходит. Остальное готовит инструмент.
        let forbidden = registry::find(&ask.tool).is_none_or(|t| t.level >= 4 || t.need == registry::Need::Human) || if ask.by.is_empty() {
                // Своему ИИ командная строка не дана: он работает без сети и ему она не нужна.
                matches!(ask.tool.as_str(), "cli.run" | "mcp.call")
            } else {
                !OUTSIDE.contains(&ask.tool.as_str())
            };
        let mut plan = match if forbidden { Err("Это ИИ нельзя".to_string()) } else { self.plan(ask) } {
            Ok(p) => p,
            Err(no) => {
                // Имя, которого нет в реестре, придумал ИИ. В журнале чужим словам не место.
                if registry::find(&request.tool).is_none() {
                    request.tool = "unknown".into();
                }
                request.object.clear();
                return match self.lock().broker.refuse(Actor::Agent, &request, &no) {
                    Ok(_) => Reply::Denied(no),
                    Err(e) => Reply::Denied(why(e)),
                };
            }
        };
        // Что именно нажмут, видно только инструменту. Поднять уровень он может, снизить нет.
        if plan.job.tool != request.tool {
            let tool = |name: &str| registry::find(name).filter(|t| t.need != registry::Need::Human);
            match (tool(&request.tool), tool(&plan.job.tool)) {
                // Тот же уровень, но без «одного да на дело», это тоже строже.
                (Some(asked), Some(real)) if real.level > asked.level || real.level == asked.level && asked.whole && !real.whole => request.tool = plan.job.tool.clone(),
                _ => return Reply::Denied("Инструмент ответил не о том".into()),
            }
        }
        request.object = plan.job.object.clone();
        let facts = Facts { own: ask.by.is_empty(), trusted: ask.trusted && !ask.by.is_empty(), task: ask.task, reversible: plan.reversible, text: plan.job.text.clone(), ..Facts::default() };
        let decision = self.lock().broker.submit(Actor::Agent, request, facts, clock::now());
        let decision = match decision {
            Ok(Decision::Ask(q)) => {
                if q.facts.own && q.facts.task != 0 && registry::find(&q.request.tool).is_some_and(|t| t.whole) {
                    plan.details = format!("{}. {WHOLE}", plan.details).trim_start_matches(". ").into();
                }
                if let Err(e) = waiting(&Reply::Waiting { what: q.what.clone(), details: plan.details.clone() }) {
                    eprintln!("agos-broker: {e}");
                }
                self.wait(&q, &plan, &gone)
            }
            d => d,
        };
        match decision {
            Ok(Decision::Allowed { journal_id, inverse }) => {
                let long = root::ours(&plan.job.tool) && root::patience(&plan.job.tool) > Duration::from_secs(60);
                let _long = long.then(|| {
                    drop(one);
                    self.long.lock().unwrap_or_else(|e| e.into_inner())
                });
                self.execute(&plan, journal_id, inverse, &gone)
            }
            Ok(Decision::Denied { reason }) => Reply::Denied(reason),
            Ok(Decision::Ask(_)) => Reply::Denied("Нужно спросить заново".into()),
            Err(e) => Reply::Denied(why(e)),
        }
    }

    /// Человек сам отправляет вопрос внешнему агенту. Спрашивать его ещё раз не о чем, но в журнале
    /// остаётся, какой модели и когда. Самого вопроса там нет. Нет журнала, значит нет и отправки.
    fn sent(&self, ask: &Ask) -> Reply {
        let plain = ask.object.len() <= 300 && !ask.object.is_empty() && ask.object.chars().all(|c| c.is_ascii_graphic());
        if !plain {
            return Reply::Denied("Непонятно, кому отправлять".into());
        }
        let level = registry::find("cloud.send").map_or(2, |t| t.level);
        let record = Record { actor: "human".into(), tool: "cloud.send".into(), object: ask.object.clone(), level, decision: Some("allowed".into()), note: ask.by.clone(), ..Record::default() };
        match self.lock().broker.journal.write(record) {
            Ok(_) => Reply::Done { said: String::new(), undoable: false },
            Err(e) => {
                eprintln!("agos-broker: журнал: {e}");
                Reply::Denied(NO_JOURNAL.into())
            }
        }
    }

    fn wait(&self, q: &Question, plan: &Plan, gone: &dyn Fn() -> bool) -> agos_broker::Res<Decision> {
        let until = Instant::now() + self.patience;
        let mut inner = self.lock();
        inner.answer = None;
        inner.card = Some(Card {
            id: q.id,
            what: q.what.clone(),
            details: plan.details.clone(),
            text: q.facts.text.clone(),
            reason: q.request.reason.clone(),
            by: plan.by.clone(),
            reversible: plan.reversible,
        });
        self.changed.notify_all();
        let no = loop {
            // Вопрос снят блокировкой или отзывом права: отвечать уже не на что.
            if !inner.broker.questions().any(|x| x.id == q.id) {
                break Ok(None);
            }
            if let Some(a) = inner.answer {
                break Err(a.yes);
            }
            if gone() {
                break Ok(Some("Просьбу отозвали"));
            }
            if Instant::now() > until {
                break Ok(Some("Человек не ответил"));
            }
            inner = self.changed.wait_timeout(inner, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
        };
        inner.card = None;
        inner.answer = None;
        self.changed.notify_all();
        match no {
            Err(yes) => inner.broker.resolve(q.id, yes, Input::Touch, clock::now()),
            Ok(Some(why)) => inner.broker.withdraw(q.id, why).map(|()| Decision::Denied { reason: why.into() }),
            Ok(None) => Ok(Decision::Denied { reason: "Вопрос снят: экран заблокировали или право отозвали. Спросите ещё раз".into() }),
        }
    }

    fn execute(&self, plan: &Plan, journal_id: u64, inverse: Option<Inverse>, gone: &dyn Fn() -> bool) -> Reply {
        let tool = plan.job.tool.as_str();
        if tool == "journal.read" {
            return self.history();
        }
        let undoing = tool == "journal.undo";
        let job = match inverse {
            Some(i) => Job { tool: i.tool, object: i.object, text: String::new() },
            None if undoing => return Reply::Failed("Отменять нечего".into()),
            None => plan.job.clone(),
        };
        let level = registry::find(tool).map_or(4, |t| t.level);
        let ran = match self.tool(&tools::Ask::Run(job), gone) {
            Ok(tools::Reply::Done { said, undo }) => Ok((said, undo.filter(|_| !undoing))),
            Ok(_) => Err("Непонятный ответ инструмента".to_string()),
            Err(e) => Err(e),
        };
        if level == 0 {
            return ran.map_or_else(Reply::Failed, |(said, _)| Reply::Done { said, undoable: false });
        }
        let mut inner = self.lock();
        let undo = ran.as_ref().ok().and_then(|(_, u)| u.clone());
        let result = Record {
            actor: "agos-tools".into(),
            tool: tool.into(),
            level,
            of: Some(journal_id),
            result: Some(if ran.is_ok() { "ok" } else { "error" }.into()),
            undo: undo.clone(),
            // Чья это была просьба, если просил не свой ИИ.
            note: plan.by.clone(),
            ..Record::default()
        };
        // Действие уже случилось. Молчать о нём хуже, чем признать дыру в журнале.
        let logged = inner.broker.journal.write(result);
        let back = undo.map(|Undo { tool, object }| Inverse { tool, object });
        let undoable = back.is_some();
        if let Err(e) = inner.broker.report(journal_id, ran.is_ok(), back) {
            eprintln!("agos-broker: {}", why(e));
        }
        match ran {
            Ok((mut said, _)) => {
                if undoable {
                    inner.done.insert(journal_id, plan.details.clone());
                }
                if let Err(e) = logged {
                    eprintln!("agos-broker: журнал: {e}");
                    said += ". Результат в журнал не записан";
                }
                Reply::Done { said, undoable }
            }
            Err(e) => Reply::Failed(e),
        }
    }

    /// Claude Code или Codex сейчас запустит команду в своём окне (ADR 0031). Разрешать здесь нечего,
    /// но без записи в журнале программа этого не сделает.
    fn told(&self, ask: &Ask) -> Reply {
        let plain = !ask.object.is_empty() && ask.object.len() <= 40 && ask.object.chars().all(|c| c.is_ascii_graphic());
        if !plain || ask.by.is_empty() || ask.by.chars().count() > 40 {
            return Reply::Denied("Непонятно, что записать".into());
        }
        let level = registry::find("cli.told").map_or(2, |t| t.level);
        self.note(Record { actor: "outside".into(), tool: "cli.told".into(), object: ask.object.clone(), level, decision: Some("told".into()), note: ask.by.clone(), ..Record::default() })
    }

    /// Обученный слой проверен и сейчас включится (ADR 0043). Без записи в журнале служба его не включает.
    fn learned(&self, ask: &Ask) -> Reply {
        if ask.object.is_empty() || ask.object.len() > 5 || !ask.object.bytes().all(|b| b.is_ascii_digit()) {
            return Reply::Denied("Непонятно, что записать".into());
        }
        let level = registry::find("model.learned").map_or(1, |t| t.level);
        self.note(Record { actor: "learn".into(), tool: "model.learned".into(), object: ask.object.clone(), level, decision: Some("told".into()), note: "Модель выучила ваши примеры".into(), ..Record::default() })
    }

    /// Подключённый ИИ поменял указания или навыки локальной модели (ADR 0070). Здесь только запись.
    fn tuned(&self, ask: &Ask) -> Reply {
        if ask.by.is_empty() || ask.object.chars().count() > 120 {
            return Reply::Denied("Непонятно, что записать".into());
        }
        let level = registry::find("harness.changed").map_or(1, |t| t.level);
        self.note(Record { actor: "outside".into(), tool: "harness.changed".into(), object: ask.object.clone(), level, decision: Some("told".into()), note: ask.by.clone(), ..Record::default() })
    }

    fn note(&self, record: Record) -> Reply {
        match self.lock().broker.journal.write(record) {
            Ok(_) => Reply::Done { said: String::new(), undoable: false },
            Err(e) => {
                eprintln!("agos-broker: журнал: {e}");
                Reply::Denied(NO_JOURNAL.into())
            }
        }
    }

    /// Свой ИИ закончил просьбу человека: её «одно да» больше не действует.
    fn finished(&self, ask: &Ask) -> Reply {
        if !ask.by.is_empty() {
            return Reply::Denied("Это ИИ нельзя".into());
        }
        self.lock().broker.finish(ask.task);
        self.changed.notify_all();
        Reply::Done { said: String::new(), undoable: false }
    }

    /// Что экран доверия сказал о праве или блокировке, и ответы на вопрос.
    fn heard(&self, say: Say) {
        let mut inner = self.lock();
        let done = match say {
            Say::Answer(a) => {
                if inner.answer.is_none() && inner.card.as_ref().is_some_and(|c| c.id == a.id) {
                    inner.answer = Some(a);
                }
                Ok(())
            }
            Say::Revoke { revoke } => inner.broker.release(revoke),
            Say::Lock { locked } => {
                if locked {
                    inner.card = None;
                    inner.answer = None;
                }
                inner.broker.set_locked(locked)
            }
        };
        self.changed.notify_all();
        if let Err(e) = done {
            eprintln!("agos-broker: {}", why(e));
        }
    }

    fn history(&self) -> Reply {
        let entries = match self.lock().broker.journal.ask(&journal::Ask::Tail(40)) {
            Ok(journal::Reply::Entries(e)) => e,
            _ => return Reply::Failed("Журнал не отвечает".into()),
        };
        let mut lines = vec![];
        for e in entries.iter().rev() {
            let r = &e.record;
            // Вопросы, чтение и отправку внешним агентам не показываем: человеку нужны решения и дела.
            if r.level == 0 || r.tool == "cloud.send" || !matches!(r.decision.as_deref(), Some("allowed" | "denied" | "told")) {
                continue;
            }
            let what = registry::find(&r.tool).map_or(r.tool.as_str(), |t| t.what);
            let end = match entries.iter().find(|x| x.record.of == Some(e.id)).and_then(|x| x.record.result.as_deref()) {
                Some("ok") => "сделано",
                Some(_) => "не получилось",
                None if r.decision.as_deref() == Some("denied") => "отказано",
                None if r.decision.as_deref() == Some("told") => {
                    lines.push(format!("{}, {}: {}", e.time.replace('T', " "), r.note, r.object));
                    if lines.len() == 10 {
                        break;
                    }
                    continue;
                }
                None => "разрешено",
            };
            lines.push(format!("{}, {what}: {end}", e.time.replace('T', " ")));
            if lines.len() == 10 {
                break;
            }
        }
        Reply::Done { said: if lines.is_empty() { "ИИ ещё ничего не менял".into() } else { lines.join("\n") }, undoable: false }
    }

    /// Просьбы ИИ. Чужой uid не обслуживается.
    pub fn serve_agent(self: &Arc<Self>, listener: &UnixListener, agent: u32) {
        self.serve(listener, agent, |me, s| {
            s.set_read_timeout(Some(Duration::from_secs(5)))?;
            let ask: Ask = wire::receive(&mut BufReader::new(&s))?;
            let reply = me.handle(&ask, |w| wire::send(&s, w), || peer::gone(&s));
            wire::send(&s, &reply)
        });
    }

    /// Экран доверия: получает карточку при каждом изменении, присылает ответы.
    pub fn serve_trust(self: &Arc<Self>, listener: &UnixListener, trust: u32) {
        self.serve(listener, trust, |me, s| {
            let (reader, inbox) = (me.clone(), s.try_clone()?);
            std::thread::spawn(move || {
                let mut r = BufReader::new(inbox);
                while let Ok(say) = wire::receive::<Say>(&mut r) {
                    reader.heard(say);
                }
            });
            let held = |inner: &Inner| inner.broker.held(clock::now()).into_iter().map(|(id, what)| Held { id, what }).collect::<Vec<_>>();
            let mut shown: Option<Option<Card>> = None;
            let mut listed: Vec<Held> = vec![];
            while !peer::gone(&s) {
                let mut inner = me.lock();
                if shown.as_ref() == Some(&inner.card) && listed == held(&inner) {
                    inner = me.changed.wait_timeout(inner, Duration::from_secs(1)).unwrap_or_else(|e| e.into_inner()).0;
                }
                let (card, now) = (inner.card.clone(), held(&inner));
                drop(inner);
                if shown.as_ref() != Some(&card) {
                    wire::send(&s, &card)?;
                    shown = Some(card);
                }
                if listed != now {
                    wire::send(&s, &Show::Held { held: now.clone() })?;
                    listed = now;
                }
            }
            Ok(())
        });
    }

    fn serve(self: &Arc<Self>, listener: &UnixListener, uid: u32, work: fn(Arc<Service>, UnixStream) -> Result<()>) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(uid) {
                continue;
            }
            let me = self.clone();
            std::thread::spawn(move || {
                let _ = s.set_write_timeout(Some(Duration::from_secs(5)));
                if let Err(e) = work(me, s) {
                    eprintln!("agos-broker: {e}");
                }
            });
        }
    }
}
