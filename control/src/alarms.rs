//! Будильники и таймеры: `/var/agos/alarms/alarms.json`. Звонит экран, время хранит эта служба.

use crate::clock;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const DAY: u64 = 86_400;
const MAX: usize = 30;
/// Опоздал сильнее: компьютер был выключен, звонить поздно, но сказать надо.
const LATE: u64 = 180;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Every {
    Once,
    Daily,
    Workdays,
}

const EVERY: [(&str, Every); 3] = [("once", Every::Once), ("daily", Every::Daily), ("workdays", Every::Workdays)];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Alarm {
    pub id: u64,
    pub at: u64,
    pub every: Every,
    pub text: String,
    /// Убран человеком. Лежит до своего времени, чтобы «отмени последнее» вернуло и подпись.
    #[serde(default)]
    pub off: bool,
}

type Res<T> = std::result::Result<T, String>;

pub struct Book {
    pub path: PathBuf,
    pub one: Mutex<()>,
}

fn workday(at: u64) -> bool {
    // 1 января 1970 года был четверг.
    !matches!((at / DAY + 4) % 7, 0 | 6)
}

/// Первый подходящий раз не раньше `at` и позже `now`.
fn next(mut at: u64, every: Every, now: u64) -> u64 {
    while at <= now || every == Every::Workdays && !workday(at) {
        at += DAY;
    }
    at
}

fn time(s: &str) -> Option<u64> {
    let (h, m) = s.split_once(':')?;
    let (h, m): (u64, u64) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 3600 + m * 60)
}

/// Пожелание: `in 600`, `at 07:00`, `at 07:00 tomorrow`, `at 07:00 daily`, `at 07:00 workdays`.
pub fn plan(wish: &str, now: u64) -> Res<(u64, Every)> {
    let words: Vec<&str> = wish.split_whitespace().collect();
    match words[..] {
        ["in", secs] => match secs.parse::<u64>() {
            Ok(s) if (5..=7 * DAY).contains(&s) => Ok((now + s, Every::Once)),
            _ => Err("Таймер бывает от 5 секунд до недели".into()),
        },
        ["at", t, ref rest @ ..] => {
            let t = time(t).ok_or("Время нужно от 00:00 до 23:59")?;
            let today = now / DAY * DAY + t;
            match rest {
                [] | ["once"] => Ok((next(today, Every::Once, now), Every::Once)),
                ["tomorrow"] => Ok((today + DAY, Every::Once)),
                ["daily"] => Ok((next(today, Every::Daily, now), Every::Daily)),
                ["workdays"] => Ok((next(today, Every::Workdays, now), Every::Workdays)),
                _ => Err("Так часто будильник пока не умеет".into()),
            }
        }
        _ => Err("Непонятно, на какое время".into()),
    }
}

/// Точное задание, его видно в журнале: `2026-12-26T07:00:00 daily`.
pub fn exact(at: u64, every: Every) -> String {
    let word = EVERY.iter().find(|e| e.1 == every).map_or("once", |e| e.0);
    format!("{} {word}", clock::iso(at))
}

fn parse_exact(s: &str) -> Option<(u64, Every)> {
    let (at, word) = s.split_once(' ')?;
    Some((clock::from_iso(at)?, EVERY.iter().find(|e| e.0 == word)?.1))
}

/// «завтра в 07:00», «каждый день в 07:00».
pub fn when(at: u64, every: Every, now: u64) -> String {
    const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
    let [_, month, day, h, m, s] = clock::parts(at);
    // У таймера на полминуты важны и секунды.
    let t = if s == 0 { format!("{h:02}:{m:02}") } else { format!("{h:02}:{m:02}:{s:02}") };
    match every {
        Every::Daily => format!("каждый день в {t}"),
        Every::Workdays => format!("по будням в {t}"),
        Every::Once => match (at / DAY).checked_sub(now / DAY) {
            Some(0) => format!("сегодня в {t}"),
            Some(1) => format!("завтра в {t}"),
            _ => format!("{day} {} в {t}", MONTHS[month as usize - 1]),
        },
    }
}

fn line(a: &Alarm, now: u64) -> String {
    let when = when(a.at, a.every, now);
    if a.text.is_empty() { when } else { format!("{when}, «{}»", a.text) }
}

impl Book {
    fn load(&self) -> Vec<Alarm> {
        let Ok(raw) = fs::read(&self.path) else { return vec![] };
        serde_json::from_slice(&raw).unwrap_or_else(|e| {
            // Испорченный файл не стираем и не даём ему мешать новым будильникам.
            eprintln!("agos-tools: будильники: {e}");
            let _ = fs::rename(&self.path, self.path.with_extension("broken"));
            vec![]
        })
    }

