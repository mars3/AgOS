//! Правила прав AgOS. Здесь нет ИИ, сети, диска и часов: только решение «можно, нельзя, спросить».
//!
//! Правила перенесены из прототипа 0.3 и приведены к концепции 1.1 (ADR 0012).
//!
//! Методы разделены по тому, кто их вправе вызвать. Это обеспечит сокет службы на вехе M4
//! по uid собеседника, а не по полю в сообщении:
//! - ИИ-служба и модули: `submit`, `request_right`;
//! - серверы инструментов: `report`, и они же готовят `Facts`;
//! - экран доверия, то есть человек: всё остальное.

pub mod commitment;
pub mod registry;

use registry::{Need, Tool};
use std::collections::{BTreeMap, BTreeSet};

/// Кто просит.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Actor {
    Agent,
    Module,
}

/// Чем человек ответил.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Touch,
    Voice,
}

/// Просьба вызвать инструмент. Всё здесь написал тот, кто просит, верить этому нельзя.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Request {
    pub case: Option<String>,
    pub tool: String,
    pub object: String,
    /// Куда, если объекта два (`files.move`).
    pub object_to: Option<String>,
    /// Объяснение от ИИ. Показывается человеку как слова ИИ и в журнал не пишется.
    pub reason: String,
}

/// Что на самом деле произойдёт. Это сообщает сервер инструмента, не ИИ:
/// иначе ИИ мог бы занизить сумму или скрыть гостей.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Facts {
    /// Сумма в наименьших единицах валюты.
    pub amount: Option<u64>,
    pub touches_others: bool,
    pub reversible: bool,
    /// Просит свой ИИ по слову человека. Без этого вопрос задаётся и о мелком (ADR 0029).
    pub own: bool,
    /// Просит подключённый агент, и человек разрешил ему мелкое и команды насовсем (ADR 0030).
    pub trusted: bool,
    /// Просьба человека, ради которой ИИ это делает. Номер ставит `agos-agent`, не модель (ADR 0038).
    pub task: u64,
    /// Текст, который уйдёт. В журнал не пишется.
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// Ровно этот объект.
    Object(String),
    /// Эта папка и всё внутри.
    Folder(String),
}

/// Право дела на конкретный объект.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Right {
    pub case: String,
    pub tools: Vec<String>,
    pub scope: Scope,
    /// Сколько можно потратить всего. Без предела право не покрывает действия с деньгами.
    pub limit: Option<u64>,
    /// Время конца в секундах Unix. Закрытие дела отзывает право в любом случае.
    pub expires: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    pub id: u64,
    pub right: Right,
    pub spent: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Обычное изменение: уровень риска требует «да».
    Change,
    /// У дела нет права на этот объект.
    NewRight,
    /// Право есть, но сумма в него не укладывается.
    OverLimit,
}

/// Что показать на экране доверия.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub id: u64,
    pub actor: Actor,
    pub what: String,
    pub request: Request,
    pub facts: Facts,
    /// Заполнено, если человек решает о постоянном праве, а не о разовом действии.
    pub right: Option<Right>,
    pub level: u8,
    pub why: Why,
    /// Голоса недостаточно: нужна клавиша или касание на экране доверия. Так с уровня 2 (решение Марса, ADR 0055).
    pub touch_only: bool,
}

/// Обратное действие, которое сообщил сервер инструмента.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inverse {
    pub tool: String,
    pub object: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Можно выполнить один раз. `inverse` заполнено, если это отмена.
    Allowed { journal_id: u64, inverse: Option<Inverse> },
    Ask(Box<Question>),
    Denied { reason: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Allowed,
    Denied,
    Waiting,
}

/// Запись для agos-journal. Поля для текста и объяснения здесь нет, чтобы секрет не попал в журнал.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub actor: &'static str,
    pub case: Option<String>,
    pub tool: String,
    pub object: String,
    pub level: u8,
    pub verdict: Verdict,
    pub confirmed_by: Option<Input>,
    pub grant: Option<u64>,
    pub note: String,
}

/// Журнал. Если запись не удалась, действие не разрешается.
pub trait Journal {
    fn append(&mut self, e: Entry) -> Result<u64, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Journal(String),
    /// Вопрос уже закрыт или его не было.
    NoQuestion,
    /// Голосом это подтвердить нельзя. Вопрос остаётся открытым.
    NeedsTouch,
    Refused(&'static str),
}

pub type Res<T> = Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Failed,
    Done,
    Undoing,
    Undone,
}

