//! Память своего ИИ (ADR 0038): недавний разговор, факты о человеке, привычки и опыт удачных дел.
//!
//! Всё лежит в `/var/agos/ai`, читает только `agos-agent` и служба самообучения. Наружу ничего не уходит.
//! Что запомнить и что забыть, решает код по словам человека, а не модель: маленькая модель
//! говорит «запомнил» и ничего не делает.

use agos_control::clock;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

const MAX_FACTS: usize = 40;
const MAX_FACT: usize = 200;
/// Столько знаков фактов видит модель. Дальше они вытесняют сам разговор.
const FACTS_SHOWN: usize = 1500;
const MAX_LESSONS: usize = 100;
const MAX_TURNS: usize = 6;
/// Через час молчания это уже другой разговор.
const IDLE: u64 = 3600;
/// Результат шага в истории нужен как напоминание, а не целиком.
const OLD_RESULT: usize = 400;
const MAX_TALKS: u64 = 8 << 20;

/// Удачное дело: какими словами просили и какие вызовы к нему привели.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Lesson {
    pub id: u64,
    pub question: String,
    pub steps: Vec<(String, String)>,
}

/// Одна просьба и всё, что за ней последовало, в формате OpenAI и без системной части.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Turn {
    pub id: u64,
    pub messages: Vec<Value>,
    /// Функции, которые модель видела.
    pub tools: Vec<String>,
    pub web: bool,
    /// Модель видела файлы или вывод команд человека.
    pub files: bool,
    pub short: bool,
    pub model: String,
    /// Отвечала модель, а не быстрая команда.
    pub learn: bool,
    /// Удачные рабочие шаги. Пусто, если дело не вышло.
    pub steps: Vec<(String, String)>,
    /// Человек сказал, что это неверно.
    pub bad: bool,
    /// Человек ответил «нет», или дело не вышло.
    pub failed: bool,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    facts: Vec<String>,
    /// «Когда я говорю X, делай Y».
    habits: Vec<(String, String)>,
    lessons: Vec<Lesson>,
    turns: Vec<Turn>,
    last: u64,
}

pub struct Memory {
    dir: PathBuf,
    kept: Mutex<Kept>,
}

/// Что служба отвечает сама, без модели.
#[derive(Debug, PartialEq, Eq)]
pub enum Said {
    Answer(String),
    /// Человек поправил: отвечать надо на это, а прошлый ответ был неверным.
    Again(String),
}

fn low(s: &str) -> String {
    s.to_lowercase().replace('ё', "е")
}

fn cut(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.into() } else { s.chars().take(max - 1).chain(['…']).collect() }
}

/// Одна строка без служебных знаков: факт попадает в указания модели.
fn line(s: &str) -> String {
    cut(&crate::skills::clean(s), MAX_FACT)
}

/// Основы значимых слов: «файлы», «файлов» и «файл» это одно.
fn stems(s: &str) -> Vec<String> {
    const EMPTY: &[&str] = &["меня", "мне", "мой", "моя", "мое", "мои", "моем", "моего", "пожалуйста", "можешь", "этот", "этом", "какой", "какая", "какие", "сделай", "чтобы", "надо", "нужно", "есть", "если", "потом", "это", "все", "про"];
    let mut all: Vec<String> = low(s).split(|c: char| !c.is_alphanumeric()).filter(|w| w.chars().count() > 2 && !EMPTY.contains(w)).map(|w| w.chars().take(5).collect()).collect();
    all.sort();
    all.dedup();
    all
}

/// Та же просьба теми же или почти теми же словами. Другое число это другая просьба.
pub fn same(a: &str, b: &str) -> bool {
    let numbers = |s: &str| s.split(|c: char| !c.is_ascii_digit()).filter(|n| !n.is_empty()).map(str::to_string).collect::<Vec<_>>();
    numbers(a) == numbers(b) && (bare(a) == bare(b) || alike(&stems(a), &stems(b)) >= 0.8)
}

/// Доля общих основ, от 0 до 1.
fn alike(a: &[String], b: &[String]) -> f32 {
    let both = a.iter().filter(|w| b.contains(w)).count();
    if both == 0 { 0.0 } else { both as f32 / (a.len() + b.len() - both) as f32 }
}