    fn save(&self, all: &[Alarm]) -> Res<()> {
        let new = self.path.with_extension("new");
        let write = || -> std::io::Result<()> {
            let mut f = File::create(&new)?;
            f.write_all(&serde_json::to_vec(all)?)?;
            f.sync_all()?;
            fs::rename(&new, &self.path)
        };
        write().map_err(|e| format!("Будильник не записан: {e}"))
    }

    fn change<T>(&self, work: impl FnOnce(&mut Vec<Alarm>) -> Res<T>) -> Res<T> {
        let _one = self.one.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.load();
        let out = work(&mut all)?;
        self.save(&all)?;
        Ok(out)
    }

    fn active(&self) -> Vec<Alarm> {
        let _one = self.one.lock().unwrap_or_else(|e| e.into_inner());
        let mut all = self.load();
        all.retain(|a| !a.off);
        all.sort_by_key(|a| a.at);
        all
    }

    /// Ставит новый или возвращает убранные (`#3,5`). Отдаёт номера.
    pub fn set(&self, job: &str, text: &str, now: u64) -> Res<(String, String)> {
        self.change(|all| {
            if let Some(ids) = job.strip_prefix('#') {
                let mut back = vec![];
                for a in all.iter_mut().filter(|a| ids.split(',').any(|i| i == a.id.to_string())) {
                    if a.every != Every::Once {
                        a.at = next(a.at, a.every, now);
                    } else if a.at <= now {
                        return Err("Время этого будильника уже прошло".into());
                    }
                    a.off = false;
                    back.push(line(a, now));
                }
                return if back.is_empty() { Err("Такого будильника уже нет".into()) } else { Ok((String::new(), back.join("; "))) };
            }
            let (at, every) = parse_exact(job).ok_or("Неверное задание")?;
            // Пока человек читал вопрос, время могло пройти.
            if at <= now {
                return Err("Это время уже прошло".into());
            }
            all.retain(|a| !a.off || a.at > now);
            if all.iter().filter(|a| !a.off).count() >= MAX {
                return Err("Будильников слишком много".into());
            }
            let id = all.iter().map(|a| a.id).max().unwrap_or(0) + 1;
            let new = Alarm { id, at, every, text: text.into(), off: false };
            let said = line(&new, now);
            all.push(new);
            Ok((id.to_string(), said))
        })
    }

    /// Какие убрать: `all`, `07:00` или пусто, если он один. Номера и слова для вопроса.
    pub fn choose(&self, wish: &str, now: u64) -> Res<(String, String)> {
        let all = self.active();
        let lines = |of: &[&Alarm]| of.iter().map(|a| line(a, now)).collect::<Vec<_>>().join("; ");
        let chosen: Vec<&Alarm> = match wish.trim() {
            _ if all.is_empty() => return Err("Будильников нет".into()),
            "all" => all.iter().collect(),
            "" if all.len() == 1 => all.iter().collect(),
            "" => return Err(format!("Будильников несколько, скажите какой: {}", lines(&all.iter().collect::<Vec<_>>()))),
            t => {
                let t = time(t).ok_or("Непонятно, какой будильник убрать")?;
                all.iter().filter(|a| a.at % DAY / 60 == t / 60).collect()
            }
        };
        if chosen.is_empty() {
            return Err(format!("На это время будильника нет. Есть: {}", lines(&all.iter().collect::<Vec<_>>())));
        }
        Ok((chosen.iter().map(|a| a.id.to_string()).collect::<Vec<_>>().join(","), lines(&chosen)))
    }

    pub fn cancel(&self, ids: &str) -> Res<()> {
        self.change(|all| {
            let mut found = false;
            for a in all.iter_mut().filter(|a| !a.off && ids.split(',').any(|i| i == a.id.to_string())) {
                a.off = true;
                found = true;
            }
            if found { Ok(()) } else { Err("Такого будильника уже нет".into()) }
        })
    }

    pub fn list(&self, now: u64) -> String {
        let all = self.active();
        if all.is_empty() { "Будильников нет".into() } else { all.iter().map(|a| line(a, now)).collect::<Vec<_>>().join("\n") }
    }