struct Action {
    journal_id: u64,
    small: bool,
    case: Option<String>,
    objects: Vec<String>,
    /// Из какого права и сколько списано.
    spent: Option<(u64, u64)>,
    inverse: Option<Inverse>,
    /// Номер записи, которую отменяет это действие.
    undoes: Option<u64>,
    state: State,
}

struct Pending {
    q: Question,
    grants: Vec<u64>,
}

enum Check {
    Allow { level: u8, grants: Vec<u64> },
    Ask { level: u8, why: Why, grants: Vec<u64> },
    Deny { level: u8, why: String },
}

/// Инструменты, которые действуют от root по открытому sudo (ADR 0066, 0073).
const ROOT: &[&str] = &["system.run", "kernel.change", "kernel.build"];

/// Номер открытого sudo в списке `held`.
pub const SUDO: u64 = u64::MAX;

pub struct Broker<J: Journal> {
    pub journal: J,
    open: BTreeSet<String>,
    grants: Vec<Grant>,
    pending: BTreeMap<u64, Pending>,
    actions: Vec<Action>,
    scenes: BTreeMap<String, BTreeSet<String>>,
    scene: String,
    stopped: bool,
    /// Просьба, на системные дела которой человек уже сказал «да», и до какого времени это действует.
    agreed: Option<(u64, u64)>,
    /// Человек открыл ИИ команды от root. Живёт в памяти службы: после выключения спросят снова (ADR 0066).
    sudo: bool,
    /// Экран заблокирован: вопросов не задаём, отвечать на них некому.
    locked: bool,
    last_id: u64,
}

/// Инструменты, которые нажимают на кнопку или ссылку: в `Facts::text` у них надпись.
// Стол агента (ADR 0054) проверяется так же, как экран человека.
const PRESSES: &[&str] = &["window.follow", "window.press", "desk.follow", "desk.press"];

/// Дольше одно «да» не живёт, даже если дело не кончилось.
const TASK: u64 = 3600;
const LOCKED: &str = "Экран заблокирован. Спросите после разблокировки";
const NO_CASE: &str = "Для этого нужно дело";
const CLOSED: &str = "Дело закрыто";

/// Строка, которую не стыдно показать человеку: без управляющих знаков и знаков,
/// меняющих направление письма, чтобы ею нельзя было исказить вопрос.
fn clean(s: &str, max: usize) -> bool {
    s.chars().count() <= max
        && !s.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
}

/// Полный путь внутри /home без «.», «..» и двойных черт. Ссылки в файловой системе проверяет agos-tools.
fn home_path(p: &str) -> bool {
    p.strip_prefix("/home/").is_some_and(|r| r.split('/').all(|x| !x.is_empty() && x != "." && x != ".."))
}

fn inside(path: &str, folder: &str) -> bool {
    path == folder || path.strip_prefix(folder).is_some_and(|r| r.starts_with('/'))
}

impl Right {
    fn covers(&self, case: &str, tool: &str, object: &str, now: u64) -> bool {
        self.case == case
            && self.expires.is_none_or(|t| now < t)
            && self.tools.iter().any(|t| t == tool)
            && match &self.scope {
                Scope::Object(o) => o == object,
                Scope::Folder(f) => inside(object, f),
            }
    }

    fn check(&self) -> Result<(), &'static str> {
        if self.tools.is_empty() {
            return Err("Право ни на что");
        }
        let mut file = false;
        for t in &self.tools {
            let t = registry::find(t).ok_or("Такого инструмента нет")?;
            if t.need == Need::Human {
                return Err("Такое право выдать нельзя");
            }
            file |= t.need == Need::File;
        }
        let (Scope::Object(o) | Scope::Folder(o)) = &self.scope;
        if o.is_empty() || !clean(o, 4096) {
            return Err("Право выдаётся на конкретный объект");
        }
        if file && !home_path(o) {
            return Err("Файлы доступны только внутри /home");
        }
        // Право на весь домашний каталог — это право на категорию, а не на объект.
        if matches!(self.scope, Scope::Folder(_)) && (!file || o.split('/').count() < 4) {
            return Err("Нужна конкретная папка");
        }
        Ok(())
    }
}