/// Хвост фразы после одного из начал. Слова человека возвращаются как сказаны, с большими буквами.
fn after<'a>(said: &'a str, starts: &[&str]) -> Option<&'a str> {
    let low = low(said);
    // Обычно длина в байтах не меняется, но не у всех букв.
    if low.len() != said.len() {
        return None;
    }
    starts.iter().find_map(|p| low.strip_prefix(p).filter(|r| r.is_empty() || r.starts_with(|c: char| !c.is_alphanumeric())).and_then(|r| said.get(said.len() - r.len()..))).map(|r| r.trim_start_matches([' ', ',', ':', '.', '!', '-', '—']))
}

fn bare(said: &str) -> String {
    low(said).trim_matches(|c: char| !c.is_alphanumeric()).split_whitespace().collect::<Vec<_>>().join(" ")
}

/// «Когда я говорю «кино», открывай ютуб».
fn habit(said: &str) -> Option<(String, String)> {
    let rest = after(said, &["когда я говорю", "когда я скажу", "если я говорю", "если я скажу", "когда говорю", "если скажу"])?;
    let (word, deed) = match rest.strip_prefix(['«', '"']) {
        Some(r) => r.split_once(['»', '"'])?,
        None => rest.split_once([',', ':', '—'])?,
    };
    let deed = deed.trim_start_matches([' ', ',', ':', '-', '—']);
    let deed = after(deed, &["то"]).unwrap_or(deed);
    let deed = after(deed, &["это значит", "значит", "делай так", "ты"]).unwrap_or(deed).trim_matches([' ', '.', '«', '»', '"']);
    let word = bare(word);
    (!word.is_empty() && !deed.is_empty() && bare(deed) != word).then(|| (word, line(deed)))
}

const REMEMBER: &[&str] = &["запомни пожалуйста", "запомни", "пожалуйста запомни", "учти", "имей в виду", "имей ввиду", "на будущее", "remember that", "remember"];
/// Правило на будущее остаётся вместе с этим словом: без него непонятно, что это не просьба.
const RULE: &[&str] = &["впредь", "с этого момента", "отныне", "from now on"];
const WRONG: &[&str] = &["неправильно", "не правильно", "неверно", "не верно", "не так", "нет не так", "нет, не так", "нет неправильно", "нет, неправильно", "это неправильно", "это неверно", "это не так", "ты ошибся", "ты ошиблась", "ты не прав", "wrong", "that's wrong", "that is wrong"];
/// Только с такими словами разговор может попасть в обучение: пометка `good` от кода этого не даёт.
const PRAISE: &[&str] = &["это верно", "да верно", "да, верно", "так и надо", "так и делай", "всегда делай так", "запомни этот ответ", "молодец", "отлично", "правильно", "все правильно", "верно", "все верно", "супер", "то что надо", "то, что надо", "класс", "умница", "спасибо все получилось", "спасибо, все получилось", "все получилось", "well done", "great"];