    /// Звонит тем, чьё время пришло. `ring` вернул `false`: экрана нет, попробуем через секунду.
    pub fn ring(&self, now: u64, mut ring: impl FnMut(&Alarm, bool) -> bool) {
        for a in self.active().into_iter().filter(|a| a.at <= now) {
            if !ring(&a, now - a.at > LATE) {
                return;
            }
            let done = self.change(|all| {
                match a.every {
                    Every::Once => all.retain(|b| b.id != a.id),
                    every => all.iter_mut().filter(|b| b.id == a.id).for_each(|b| b.at = next(b.at, every, now)),
                }
                Ok(())
            });
            if let Err(e) = done {
                eprintln!("agos-tools: {e}");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Четверг, 24 декабря 2026, 15:15:39.
    const NOW: u64 = 1_798_125_339;

    fn book(name: &str) -> Book {
        let path = std::env::temp_dir().join(format!("agos-alarms-{}-{name}.json", std::process::id()));
        let _ = fs::remove_file(&path);
        Book { path, one: Mutex::new(()) }
    }

    #[test]
    fn wishes_become_exact() {
        let said = |w: &str| plan(w, NOW).map(|(at, e)| (exact(at, e), when(at, e, NOW)));
        let ok = |e: &str, w: &str| Ok((e.to_string(), w.to_string()));
        assert_eq!(said("at 07:00"), ok("2026-12-25T07:00:00 once", "завтра в 07:00"));
        assert_eq!(said("at 19:30"), ok("2026-12-24T19:30:00 once", "сегодня в 19:30"));
        assert_eq!(said("at 19:30 tomorrow"), ok("2026-12-25T19:30:00 once", "завтра в 19:30"));
        assert_eq!(said("at 07:00 daily"), ok("2026-12-25T07:00:00 daily", "каждый день в 07:00"));
        assert_eq!(said("in 600"), ok("2026-12-24T15:25:39 once", "сегодня в 15:25:39"));
        for bad in ["", "at 25:00", "at 7", "in 0", "in 9999999", "at 07:00 yearly", "at 07:60"] {
            assert!(said(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_exact("2026-12-25T07:00:00 daily"), Some((NOW / DAY * DAY + DAY + 7 * 3600, Every::Daily)));
    }

    #[test]
    fn workdays_skip_the_weekend() {
        let friday = NOW + DAY;
        let (at, _) = plan("at 07:00 workdays", friday).unwrap();
        assert_eq!(clock::iso(at), "2026-12-28T07:00:00");
    }

    #[test]
    fn set_ring_cancel_and_bring_back() {
        let b = book("life");
        let (id, said) = b.set("2026-12-24T16:00:00 once", "чай", NOW).unwrap();
        assert_eq!((id.as_str(), said.as_str()), ("1", "сегодня в 16:00, «чай»"));
        b.set("2026-12-25T07:00:00 daily", "", NOW).unwrap();
        assert!(b.set("2026-12-24T10:00:00 once", "", NOW).is_err());
        assert!(b.choose("", NOW).unwrap_err().contains("несколько"));
        assert!(b.choose("08:00", NOW).is_err());
        assert_eq!(b.choose("16:00", NOW).unwrap().0, "1");
        assert_eq!(b.choose("all", NOW).unwrap().0, "1,2");
        b.cancel("1").unwrap();
        assert!(b.cancel("1").is_err());
        assert_eq!(b.list(NOW), "каждый день в 07:00");
        b.set("#1", "", NOW).unwrap();
        assert!(b.list(NOW).contains("чай"));

        let mut rang = vec![];
        b.ring(NOW, |_, _| panic!("рано"));
        let at = clock::from_iso("2026-12-24T16:00:00").unwrap();
        b.ring(at, |_, _| false);
        b.ring(at, |a, late| { rang.push((a.text.clone(), late)); true });
        b.ring(at + 1, |_, _| panic!("второй раз"));
        assert_eq!(rang, [("чай".to_string(), false)]);
        // Компьютер был выключен двое суток: один звонок, следующий раз завтра.
        b.ring(at + 2 * DAY, |a, late| { rang.push((a.text.clone(), late)); true });
        assert_eq!((rang.len(), rang[1].1), (2, true));
        assert_eq!(b.active()[0].at, clock::from_iso("2026-12-27T07:00:00").unwrap());
    }

    #[test]
    fn broken_file_is_kept_aside() {
        let b = book("broken");
        fs::write(&b.path, "{").unwrap();
        assert_eq!(b.list(NOW), "Будильников нет");
        assert!(b.path.with_extension("broken").exists());
        b.set("2026-12-25T07:00:00 once", "", NOW).unwrap();
    }
}