impl<J: Journal> Broker<J> {
    pub fn new(journal: J) -> Self {
        Broker {
            journal,
            open: BTreeSet::new(),
            grants: vec![],
            pending: BTreeMap::new(),
            actions: vec![],
            scenes: BTreeMap::new(),
            scene: String::new(),
            stopped: false,
            agreed: None,
            sudo: false,
            locked: false,
            last_id: 0,
        }
    }

    fn next_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    // ---------- ИИ-служба и модули ----------

    /// Единственный вход для вызова инструмента.
    pub fn submit(&mut self, actor: Actor, request: Request, facts: Facts, now: u64) -> Res<Decision> {
        match self.check(actor, &request, &facts, now) {
            Check::Deny { level, why } => self.deny(actor, &request, level, why),
            Check::Allow { level, grants } => self.allow(actor, &request, &facts, level, &grants, None),
            Check::Ask { level, .. } if self.locked => self.deny(actor, &request, level, LOCKED.into()),
            Check::Ask { level, why, grants } => {
                let what = registry::find(&request.tool).map_or(String::new(), |t| t.what.into());
                // Правила самого ИИ меняются только рукой: чужой голос их не перепишет.
                let touch_only = level >= 2 || why != Why::Change || request.tool.ends_with("_rules");
                self.ask(Question { id: 0, actor, what, request, facts, right: None, level, why, touch_only }, grants)
            }
        }
    }

    /// ИИ просит постоянное право для дела. Выдаёт его только человек и ровно то, что показано.
    pub fn request_right(&mut self, actor: Actor, right: Right, reason: String) -> Res<Decision> {
        let (Scope::Object(o) | Scope::Folder(o)) = &right.scope;
        let request = Request { case: Some(right.case.clone()), tool: "permissions.grant".into(), object: o.clone(), object_to: None, reason };
        let no = if actor == Actor::Module {
            Err("Модуль не может расширить свои права")
        } else if self.stopped {
            Err("ИИ остановлен")
        } else if self.locked {
            Err(LOCKED)
        } else if !self.open.contains(&right.case) {
            Err(CLOSED)
        } else if !clean(&request.reason, 200) {
            Err("Объяснение нельзя показать человеку")
        } else {
            right.check()
        };
        if let Err(why) = no {
            return self.deny(actor, &request, 3, why.into());
        }
        let q = Question { id: 0, actor, what: "Выдать новое право".into(), request, facts: Facts::default(), right: Some(right), level: 3, why: Why::NewRight, touch_only: true };
        self.ask(q, vec![])
    }

    /// Отказ до правил: просьбу нельзя выполнить. В журнал она всё равно попадает.
    pub fn refuse(&mut self, actor: Actor, request: &Request, why: &str) -> Res<Decision> {
        let level = registry::find(&request.tool).map_or(4, |t| t.level);
        self.deny(actor, request, level, why.into())
    }

    // ---------- серверы инструментов ----------

    /// Чем закончилось разрешённое действие. Неудача возвращает сумму в право.
    pub fn report(&mut self, journal_id: u64, ok: bool, inverse: Option<Inverse>) -> Res<()> {
        let i = self.actions.iter().position(|a| a.journal_id == journal_id && a.state == State::Running).ok_or(Error::Refused("Такое действие не выполняется"))?;
        let undoes = self.actions[i].undoes;
        // Отмена не может быть опаснее уровня 2 и сама не отменяется.
        let inverse = inverse.filter(|v| undoes.is_none() && registry::find(&v.tool).is_some_and(|t| t.level <= 2 && t.need != Need::Human));
        self.actions[i].state = if ok { State::Done } else { State::Failed };
        self.actions[i].inverse = inverse.filter(|_| ok);
        if !ok {
            self.refund(i);
        }
        if let Some(o) = undoes.and_then(|id| self.actions.iter().position(|a| a.journal_id == id)) {
            self.actions[o].state = if ok { State::Undone } else { State::Done };
            if ok {
                self.refund(o);
            }
        }
        Ok(())
    }

    // ---------- человек через экран доверия ----------