impl Memory {
    pub fn open(dir: PathBuf) -> Memory {
        let kept = fs::read(dir.join("memory.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        Memory { dir, kept: Mutex::new(kept) }
    }

    fn lock(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Память о разговоре не важнее самого разговора: не записалась, значит, доживёт до выключения.
    fn save(&self, kept: &Kept) {
        let write = || -> io::Result<()> {
            let (path, part) = (self.dir.join("memory.json"), self.dir.join("memory.new"));
            let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
            f.write_all(&serde_json::to_vec(kept)?)?;
            f.sync_all()?;
            fs::rename(part, path)
        };
        if let Err(e) = write() {
            eprintln!("agos-agent: память: {e}");
        }
    }

    /// Номер новой просьбы. Он же связывает её шаги в одно дело для службы прав.
    pub fn next(&self) -> u64 {
        let mut k = self.lock();
        k.last = (k.last + 1).max(clock::now() * 1000);
        k.last
    }

    /// Привычка: вместо сказанного слова то, что человек под ним понимает.
    pub fn meant(&self, said: &str) -> Option<String> {
        let said = bare(said);
        self.lock().habits.iter().find(|h| h.0 == said).map(|h| h.1.clone())
    }

    /// Просьбы о самой памяти. `on`: включена ли она в настройках.
    pub fn command(&self, said: &str, on: bool) -> Option<Said> {
        let said = said.trim();
        if said.chars().count() > 400 {
            return None;
        }
        let answer = |s: &str| Some(Said::Answer(s.into()));
        let all = bare(said);
        if ["новый разговор", "начнем сначала", "начни новый разговор", "давай начнем сначала", "смени тему", "new chat"].contains(&all.as_str()) {
            let mut k = self.lock();
            k.turns.clear();
            self.save(&k);
            return answer("Начинаем новый разговор");
        }
        if ["что ты помнишь", "что ты обо мне помнишь", "что ты помнишь обо мне", "что ты знаешь обо мне", "что ты обо мне знаешь", "что ты запомнил", "что ты запомнила", "покажи память", "what do you remember"].contains(&all.as_str()) {
            return answer(&self.shown());
        }
        if ["забудь все", "забудь все что знаешь", "забудь все обо мне", "очисти память", "сотри память", "forget everything"].contains(&all.as_str()) {
            let mut k = self.lock();
            *k = Kept { last: k.last, ..Kept::default() };
            self.save(&k);
            return answer(if self.forget_talks(None) { "Всё забыто" } else { "Забыто, но записи разговоров стереть не вышло" });
        }
        if ["забудь этот разговор", "забудь последний разговор", "забудь это", "забудь последнее", "forget this"].contains(&all.as_str()) {
            let mut k = self.lock();
            let ids: Vec<u64> = if all.contains("разговор") { k.turns.iter().map(|t| t.id).collect() } else { k.turns.last().map(|t| t.id).into_iter().collect() };
            if ids.is_empty() {
                return answer("Забывать нечего: разговора ещё не было");
            }
            k.turns.retain(|t| !ids.contains(&t.id));
            k.lessons.retain(|l| !ids.contains(&l.id));
            self.save(&k);
            return answer(if self.forget_talks(Some(&ids)) { "Забыто" } else { "Не получилось стереть запись" });
        }
        if let Some(what) = after(said, &["забудь про", "забудь о том что", "забудь о", "забудь что", "забудь", "forget about", "forget"]).filter(|w| !w.is_empty()) {
            let mut k = self.lock();
            let words = stems(what);
            let about = |s: &str| !words.is_empty() && words.iter().all(|w| stems(s).contains(w));
            let before = k.facts.len() + k.habits.len();
            k.facts.retain(|f| !about(f));
            k.habits.retain(|h| !about(&format!("{} {}", h.0, h.1)) && h.0 != bare(what));
            if before == k.facts.len() + k.habits.len() {
                return answer("Такого в памяти нет. Что есть, покажу на «что ты помнишь»");
            }
            self.save(&k);
            return answer("Забыто");
        }
        let rest = after(said, REMEMBER).filter(|r| !r.is_empty());
        if let Some((word, deed)) = habit(rest.unwrap_or(said)) {
            if !on {
                return answer(OFF);
            }
            let mut k = self.lock();
            k.habits.retain(|h| h.0 != word);
            k.habits.push((word.clone(), deed.clone()));
            let extra = k.habits.len().saturating_sub(MAX_FACTS);
            k.habits.drain(..extra);
            self.save(&k);
            return answer(&format!("Запомнено: «{word}» значит «{deed}»"));
        }
        let name = after(said, &["меня зовут", "мое имя", "my name is"]).filter(|n| (1..=3).contains(&n.split_whitespace().count()));
        let fact = if let Some(n) = name {
            format!("Человека зовут {}", n.trim_end_matches(['.', '!']))
        } else if let Some(r) = rest {
            let r = after(r, &["что", "пожалуйста"]).unwrap_or(r);
            // «Запомни это»: о чём речь, поймёт модель, у неё перед глазами разговор.
            if stems(r).is_empty() || PRAISE.contains(&all.as_str()) { return None } else { r.to_string() }
        } else if RULE.iter().any(|w| after(said, &[w]).is_some_and(|r| !r.is_empty())) {
            said.to_string()
        } else {
            return None;
        };
        if said.ends_with('?') {
            return None;
        }
        answer(&if on { self.remember(&fact) } else { OFF.into() })
    }

    pub fn remember(&self, fact: &str) -> String {
        let fact = line(fact);
        if fact.is_empty() {
            return "Запоминать нечего".into();
        }
        let mut k = self.lock();
        let name = "Человека зовут";
        k.facts.retain(|f| low(f) != low(&fact) && !(fact.starts_with(name) && f.starts_with(name)));
        k.facts.push(fact.clone());
        let extra = k.facts.len().saturating_sub(MAX_FACTS);
        k.facts.drain(..extra);
        self.save(&k);
        format!("Запомнено: {fact}")
    }

    fn shown(&self) -> String {
        let k = self.lock();
        let mut out: Vec<String> = k.facts.clone();
        out.extend(k.habits.iter().map(|h| format!("«{}» значит «{}»", h.0, h.1)));
        if out.is_empty() {
            return "Пока ничего. Скажите «запомни» и то, что нужно помнить".into();
        }
        if !k.lessons.is_empty() {
            out.push(format!("Удачных дел, на которых учусь: {}", k.lessons.len()));
        }
        out.join("\n")
    }

    /// Факты для указаний модели. Новые важнее старых.
    pub fn facts(&self) -> String {
        let (k, mut left) = (self.lock(), FACTS_SHOWN);
        let mut all: Vec<&str> = k.facts.iter().rev().map(String::as_str).take_while(|f| {
            let n = f.chars().count() + 3;
            let fits = n <= left;
            left = left.saturating_sub(n);
            fits
        }).collect();
        all.reverse();
        all.join("\n- ")
    }

    /// Похожее удачное дело.
    pub fn lesson(&self, question: &str) -> Option<Lesson> {
        let words = stems(question);
        let k = self.lock();
        let best = k.lessons.iter().map(|l| (alike(&words, &stems(&l.question)), l)).max_by(|a, b| a.0.total_cmp(&b.0))?;
        (best.0 >= 0.5).then(|| best.1.clone())
    }

    /// Недавний разговор: только просьбы не старше часа молчания.
    pub fn recent(&self) -> Vec<Turn> {
        let k = self.lock();
        let fresh = k.turns.last().is_some_and(|t| clock::now().saturating_sub(t.id / 1000) < IDLE);
        if fresh { k.turns.iter().filter(|t| !t.messages.is_empty()).cloned().collect() } else { vec![] }
    }

    /// Поправка или похвала относится к прошлому ответу, если он был только что.
    pub fn judged(&self, said: &str) -> Option<Said> {
        self.recent().pop()?;
        let all = bare(said);
        if PRAISE.contains(&all.as_str()) {
            let id = self.lock().turns.last().filter(|t| t.learn).map(|t| t.id);
            if let Some(id) = id {
                self.mark(id, "praise", json!({}));
            }
            return Some(Said::Answer("Хорошо".into()));
        }
        // «Не так давно…» это не поправка: после неё идёт знак.
        let start = WRONG.iter().find(|w| after(said, &[w]).is_some() && (all == bare(w) || low(said)[w.len()..].starts_with([',', '.', '!', ':', ' '])))?;
        let sign = low(said).get(start.len()..).is_some_and(|r| r.is_empty() || r.starts_with([',', '.', '!', ':']));
        if !sign {
            return None;
        }
        let fix = after(said, &[start]).unwrap_or("").to_string();
        let mut k = self.lock();
        let t = k.turns.last_mut()?;
        t.bad = true;
        let (id, learn) = (t.id, t.learn);
        // Дорога, которая привела к ошибке, больше не образец.
        k.lessons.retain(|l| l.id != id);
        self.save(&k);
        drop(k);
        if learn {
            self.mark(id, "bad", json!({"fix": fix}));
        }
        Some(if stems(&fix).is_empty() { Said::Answer("Понятно, это неверно. Скажите, как правильно".into()) } else { Said::Again(said.into()) })
    }

    /// Записать, чем кончилась просьба. `on`: включена ли память в настройках.
    pub fn done(&self, turn: Turn, on: bool) {
        let mut k = self.lock();
        let fresh = k.turns.last().filter(|t| clock::now().saturating_sub(t.id / 1000) < IDLE).cloned();
        if fresh.is_none() {
            k.turns.clear();
        }
        let failed = fresh.filter(|t| t.bad);
        // Быстрая команда не разговор с моделью, учиться на ней нечему.
        if on && turn.learn {
            let talk = json!({"id": turn.id, "time": clock::iso(turn.id / 1000), "messages": turn.messages, "tools": turn.tools, "web": turn.web, "files": turn.files, "short": turn.short, "model": turn.model});
            self.append(&talk);
            let good = turn.steps.len() > 1;
            if let Some(f) = failed.as_ref().filter(|f| f.learn && !turn.steps.is_empty()) {
                self.mark(turn.id, "good", json!({"instead": f.id}));
            } else if good {
                self.mark(turn.id, "good", json!({}));
            }
            if !turn.steps.is_empty() {
                // После поправки образец относится к первой просьбе: её и повторят.
                let asked = |t: &Turn| t.messages.first().and_then(|m| m["content"].as_str()).unwrap_or("").to_string();
                let question = cut(&asked(failed.as_ref().unwrap_or(&turn)), 300);
                let words = stems(&question);
                k.lessons.retain(|l| alike(&stems(&l.question), &words) < 0.8);
                let steps = turn.steps.iter().filter(|s| s.0 != "pc_specs" && s.1.chars().count() <= 300).take(6).cloned().collect::<Vec<_>>();
                if !steps.is_empty() && !words.is_empty() {
                    k.lessons.push(Lesson { id: turn.id, question, steps });
                }
                let extra = k.lessons.len().saturating_sub(MAX_LESSONS);
                k.lessons.drain(..extra);
            }
        }
        k.turns.push(turn);
        let extra = k.turns.len().saturating_sub(MAX_TURNS);
        k.turns.drain(..extra);
        for m in k.turns.iter_mut().flat_map(|t| &mut t.messages).filter(|m| m["role"] == "tool") {
            m["content"] = cut(m["content"].as_str().unwrap_or(""), OLD_RESULT).into();
        }
        if on {
            self.save(&k);
        }
    }

    fn append(&self, v: &Value) {
        let path = self.dir.join("talks.jsonl");
        if fs::metadata(&path).is_ok_and(|m| m.len() > MAX_TALKS) {
            self.shorten(&path);
        }
        let add = || OpenOptions::new().append(true).create(true).mode(0o600).open(&path)?.write_all(format!("{v}\n").as_bytes());
        if let Err(e) = add() {
            eprintln!("agos-agent: разговоры: {e}");
        }
    }

    fn mark(&self, id: u64, mark: &str, more: Value) {
        let mut v = json!({"id": id, "mark": mark});
        if let (Some(to), Some(from)) = (v.as_object_mut(), more.as_object()) {
            to.extend(from.clone());
        }
        self.append(&v);
    }

    /// Старая половина уходит в соседний файл, прежний такой файл пропадает.
    fn shorten(&self, path: &Path) {
        let Ok(text) = fs::read_to_string(path) else { return };
        let half = text[text.floor_char_boundary(text.len() / 2)..].find('\n').map_or(text.len(), |n| text.floor_char_boundary(text.len() / 2) + n + 1);
        if rewrite(&self.dir.join("talks.old.jsonl"), &text[..half]).is_ok()
            && let Err(e) = rewrite(path, &text[half..])
        {
            eprintln!("agos-agent: разговоры: {e}");
        }
    }

    /// Стирает записи и оставляет пометку, чтобы и обученное на них забылось. `None`: все.
    fn forget_talks(&self, ids: Option<&[u64]>) -> bool {
        let mut gone = vec![];
        let mut good = true;
        for name in ["talks.old.jsonl", "talks.jsonl"] {
            let path = self.dir.join(name);
            let text = match fs::read_to_string(&path) {
                Ok(t) => t,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => {
                    good = false;
                    continue;
                }
            };
            let mut left = String::new();
            for l in text.lines() {
                let v: Value = serde_json::from_str(l).unwrap_or_default();
                let id = v["id"].as_u64().unwrap_or(0);
                if v["mark"] == "forgotten" || ids.is_some_and(|ids| !ids.contains(&id)) {
                    left += l;
                    left.push('\n');
                } else if id > 0 && !gone.contains(&id) {
                    gone.push(id);
                }
            }
            good &= rewrite(&path, &left).is_ok();
        }
        for id in gone {
            self.mark(id, "forgotten", json!({}));
        }
        good
    }

    /// Поиск по прошлым разговорам: просьба, ответ и день.
    pub fn search(&self, words: &str) -> String {
        let want = stems(words);
        let mut found: Vec<(usize, u64, String)> = vec![];
        for name in ["talks.old.jsonl", "talks.jsonl"] {
            for l in fs::read_to_string(self.dir.join(name)).unwrap_or_default().lines() {
                let v: Value = serde_json::from_str(l).unwrap_or_default();
                let Some(all) = v["messages"].as_array() else { continue };
                let text = |role: &str, last: bool| {
                    let mut it = all.iter().filter(|m| m["role"] == role).filter_map(|m| m["content"].as_str()).filter(|t| !t.is_empty());
                    cut(if last { it.next_back() } else { it.next() }.unwrap_or(""), 300)
                };
                let (asked, said) = (text("user", false), text("assistant", true));
                let have = stems(&format!("{asked} {said}"));
                let score = want.iter().filter(|w| have.contains(w)).count();
                if score > 0 {
                    let id = v["id"].as_u64().unwrap_or(0);
                    found.push((score, id, format!("{}\nЧеловек: {asked}\nТы: {said}", v["time"].as_str().unwrap_or("").split('T').next().unwrap_or(""))));
                }
            }
        }
        found.sort_by(|a, b| (b.0, b.1).cmp(&(a.0, a.1)));
        if found.is_empty() { "В прошлых разговорах такого нет".into() } else { found.into_iter().take(3).map(|f| f.2).collect::<Vec<_>>().join("\n\n") }
    }
}

const OFF: &str = "Память выключена в настройках ответов";

fn rewrite(path: &Path, text: &str) -> io::Result<()> {
    let part = path.with_extension("new");
    let mut f = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&part)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(part, path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn memory(name: &str) -> Memory {
        let d = std::env::temp_dir().join(format!("agos-memory-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&d).unwrap();
        Memory::open(d)
    }

    fn say(m: &Memory, s: &str) -> String {
        match m.command(s, true) {
            Some(Said::Answer(a)) => a,
            other => format!("{other:?}"),
        }
    }

    fn turn(m: &Memory, question: &str, steps: &[(&str, &str)]) -> u64 {
        let id = m.next();
        let steps = steps.iter().map(|s| (s.0.to_string(), s.1.to_string())).collect();
        m.done(Turn { id, messages: vec![json!({"role": "user", "content": question}), json!({"role": "assistant", "content": "Вот"})], learn: true, steps, ..Turn::default() }, true);
        id
    }

    fn talks(m: &Memory) -> Vec<Value> {
        fs::read_to_string(m.dir.join("talks.jsonl")).unwrap_or_default().lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    #[test]
    fn facts_survive_and_can_be_forgotten() {
        let m = memory("facts");
        assert_eq!(say(&m, "Запомни, что я пью чай без сахара."), "Запомнено: я пью чай без сахара.");
        assert_eq!(say(&m, "Меня зовут Марс"), "Запомнено: Человека зовут Марс");
        say(&m, "меня зовут Айдар");
        say(&m, "Впредь отвечай на ты");
        assert_eq!(m.facts(), "я пью чай без сахара.\n- Человека зовут Айдар\n- Впредь отвечай на ты");
        let again = Memory::open(m.dir.clone());
        assert_eq!(again.facts(), m.facts());
        assert_eq!(fs::metadata(m.dir.join("memory.json")).unwrap().permissions().mode() & 0o777, 0o600);
        assert_eq!(say(&m, "Забудь про чай"), "Забыто");
        assert!(say(&m, "забудь про кофе").starts_with("Такого в памяти нет"));
        assert!(!say(&m, "Что ты обо мне помнишь?").contains("сахара"));
        assert_eq!(say(&m, "Забудь всё"), "Всё забыто");
        assert_eq!(m.facts(), "");
        // Обычные слова памяти не касаются.
        for q in ["Как запомнить таблицу умножения?", "Запомни это", "Меня зовут на свадьбу в субботу вечером, что подарить?", "Почему я всё забываю?", "Учти?"] {
            assert_eq!(m.command(q, true), None, "{q}");
        }
        assert_eq!(m.command("Запомни: код домофона 12", false), Some(Said::Answer(OFF.into())));
        for i in 0..60 {
            m.remember(&format!("факт номер {i} {}", "очень длинный ".repeat(10)));
        }
        assert!(m.facts().chars().count() <= FACTS_SHOWN && m.facts().contains("номер 59"));
    }

    #[test]
    fn habits_replace_what_was_said() {
        let m = memory("habits");
        assert_eq!(say(&m, "Когда я говорю «кино», открывай ютуб"), "Запомнено: «кино» значит «открывай ютуб»");
        say(&m, "Запомни: когда я говорю рабочий режим, то сделай громкость 10");
        assert_eq!(m.meant("Кино!").as_deref(), Some("открывай ютуб"));
        assert_eq!(m.meant("рабочий режим").as_deref(), Some("сделай громкость 10"));
        assert_eq!(m.meant("кино про войну"), None);
        assert_eq!(say(&m, "забудь кино"), "Забыто");
        assert_eq!(m.meant("кино"), None);
    }

    #[test]
    fn success_becomes_a_lesson_and_a_mistake_does_not() {
        let m = memory("lessons");
        let first = turn(&m, "Найди большие файлы в загрузках", &[("run_command", "{\"command\":\"du\"}"), ("read_file", "{}")]);
        assert_eq!(m.lesson("найди мне большие файлы в загрузках").unwrap().steps.len(), 2);
        assert_eq!(m.lesson("Почему небо синее"), None);
        assert_eq!(talks(&m)[1], json!({"id": first, "mark": "good"}));
        // Поправили: прежняя дорога забыта, новая записана на первую просьбу.
        assert_eq!(m.judged("Неправильно, ищи только видео"), Some(Said::Again("Неправильно, ищи только видео".into())));
        assert_eq!(m.lesson("найди большие файлы в загрузках"), None);
        let second = turn(&m, "Неправильно, ищи только видео", &[("find_files", "{\"name\":\"mp4\"}")]);
        assert_eq!(m.lesson("найди большие файлы в загрузках").unwrap().steps[0].0, "find_files");
        let t = talks(&m);
        assert_eq!(t[2], json!({"id": first, "mark": "bad", "fix": "ищи только видео"}));
        assert_eq!(t[4], json!({"id": second, "mark": "good", "instead": first}));
        assert_eq!(m.judged("Молодец!"), Some(Said::Answer("Хорошо".into())));
        assert_eq!((m.command("Запомни этот ответ", true), m.judged("Запомни этот ответ")), (None, Some(Said::Answer("Хорошо".into()))));
        assert_eq!(talks(&m)[5], json!({"id": second, "mark": "praise"}));
        for q in ["Не так давно я был в горах", "Не такой уж он и большой", "Верно ли, что Земля круглая?"] {
            assert_eq!(m.judged(q), None, "{q}");
        }
        assert!(m.search("большие файлы").contains("Человек: Найди большие файлы"));
        // Забытое исчезает отовсюду, остаётся только пометка.
        assert_eq!(say(&m, "Забудь этот разговор"), "Забыто");
        assert_eq!(talks(&m), [json!({"id": first, "mark": "forgotten"}), json!({"id": second, "mark": "forgotten"})]);
        assert_eq!(m.lesson("найди большие файлы в загрузках"), None);
        assert!(m.recent().is_empty());
    }

    #[test]
    fn conversation_is_short_and_ends() {
        let m = memory("turns");
        for i in 0..9 {
            turn(&m, &format!("Вопрос {i}"), &[]);
        }
        let r = m.recent();
        assert_eq!((r.len(), r[5].messages[0]["content"].as_str()), (MAX_TURNS, Some("Вопрос 8")));
        assert_eq!(Memory::open(m.dir.clone()).recent().len(), MAX_TURNS, "перезапуск разговора не прерывает");
        say(&m, "Новый разговор");
        assert!(m.recent().is_empty());
        // Память выключена: на диск ничего не попадает, но сам разговор помнится.
        let m = memory("off");
        let id = m.next();
        m.done(Turn { id, messages: vec![json!({"role": "user", "content": "тайна"})], learn: true, ..Turn::default() }, false);
        assert_eq!(m.recent().len(), 1);
        assert!(!m.dir.join("talks.jsonl").exists() && !m.dir.join("memory.json").exists());
    }

    #[test]
    fn talks_do_not_grow_forever() {
        let m = memory("grow");
        fs::write(m.dir.join("talks.jsonl"), format!("{}\n", json!({"id": 1, "messages": [{"role": "user", "content": "ы".repeat(500)}]})).repeat(9000)).unwrap();
        turn(&m, "Привет", &[]);
        let now = talks(&m);
        assert!(now.len() < 5000 && now.last().unwrap()["messages"][0]["content"] == "Привет");
        assert!(m.dir.join("talks.old.jsonl").exists());
    }
}