    /// Ответ человека. Каждый вопрос срабатывает один раз.
    pub fn resolve(&mut self, id: u64, yes: bool, by: Input, now: u64) -> Res<Decision> {
        let p = self.pending.get(&id).ok_or(Error::NoQuestion)?;
        if yes && by == Input::Voice && p.q.touch_only {
            return Err(Error::NeedsTouch);
        }
        let Some(Pending { q, .. }) = self.pending.remove(&id) else { return Err(Error::NoQuestion) };
        if !yes {
            self.log("human", &q.request, q.level, Verdict::Denied, Some(by), None, "Человек отказал")?;
            return Ok(Decision::Denied { reason: "Человек отказал".into() });
        }
        if let Some(right) = q.right {
            let journal_id = self.put_grant(right, by)?;
            return Ok(Decision::Allowed { journal_id, inverse: None });
        }
        // Одно «да» на дело: дальше до его конца о системном не спрашиваем (решение Марса, ADR 0038).
        if q.facts.own && q.facts.task != 0 && registry::find(&q.request.tool).is_some_and(|t| t.whole) {
            self.agreed = Some((q.facts.task, now + TASK));
        }
        // Решение Марса, ADR 0066: после одного «да» клавишей команды от root идут без вопроса до выключения.
        if ROOT.contains(&q.request.tool.as_str()) && q.actor == Actor::Agent {
            self.sudo = true;
        }
        // Пока вопрос ждал, могли смениться сцена, право или остаток суммы.
        match self.check(q.actor, &q.request, &q.facts, now) {
            Check::Deny { level, why } => self.deny(q.actor, &q.request, level, why),
            Check::Ask { level, why, .. } if level > q.level || (why != q.why && why != Why::Change) => {
                self.deny(q.actor, &q.request, level, "Условия изменились, нужно спросить заново".into())
            }
            Check::Ask { level, grants, .. } | Check::Allow { level, grants } => self.allow(q.actor, &q.request, &q.facts, level, &grants, Some(by)),
        }
    }

    /// Вопрос снят без ответа человека: вышло время или просьбу отозвали.
    pub fn withdraw(&mut self, id: u64, why: &str) -> Res<()> {
        let Pending { q, .. } = self.pending.remove(&id).ok_or(Error::NoQuestion)?;
        self.log(actor_name(q.actor), &q.request, q.level, Verdict::Denied, None, None, why).map(|_| ())
    }

    pub fn questions(&self) -> impl Iterator<Item = &Question> {
        self.pending.values().map(|p| &p.q)
    }

    pub fn grants(&self, case: &str) -> impl Iterator<Item = &Grant> {
        self.grants.iter().filter(move |g| g.right.case == case)
    }

    /// Человек сам выдаёт право, без просьбы ИИ.
    pub fn grant(&mut self, right: Right) -> Res<u64> {
        if !self.open.contains(&right.case) {
            return Err(Error::Refused(CLOSED));
        }
        right.check().map_err(Error::Refused)?;
        self.put_grant(right, Input::Touch)?;
        Ok(self.last_id)
    }

    /// Отзыв права. Вопросы, которые на него опирались, снимаются.
    pub fn revoke(&mut self, id: u64) -> Res<()> {
        let i = self.grants.iter().position(|g| g.id == id).ok_or(Error::Refused("Такого права нет"))?;
        let g = self.grants.remove(i);
        self.pending.retain(|_, p| !p.grants.contains(&id));
        self.log_revoked(&g)
    }

    /// Блокировка экрана (ADR 0062): ждущие вопросы снимаются, «одно да» кончается,
    /// новые вопросы до разблокировки не задаются. Действует сразу, даже без журнала.
    pub fn set_locked(&mut self, on: bool) -> Res<()> {
        self.locked = on;
        if !on {
            return Ok(());
        }
        self.agreed = None;
        let mut logged = Ok(());
        for Pending { q, .. } in std::mem::take(&mut self.pending).into_values() {
            let l = self.log(actor_name(q.actor), &q.request, q.level, Verdict::Denied, None, None, "Экран заблокирован");
            logged = logged.and(l.map(|_| ()));
        }
        logged
    }

    /// Всё, что сейчас действует без нового вопроса: номер для отзыва и слова для человека.
    /// Номер 0 у «одного да» на просьбу, остальные номера это права дел.
    pub fn held(&self, now: u64) -> Vec<(u64, String)> {
        let one = self.agreed.filter(|(_, until)| now < *until).map(|_| (0, "Системные шаги без вопросов, пока идёт эта просьба".to_string()));
        let grants = self.grants.iter().filter(|g| g.right.expires.is_none_or(|t| now < t)).map(|g| {
            let (Scope::Object(o) | Scope::Folder(o)) = &g.right.scope;
            let what: Vec<&str> = g.right.tools.iter().filter_map(|t| registry::find(t)).map(|t| t.what).collect();
            (g.id, format!("Дело «{}»: {} в {o}", g.right.case, what.join(", ").to_lowercase()))
        });
        let sudo = self.sudo.then(|| (SUDO, "Команды от root без вопроса, до выключения".to_string()));
        one.into_iter().chain(sudo).chain(grants).collect()
    }

    /// Человек забирает то, что показал `held`.
    pub fn release(&mut self, id: u64) -> Res<()> {
        if id == SUDO {
            if !std::mem::take(&mut self.sudo) {
                return Err(Error::Refused("Такого права нет"));
            }
            return self.note("permissions.revoke", "", 1, "Команды от root без вопроса отозваны").map(|_| ());
        }
        if id != 0 {
            return self.revoke(id);
        }
        self.agreed.take().ok_or(Error::Refused("Такого права нет"))?;
        self.note("permissions.revoke", "", 1, "«Да» на системные шаги отозвано").map(|_| ())
    }

    /// Просьба человека выполнена до конца: её «одно да» больше не нужно (ADR 0038).
    pub fn finish(&mut self, task: u64) {
        if self.agreed.is_some_and(|(t, _)| t == task) {
            self.agreed = None;
        }
    }

    /// Открывает новое дело или закрытое снова. Прежние права не возвращаются.
    pub fn open_case(&mut self, case: &str) -> Res<()> {
        if case.is_empty() || case.contains('/') || !clean(case, 200) {
            return Err(Error::Refused("Неверное имя дела"));
        }
        if self.open.contains(case) {
            return Err(Error::Refused("Дело уже открыто"));
        }
        self.note("case.create", case, 1, "Дело открыто, без прав")?;
        self.open.insert(case.into());
        Ok(())
    }

    /// Закрывает дело: права отозваны, вопросы сняты. Возвращает, сколько прав отозвано.
    pub fn close_case(&mut self, case: &str) -> Res<usize> {
        if !self.open.contains(case) {
            return Err(Error::Refused(CLOSED));
        }
        let gone = self.drop_case(case);
        self.note("case.close", case, 1, "Дело закрыто")?;
        for g in &gone {
            self.log_revoked(g)?;
        }
        Ok(gone.len())
    }

    /// Аварийная остановка. Действует сразу, даже если журнал не ответил.
    pub fn set_stopped(&mut self, on: bool) -> Res<()> {
        if !on {
            self.note("agent.stop", "", 1, "ИИ снова работает")?;
            self.stopped = false;
            return Ok(());
        }
        self.stopped = true;
        self.agreed = None;
        self.sudo = false;
        self.pending.clear();
        self.note("agent.stop", "", 1, "ИИ остановлен").map(|_| ())
    }

    /// Сцена — это имя и список запрещённых инструментов. Разрешить что-либо она не может.
    pub fn save_scene(&mut self, name: &str, deny: &[&str]) -> Res<()> {
        if name.is_empty() || !clean(name, 24) {
            return Err(Error::Refused("Название сцены: от 1 до 24 символов"));
        }
        if deny.iter().any(|t| registry::find(t).is_none()) {
            return Err(Error::Refused("Такого инструмента нет"));
        }
        self.note("scene.save", name, 1, "Сцена сохранена")?;
        self.scenes.insert(name.into(), deny.iter().map(|t| t.to_string()).collect());
        Ok(())
    }

    pub fn switch_scene(&mut self, name: &str) -> Res<()> {
        if !self.scenes.contains_key(name) {
            return Err(Error::Refused("Такой сцены нет"));
        }
        self.note("scene.switch", name, 0, "Сцена включена")?;
        self.scene = name.into();
        Ok(())
    }

    pub fn scene(&self) -> &str {
        &self.scene
    }

    /// Отмена кнопкой человека. Работает и при остановленном ИИ.
    pub fn undo(&mut self, journal_id: u64) -> Res<Decision> {
        let i = self.undoable(journal_id).map_err(Error::Refused)?;
        let r = Request { case: self.actions[i].case.clone(), tool: "journal.undo".into(), object: journal_id.to_string(), ..Default::default() };
        let id = self.log("human", &r, 1, Verdict::Allowed, Some(Input::Touch), None, "")?;
        Ok(self.start_undo(i, id))
    }

    /// Последнее действие, которое ещё можно отменить.
    pub fn last_undoable(&self) -> Option<u64> {
        self.actions.iter().rev().map(|a| a.journal_id).find(|id| self.undoable(*id).is_ok())
    }

    // ---------- правила ----------

    fn check(&self, actor: Actor, r: &Request, f: &Facts, now: u64) -> Check {
        let Some(tool) = registry::find(&r.tool) else { return Check::Deny { level: 4, why: "Такого инструмента нет".into() } };
        let level = match self.level(tool, r, f) {
            Ok(l) => l,
            Err(why) => return Check::Deny { level: tool.level, why },
        };
        if let Err(why) = self.allowed_at_all(actor, tool, r, f) {
            return Check::Deny { level, why };
        }
        let mut grants = vec![];
        let mut why = Why::Change;
        // Модулю право нужно на всё, ИИ — на то, что уже существует: файлы, события, люди.
        if actor == Actor::Module || matches!(tool.need, Need::Right | Need::File) {
            let Some(case) = &r.case else { return Check::Deny { level, why: NO_CASE.into() } };
            for object in std::iter::once(&r.object).chain(&r.object_to) {
                let fits = |g: &Grant| f.amount.is_none_or(|a| g.right.limit.is_some_and(|l| g.spent.checked_add(a).is_some_and(|s| s <= l)));
                let all = || self.grants.iter().filter(|g| g.right.covers(case, tool.name, object, now));
                match all().find(|g| fits(g)).or_else(|| all().next()) {
                    Some(g) => {
                        grants.push(g.id);
                        if !fits(g) && why == Why::Change {
                            why = Why::OverLimit;
                        }
                    }
                    None if actor == Actor::Module => return Check::Deny { level, why: "У дела нет такого права".into() },
                    None => why = Why::NewRight,
                }
            }
        }
        let small = level == 1 && self.small(tool, r);
        // Команда агента заперта в папке «Агенты», без сети и файлов человека.
        let alone = f.trusted && tool.name == "cli.run" && level == tool.level;
        let agreed = f.own && tool.whole && level == tool.level && self.agreed.is_some_and(|(task, until)| task == f.task && now < until);
        // Команды от root, открытые человеком до выключения (ADR 0066). Журнал остаётся.
        // Чтение ядра открывается тем же «да»: для подключённого ИИ это те же сведения, что и из root.
        let sudo = self.sudo && !self.locked && actor == Actor::Agent && (ROOT.contains(&tool.name) || tool.name == "kernel.read") && level == tool.level;
        let free = sudo || agreed || level == 0 || actor == Actor::Agent && f.amount.is_none() && ((f.own || f.trusted) && small || alone);
        if free && why == Why::Change { Check::Allow { level, grants } } else { Check::Ask { level, why, grants } }
    }

    /// Мелкое ли дело. Отмена мелкая, если мелким было то, что отменяют.
    fn small(&self, tool: &Tool, r: &Request) -> bool {
        tool.small && (tool.name != "journal.undo" || self.actions.iter().any(|a| a.small && r.object == a.journal_id.to_string()))
    }

    /// Уровень может только повыситься относительно реестра.
    fn level(&self, tool: &Tool, r: &Request, f: &Facts) -> Result<u8, String> {
        if tool.name == "scene.switch" {
            let new = self.scenes.get(&r.object).ok_or("Такой сцены нет")?;
            // Если новая сцена снимает запрет текущей, ИИ получил бы больше, чем сейчас. Нужно «да».
            return Ok(if self.scenes.get(&self.scene).is_none_or(|old| old.is_subset(new)) { 0 } else { 1 });
        }
        // Надпись кнопки сообщил инструмент. «Удалить» и «Оплатить» ждут «да», даже если он назвал дело мелким (ADR 0055).
        let serious = PRESSES.contains(&tool.name) && commitment::consequence(&f.text).is_some();
        let level = if f.touches_others && tool.level == 1 { 2 } else { tool.level };
        Ok(if serious { level.max(2) } else { level })
    }

    /// Запреты, которые не снимает ни право, ни «да» человека.
    fn allowed_at_all(&self, actor: Actor, tool: &Tool, r: &Request, f: &Facts) -> Result<(), String> {
        let no = |s: &str| Err(s.to_string());
        if tool.level >= 4 || tool.need == Need::Human {
            return no("Это может только человек в настройках");
        }
        if self.stopped {
            return no("ИИ остановлен");
        }
        if self.scenes.get(&self.scene).is_some_and(|d| d.contains(tool.name)) {
            return Err(format!("Сцена «{}» это запрещает", self.scene));
        }
        match &r.case {
            Some(c) if !self.open.contains(c) => return no(CLOSED),
            None if actor == Actor::Module || matches!(tool.need, Need::Right | Need::File | Need::OwnCase) => return no(NO_CASE),
            _ => {}
        }
        let objects = || std::iter::once(&r.object).chain(&r.object_to);
        if objects().any(|o| !clean(o, 4096)) || !clean(&r.reason, 200) {
            return no("Такой запрос нельзя показать человеку");
        }
        if matches!(tool.need, Need::Right | Need::File) && r.object.is_empty() {
            return no("Не указан объект");
        }
        if tool.need == Need::File && !objects().all(|o| home_path(o)) {
            return no("Файлы доступны только внутри /home");
        }
        // Второй объект есть только у перемещения. Иначе он попал бы в вопрос без проверки.
        if (tool.name == "files.move") != r.object_to.is_some() {
            return no("Неверное число объектов");
        }
        if tool.shows_text && f.text.trim().is_empty() {
            return no("Нечего показать человеку: текст пуст");
        }
        if tool.need == Need::OwnCase {
            let own = r.case.as_deref().unwrap_or_default();
            let ok = if tool.name == "case.close" { r.object == own } else { r.object != own && inside(&r.object, own) };
            if !ok {
                return no("Это чужое дело");
            }
        }
        if tool.name == "case.create" && (r.object.is_empty() || r.object.contains('/') || self.open.contains(&r.object)) {
            return no("Такое дело уже есть или имя неверное");
        }
        if tool.name == "journal.undo" {
            let i = r.object.parse().map_err(|_| "Неверный номер записи").and_then(|id| self.undoable(id))?;
            if r.case.is_some() && r.case != self.actions[i].case {
                return no("Это чужое дело");
            }
        }
        Ok(())
    }

    /// Отменить можно один раз и только если с тем же объектом позже ничего не делали.
    fn undoable(&self, journal_id: u64) -> Result<usize, &'static str> {
        let i = self.actions.iter().position(|a| a.journal_id == journal_id).ok_or("Такого действия в журнале нет")?;
        let a = &self.actions[i];
        match a.state {
            State::Undone | State::Undoing => return Err("Уже отменено"),
            State::Running => return Err("Действие ещё выполняется"),
            State::Failed => return Err("Действие не выполнилось"),
            State::Done => {}
        }
        if a.inverse.is_none() {
            return Err("Это действие отменить нельзя");
        }
        if a.case.as_ref().is_some_and(|c| !self.open.contains(c)) {
            return Err(CLOSED);
        }
        let later = |b: &Action| !matches!(b.state, State::Failed | State::Undone) && b.objects.iter().any(|o| a.objects.contains(o));
        if self.actions[i + 1..].iter().any(later) {
            return Err("Сначала отмените более позднее изменение");
        }
        Ok(i)
    }

    // ---------- изменения состояния ----------

    fn ask(&mut self, mut q: Question, grants: Vec<u64>) -> Res<Decision> {
        self.log(actor_name(q.actor), &q.request, q.level, Verdict::Waiting, None, grants.first().copied(), "")?;
        q.id = self.next_id();
        self.pending.insert(q.id, Pending { q: q.clone(), grants });
        Ok(Decision::Ask(Box::new(q)))
    }

    fn deny(&mut self, actor: Actor, r: &Request, level: u8, why: String) -> Res<Decision> {
        self.log(actor_name(actor), r, level, Verdict::Denied, None, None, &why)?;
        Ok(Decision::Denied { reason: why })
    }

    /// Сначала запись в журнал, потом изменение: без журнала ничего не разрешается.
    fn allow(&mut self, actor: Actor, r: &Request, f: &Facts, level: u8, grants: &[u64], by: Option<Input>) -> Res<Decision> {
        let agreed = by.is_none() && registry::find(&r.tool).is_some_and(|t| t.whole);
        let journal_id = self.log(actor_name(actor), r, level, Verdict::Allowed, by, grants.first().copied(), if agreed { "Разрешено вместе со всем делом" } else { "" })?;
        match r.tool.as_str() {
            // Это меняет состояние самого брокера, отдельного сервера у этих инструментов нет.
            "case.create" => {
                self.open.insert(r.object.clone());
            }
            "case.close" => {
                for g in self.drop_case(&r.object) {
                    self.log_revoked(&g)?;
                }
            }
            "scene.switch" => self.scene = r.object.clone(),
            "journal.undo" => {
                let i = r.object.parse().map_err(|_| "Неверный номер записи").and_then(|id| self.undoable(id)).map_err(Error::Refused)?;
                return Ok(self.start_undo(i, journal_id));
            }
            _ if level > 0 => {
                let spent = f.amount.zip(grants.first().copied()).map(|(a, g)| (g, a));
                if let Some((g, a)) = spent
                    && let Some(g) = self.grants.iter_mut().find(|x| x.id == g)
                {
                    g.spent = g.spent.saturating_add(a);
                }
                // У настройки объект это новое значение, а меняется всегда одно и то же.
                let setting = matches!(r.tool.as_str(), "audio.volume" | "display.brightness").then_some(&r.tool);
                let objects = std::iter::once(&r.object).chain(&r.object_to).filter(|o| !o.is_empty() && setting.is_none()).chain(setting).cloned().collect();
                self.actions.push(Action { journal_id, small: registry::find(&r.tool).is_some_and(|t| t.small), case: r.case.clone(), objects, spent, inverse: None, undoes: None, state: State::Running });
            }
            _ => {}
        }
        Ok(Decision::Allowed { journal_id, inverse: None })
    }

    fn start_undo(&mut self, i: usize, journal_id: u64) -> Decision {
        self.actions[i].state = State::Undoing;
        let (undoes, case, inverse) = (Some(self.actions[i].journal_id), self.actions[i].case.clone(), self.actions[i].inverse.clone());
        self.actions.push(Action { journal_id, small: false, case, objects: vec![], spent: None, inverse: None, undoes, state: State::Running });
        Decision::Allowed { journal_id, inverse }
    }

    fn refund(&mut self, i: usize) {
        if let Some((g, a)) = self.actions[i].spent.take()
            && let Some(g) = self.grants.iter_mut().find(|x| x.id == g)
        {
            g.spent = g.spent.saturating_sub(a);
        }
    }

    fn put_grant(&mut self, right: Right, by: Input) -> Res<u64> {
        let (Scope::Object(o) | Scope::Folder(o)) = &right.scope;
        let r = Request { case: Some(right.case.clone()), tool: "permissions.grant".into(), object: o.clone(), ..Default::default() };
        let id = self.next_id();
        let journal_id = self.log("human", &r, 3, Verdict::Allowed, Some(by), Some(id), &right.tools.join(", "))?;
        self.grants.push(Grant { id, right, spent: 0 });
        Ok(journal_id)
    }

    fn drop_case(&mut self, case: &str) -> Vec<Grant> {
        self.open.remove(case);
        self.pending.retain(|_, p| p.q.request.case.as_deref() != Some(case));
        let (gone, kept) = std::mem::take(&mut self.grants).into_iter().partition(|g| g.right.case == case);
        self.grants = kept;
        gone
    }

    // ---------- журнал ----------

    #[allow(clippy::too_many_arguments)]
    fn log(&mut self, actor: &'static str, r: &Request, level: u8, verdict: Verdict, confirmed_by: Option<Input>, grant: Option<u64>, note: &str) -> Res<u64> {
        let object = match &r.object_to {
            Some(to) => format!("{} -> {to}", r.object),
            None => r.object.clone(),
        };
        let e = Entry { actor, case: r.case.clone(), tool: r.tool.clone(), object, level, verdict, confirmed_by, grant, note: note.into() };
        self.journal.append(e).map_err(Error::Journal)
    }

    fn note(&mut self, tool: &str, object: &str, level: u8, note: &str) -> Res<u64> {
        let case = tool.starts_with("case.").then(|| object.to_string());
        let r = Request { case, tool: tool.into(), object: object.into(), ..Default::default() };
        self.log("human", &r, level, Verdict::Allowed, Some(Input::Touch), None, note)
    }

    fn log_revoked(&mut self, g: &Grant) -> Res<()> {
        let (Scope::Object(o) | Scope::Folder(o)) = &g.right.scope;
        let r = Request { case: Some(g.right.case.clone()), tool: "permissions.revoke".into(), object: o.clone(), ..Default::default() };
        self.log("human", &r, 1, Verdict::Allowed, None, Some(g.id), &g.right.tools.join(", ")).map(|_| ())
    }
}

fn actor_name(a: Actor) -> &'static str {
    match a {
        Actor::Agent => "agos-agent",
        Actor::Module => "module",
    }
}
