//! Быстрые команды: понятная просьба выполняется без модели.
//!
//! Так устроен и freefall (ADR 0026): сначала короткая грамматика, модель только для остального.
//! Команда становится таким же вызовом функции, как у модели, и идёт через ту же службу прав.
//! Разбираются только слова человека. Любое лишнее слово означает «не понял», и просьба идёт модели.

use crate::llm::Call;
use agos_control::apps::{self, App};
use serde_json::{Value, json};

fn call(name: &str, arguments: Value) -> Call {
    Call { name: name.into(), arguments: arguments.to_string(), ..Call::default() }
}

/// Сайты, которые называют без адреса.
const SITES: &[(&[&str], &str)] = &[
    (&["ютуб", "ютюб", "youtube", "you tube"], "youtube.com"),
    (&["гугл", "google"], "google.com"),
    (&["яндекс", "yandex"], "ya.ru"),
    (&["википедию", "википедия", "wikipedia"], "ru.wikipedia.org"),
    (&["гитхаб", "github"], "github.com"),
    (&["ватсап", "вацап", "whatsapp"], "web.whatsapp.com"),
    (&["телеграм", "телеграмм", "telegram"], "web.telegram.org"),
    (&["почту gmail", "gmail", "джимейл"], "mail.google.com"),
];

/// Фразы целиком. Первое слово движения уходит в службу клавиш.
const MOVES: &[(&str, &[&str])] = &[
    ("down", &["вниз", "ниже", "прокрути", "листай", "листай дальше", "scroll down", "page down"]),
    ("up", &["вверх", "выше", "scroll up", "page up"]),
    ("top", &["в начало", "в самое начало", "в самый верх", "наверх страницы", "в начало страницы", "go to the top", "scroll to the top"]),
    ("bottom", &["в конец", "в самый конец", "в самый низ", "в конец страницы", "go to the bottom", "scroll to the bottom"]),
    ("back", &["назад", "вернись назад", "вернись", "на страницу назад", "go back"]),
    ("forward", &["вперед", "на страницу вперед", "go forward"]),
    ("reload", &["обнови", "обнови страницу", "перезагрузи страницу", "reload", "refresh", "reload the page"]),
    ("new_tab", &["новая вкладка", "новую вкладку", "открой новую вкладку", "открой вкладку", "new tab", "open a new tab"]),
    ("next_tab", &["следующая вкладка", "следующую вкладку", "на следующую вкладку", "next tab"]),
    ("previous_tab", &["предыдущая вкладка", "предыдущую вкладку", "прошлая вкладка", "на предыдущую вкладку", "previous tab"]),
    ("zoom_in", &["крупнее", "сделай крупнее", "увеличь", "увеличь масштаб", "увеличь страницу", "приблизь", "увеличь текст", "zoom in"]),
    ("zoom_out", &["мельче", "сделай мельче", "уменьши масштаб", "уменьши страницу", "отдали", "уменьши текст", "zoom out"]),
    ("zoom_reset", &["обычный масштаб", "верни масштаб", "обычный размер", "reset zoom"]),
];

/// Остальные фразы целиком.
fn phrase(s: &str) -> Option<Call> {
    let volume = |p: &str| Some(call("set_volume", json!({"percent": p})));
    let bright = |p: &str| Some(call("set_brightness", json!({"percent": p})));
    match s {
        "домой" | "на главную" | "на главный экран" | "главный экран" | "домашний экран" | "покажи домашний экран" | "открой домашний экран" | "сверни все" | "home" | "go home" => {
            Some(call("switch_window", json!({"to": "home"})))
        }
        "следующее окно" | "другое окно" | "переключи окно" | "смени окно" | "next window" | "switch window" => Some(call("switch_window", json!({"to": "next"}))),
        "закрой" | "закрой окно" | "закрой это" | "закрой это окно" | "закрой приложение" | "закрой это приложение" | "закрой программу" | "close window" | "close this" => {
            Some(call("close_app", json!({"name": ""})))
        }
        "громче" | "погромче" | "сделай громче" | "сделай погромче" | "louder" | "volume up" => volume("+15"),
        "тише" | "потише" | "сделай тише" | "сделай потише" | "quieter" | "volume down" => volume("-15"),
        "выключи звук" | "без звука" | "mute" => volume("0"),
        "ярче" | "поярче" | "сделай ярче" | "сделай экран ярче" | "brighter" => bright("+20"),
        "темнее" | "потемнее" | "сделай темнее" | "сделай экран темнее" | "darker" => bright("-20"),
        "отмени" | "отмени последнее" | "отмени последнее действие" | "верни как было" | "undo" => Some(call("undo_last_action", json!({}))),
        "какие будильники" | "какие у меня будильники" | "какие стоят будильники" | "какие будильники стоят" | "покажи будильники" | "мои будильники" | "на когда будильник" | "list alarms" | "show alarms" => {
            Some(call("list_alarms", json!({})))
        }
        "что можно нажать" | "какие есть кнопки" | "какие тут кнопки" | "покажи кнопки" | "что здесь можно нажать" | "what can i press" | "show buttons" => Some(call("list_buttons", json!({}))),
        _ => None,
    }
}

/// «Напечатай в поле Тема: привет». Текст берётся из сказанного без правок, с большими буквами.
fn typing(said: &str) -> Option<Call> {
    let said = said.trim();
    let lower = said.to_lowercase();
    // Обычно длина в байтах не меняется, но не у всех букв.
    if lower.len() != said.len() {
        return None;
    }
    let start = ["введи текст", "напечатай текст", "введи", "напечатай", "впиши", "вбей", "допиши", "type"].iter().find(|p| lower.strip_prefix(**p).is_some_and(|r| r.starts_with([' ', ':'])))?;
    let rest = said.get(start.len()..)?.trim_start_matches([' ', ':', ',']);
    let low = rest.to_lowercase();
    let (field, text) = match ["в поле ", "in the field "].iter().find(|p| low.starts_with(**p)) {
        // Где кончается название поля, слышно только по знаку. Нет его: разберёт модель.
        Some(p) => rest.get(p.len()..)?.split_once([':', ','])?,
        // «Введи в поиск погоду»: где тут поле, грамматика не знает.
        None if ["в ", "во ", "на ", "меня ", "into "].iter().any(|p| low.starts_with(p)) => return None,
        None => ("", rest),
    };
    let text = text.trim().trim_matches(['«', '»', '"']);
    if text.is_empty() { None } else { Some(call("type_text", json!({"field": field.trim(), "text": text}))) }
}

/// «Нажми отправить», «открой ссылку новости», «нажми 2».
fn press(s: &str) -> Option<Call> {
    let what = after(s, &["нажми на кнопку", "нажми кнопку", "нажми на ссылку", "нажми ссылку", "нажми на", "нажми", "кликни на", "кликни по", "кликни", "открой ссылку", "перейди по ссылке", "открой вкладку", "press", "click on", "click"])?;
    let what = what.trim_matches(['«', '»', '"', ' ']);
    let bare = ["номер ", "на номер "].iter().find_map(|p| what.strip_prefix(p)).unwrap_or(what);
    let nth = [("первую", 1), ("первое", 1), ("первый", 1), ("вторую", 2), ("второе", 2), ("второй", 2), ("третью", 3), ("третье", 3), ("третий", 3)].iter().find(|n| n.0 == bare).map(|n| n.1);
    // «нажми 2» это номер из списка, а не кнопка «2» калькулятора: список показывает сама AgOS.
    let name = nth.or_else(|| number(bare)).map_or(what.to_string(), |n| format!("#{n}"));
    // Клавиш Enter и Esc у ИИ нет, и длинная фраза это уже не название.
    let keys = ["enter", "энтер", "ввод", "esc", "пробел"].contains(&what);
    if what.is_empty() || keys || what.split(' ').count() > 6 { None } else { Some(call("press", json!({"name": name}))) }
}

/// Просьба целиком или пусто, если хотя бы часть неясна: половину просьбы не выполняем.
pub fn parse(said: &str, apps: &[App]) -> Vec<Call> {
    if said.chars().count() > 160 {
        return vec![];
    }
    if let Some(text) = typing(said) {
        return vec![text];
    }
    let s = tidy(said);
    if let Some(one) = one(&s, apps) {
        return vec![one];
    }
    let mut parts = vec![s];
    for sep in [" а потом ", " и потом ", " потом ", " а затем ", " и затем ", " затем ", " и ", ", ", " and then ", " then ", " and "] {
        parts = parts.iter().flat_map(|p| p.split(sep)).map(|p| p.trim_matches([' ', ',']).to_string()).filter(|p| !p.is_empty()).collect();
    }
    let calls: Vec<Call> = parts.iter().map_while(|p| one(&tidy(p), apps)).collect();
    if calls.len() == parts.len() && (2..=3).contains(&calls.len()) { calls } else { vec![] }
}

/// Строчные буквы, без вежливости, обращения и точки в конце.
fn tidy(said: &str) -> String {
    let mut s = said.to_lowercase().replace('ё', "е").split_whitespace().collect::<Vec<_>>().join(" ");
    const EXTRA: &[&str] = &["пожалуйста", "агос", "agos", "эй", "ну", "а", "please", "hey", "давай", "можешь", "ты можешь", "can you", "мне"];
    loop {
        let end = [' ', '.', ',', '!', '?', '«', '»', '"', '…'];
        let t = s.trim_matches(end);
        let cut = EXTRA.iter().find_map(|e| {
            t.strip_prefix(e).filter(|r| r.starts_with([' ', ','])).or_else(|| t.strip_suffix(e).filter(|r| r.ends_with([' ', ','])))
        });
        match cut {
            Some(rest) => s = rest.to_string(),
            None => return t.to_string(),
        }
    }
}

fn after<'a>(s: &'a str, starts: &[&str]) -> Option<&'a str> {
    starts.iter().find_map(|p| s.strip_prefix(p)?.strip_prefix(' ')).map(str::trim)
}

fn one(s: &str, apps: &[App]) -> Option<Call> {
    phrase(s).or_else(|| moves(s)).or_else(|| alarm(s)).or_else(|| level(s)).or_else(|| press(s)).or_else(|| open(s, apps)).or_else(|| close(s, apps))
}

fn moves(s: &str) -> Option<Call> {
    let go = |to: &str, times: u64| Some(call("navigate", json!({"to": to, "times": times})));
    let find = |s: &str| MOVES.iter().find(|m| m.1.contains(&s)).map(|m| m.0);
    if let Some(to) = find(s) {
        return go(to, 1);
    }
    let rest = after(s, &["прокрути страницу", "прокрути", "пролистай", "промотай", "листай", "пролистни", "перейди", "переключи", "вернись", "scroll"])?;
    let rest = after(rest, &["еще", "немного", "чуть"]).unwrap_or(rest);
    if let Some(to) = find(rest) {
        return go(to, 1);
    }
    // «вниз 3 раза», «вниз на две страницы».
    let (way, count) = rest.split_once(' ')?;
    let to = find(way).filter(|t| ["down", "up"].contains(t))?;
    let count = count.strip_prefix("на ").unwrap_or(count);
    let count = ["раза", "раз", "страницы", "страниц", "страницу", "экрана", "экранов", "экран", "times", "pages"].iter().find_map(|e| count.strip_suffix(e)).unwrap_or(count);
    let n = if count.trim().is_empty() { 1 } else { number(count.trim())? };
    if (1..=10).contains(&n) { go(to, n) } else { None }
}

fn level(s: &str) -> Option<Call> {
    let (name, rest) = after(s, &["сделай громкость", "поставь громкость", "установи громкость", "громкость", "звук", "volume"])
        .map(|r| ("set_volume", r))
        .or_else(|| after(s, &["сделай яркость", "поставь яркость", "установи яркость", "яркость", "brightness"]).map(|r| ("set_brightness", r)))?;
    let rest = rest.strip_prefix("на ").unwrap_or(rest);
    let rest = ["процентов", "процента", "процент", "%", "percent"].iter().find_map(|e| rest.strip_suffix(e)).unwrap_or(rest).trim();
    let n = number(rest).filter(|n| *n <= 100)?;
    Some(call(name, json!({"percent": n.to_string()})))
}

const APP: &[&str] = &["приложение", "программу", "app"];

fn open(s: &str, apps: &[App]) -> Option<Call> {
    let site = after(s, &["открой сайт", "зайди на сайт", "перейди на сайт", "открой страницу", "зайди на", "open the site"]);
    let what = site.or_else(|| after(s, &["открой", "открыть", "запусти", "запустить", "включи", "покажи", "переключись на", "перейди в", "перейди на", "open", "launch", "start"]))?;
    let what = after(what, APP).unwrap_or(what);
    if site.is_none() && let Some(app) = apps::named(apps, what) {
        return Some(call("open_app", json!({"name": app.name})));
    }
    let what = what.strip_prefix("сайт ").unwrap_or(what);
    let spoken = what.replace(" точка ", ".").replace(" dot ", ".");
    let known = SITES.iter().find(|s| s.0.contains(&what)).map(|s| s.1.to_string());
    // Похоже на адрес: точка есть, пробелов нет. Остальное проверит служба.
    let address = known.or_else(|| (spoken.contains('.') && !spoken.contains(' ')).then_some(spoken))?;
    Some(call("open_site", json!({"address": address})))
}

fn close(s: &str, apps: &[App]) -> Option<Call> {
    let what = after(s, &["закрой", "закрыть", "выключи", "close", "quit"])?;
    let app = apps::named(apps, after(what, APP).unwrap_or(what))?;
    Some(call("close_app", json!({"name": app.name})))
}

// ---------- время ----------

const ONES: &[(&[&str], u64)] = &[
    (&["ноль", "нуля"], 0),
    (&["один", "одну", "одна", "час", "первого", "one"], 1),
    (&["два", "две", "второго", "двух", "two"], 2),
    (&["три", "третьего", "трех", "three"], 3),
    (&["четыре", "четвертого", "four"], 4),
    (&["пять", "пятого", "пяти", "five"], 5),
    (&["шесть", "шестого", "шести", "six"], 6),
    (&["семь", "седьмого", "семи", "seven"], 7),
    (&["восемь", "восьмого", "восьми", "eight"], 8),
    (&["девять", "девятого", "девяти", "nine"], 9),
    (&["десять", "десятого", "десяти", "ten"], 10),
    (&["одиннадцать", "одиннадцатого", "eleven"], 11),
    (&["двенадцать", "двенадцатого", "twelve"], 12),
    (&["тринадцать"], 13),
    (&["четырнадцать"], 14),
    (&["пятнадцать", "fifteen"], 15),
    (&["шестнадцать"], 16),
    (&["семнадцать"], 17),
    (&["восемнадцать"], 18),
    (&["девятнадцать"], 19),
];
const TENS: &[(&str, u64)] = &[("двадцать", 20), ("twenty", 20), ("тридцать", 30), ("thirty", 30), ("сорок", 40), ("forty", 40), ("пятьдесят", 50), ("fifty", 50), ("шестьдесят", 60), ("семьдесят", 70), ("восемьдесят", 80), ("девяносто", 90), ("сто", 100)];

/// Число в начале списка слов и сколько слов оно заняло.
fn leading(words: &[&str]) -> Option<(u64, usize)> {
    let small = |w: &str| ONES.iter().find(|o| o.0.contains(&w)).map(|o| o.1);
    let first = *words.first()?;
    if first.chars().all(|c| c.is_ascii_digit()) {
        return Some((first.parse().ok().filter(|n| *n < 10_000)?, 1));
    }
    if let Some(ten) = TENS.iter().find(|t| t.0 == first).map(|t| t.1) {
        return Some(match words.get(1).filter(|w| **w != "час").and_then(|w| small(w)).filter(|n| (1..10).contains(n)) {
            Some(n) if ten < 100 => (ten + n, 2),
            _ => (ten, 1),
        });
    }
    small(first).map(|n| (n, 1))
}

fn number(s: &str) -> Option<u64> {
    let words: Vec<&str> = s.split(' ').collect();
    leading(&words).filter(|(_, used)| *used == words.len()).map(|(n, _)| n)
}

const HOUR: &[&str] = &["час", "часа", "часов", "ч", "hour", "hours"];
const MINUTE: &[&str] = &["минут", "минуты", "минуту", "минута", "мин", "minutes", "minute"];
const SECOND: &[&str] = &["секунд", "секунды", "секунду", "сек", "seconds"];

/// «10 минут», «полтора часа», «час 20 минут». Секунды и остаток слов.
fn span<'a>(mut words: &'a [&'a str]) -> Option<(u64, &'a [&'a str])> {
    let mut total = 0;
    loop {
        match words {
            ["полчаса", rest @ ..] => (total, words) = (total + 1800, rest),
            ["полминуты", rest @ ..] => (total, words) = (total + 30, rest),
            ["полтора", "часа", rest @ ..] => (total, words) = (total + 5400, rest),
            ["час", rest @ ..] => (total, words) = (total + 3600, rest),
            [m, rest @ ..] if ["минуту", "минутку"].contains(m) => (total, words) = (total + 60, rest),
            _ => {
                let Some((n, used)) = leading(words) else { break };
                let unit = words.get(used).copied().unwrap_or("");
                let each = if HOUR.contains(&unit) { 3600 } else if MINUTE.contains(&unit) { 60 } else if SECOND.contains(&unit) { 1 } else { break };
                (total, words) = (total + n * each, &words[used + 1..]);
            }
        }
    }
    (total > 0).then_some((total, words))
}

/// «7», «7:30», «7 30», «7 часов 30 минут», «полвосьмого», «7 вечера». Часы, минуты и остаток слов.
fn clock<'a>(words: &'a [&'a str]) -> Option<(u64, u64, &'a [&'a str])> {
    let first = *words.first()?;
    let split = first.split_once([':', '.', '-']).filter(|(h, m)| m.len() == 2 && !h.is_empty() && h.len() <= 2);
    let half = match words {
        ["половину" | "половина" | "половине", h, ..] => Some((*h, 2)),
        [w, ..] => w.strip_prefix("пол").map(|h| (h.trim_start_matches('-'), 1)),
        _ => None,
    };
    let (h, m, mut rest) = if let Some((h, m)) = split {
        (h.parse().ok()?, m.parse().ok()?, &words[1..])
    } else if let Some((n, used)) = half.and_then(|(h, used)| Some((ONES.iter().find(|o| o.0.contains(&h) && h.ends_with("го"))?.1, used))) {
        ((n + 11) % 12, 30, &words[used..])
    } else {
        let (h, used) = leading(words)?;
        let mut rest = &words[used..];
        if rest.first().is_some_and(|w| HOUR.contains(w)) && first != "час" {
            rest = &rest[1..];
        }
        match leading(rest).filter(|(m, _)| *m < 60) {
            Some((m, used)) => (h, m, &rest[used..]),
            None => (h, 0, rest),
        }
    };
    if rest.first().is_some_and(|w| MINUTE.contains(w)) {
        rest = &rest[1..];
    }
    let part = rest.first().copied().unwrap_or("");
    let h = match part {
        "утра" | "am" if h <= 12 => h % 12,
        "ночи" if h <= 12 => h % 12,
        "дня" | "вечера" | "pm" if h <= 12 => h % 12 + 12,
        "утра" | "ночи" | "дня" | "вечера" | "am" | "pm" => return None,
        _ => return (h < 24 && m < 60).then_some((h, m, rest)),
    };
    (m < 60).then_some((h, m, &rest[1..]))
}

/// Когда: `at 07:00 daily` или `in 600`. Остаток слов это подпись.
fn moment<'a>(mut words: &'a [&'a str]) -> Option<(String, &'a [&'a str])> {
    let mut day = "";
    // День бывает и до времени, и после.
    fn take<'a>(words: &'a [&'a str], day: &mut &'static str) -> &'a [&'a str] {
        let (found, n) = match words {
            ["завтра" | "tomorrow", ..] => ("tomorrow", 1),
            ["сегодня" | "today", ..] => ("once", 1),
            ["каждый" | "every", "день" | "day", ..] => ("daily", 2),
            ["ежедневно", ..] => ("daily", 1),
            ["по", "будням" | "будним", rest @ ..] => ("workdays", if rest.first() == Some(&"дням") { 3 } else { 2 }),
            _ => return words,
        };
        *day = found;
        &words[n..]
    }
    words = take(words, &mut day);
    match words {
        ["через" | "in", rest @ ..] if day.is_empty() => {
            let (secs, rest) = span(rest)?;
            return Some((format!("in {secs}"), rest));
        }
        ["на" | "в" | "at" | "for" | "к", rest @ ..] => words = rest,
        _ => {}
    }
    words = take(words, &mut day);
    if let ["в" | "на" | "at", rest @ ..] = words {
        words = rest;
    }
    let (h, m, rest) = clock(words)?;
    let rest = if day.is_empty() { take(rest, &mut day) } else { rest };
    Some((format!("at {h:02}:{m:02} {day}").trim_end().to_string(), rest))
}

fn alarm(s: &str) -> Option<Call> {
    // Двоеточие и точка внутри времени остаются, запятые мешают.
    let s = s.replace(',', "").replacen(" мне ", " ", 1);
    let set = |when: String, text: String| Some(call("set_alarm", json!({"when": when, "text": text})));
    if let Some(rest) = after(&s, &["отмени будильник", "убери будильник", "удали будильник", "выключи будильник", "отмени таймер", "убери таймер", "выключи таймер", "cancel the alarm", "cancel alarm"]) {
        let words: Vec<&str> = rest.split(' ').collect();
        let (when, left) = moment(&words)?;
        let time = when.strip_prefix("at ")?.get(..5)?;
        return left.is_empty().then(|| call("cancel_alarm", json!({"time": time})));
    }
    if ["отмени будильник", "убери будильник", "удали будильник", "выключи будильник", "отмени таймер", "убери таймер", "выключи таймер", "cancel alarm", "cancel the alarm"].contains(&s.as_str()) {
        return Some(call("cancel_alarm", json!({"time": ""})));
    }
    if ["отмени все будильники", "убери все будильники", "удали все будильники", "выключи все будильники", "cancel all alarms"].contains(&s.as_str()) {
        return Some(call("cancel_alarm", json!({"time": "all"})));
    }
    let start = &["поставь", "заведи", "установи", "включи", "сделай", "set", "set an", "set a"];
    let body = after(&s, start).unwrap_or(&s);
    if let Some(rest) = after(body, &["таймер", "засеки", "timer", "a timer"]) {
        let words: Vec<&str> = rest.split(' ').collect();
        let words = words.strip_prefix(&["на"]).or(words.strip_prefix(&["for"])).or(words.strip_prefix(&["через"])).unwrap_or(&words);
        let (secs, left) = span(words)?;
        return left.is_empty().then(|| set(format!("in {secs}"), String::new())).flatten();
    }
    let wake = after(body, &["будильник", "разбуди меня", "разбуди", "alarm", "an alarm", "wake me up", "wake me"]);
    let remind = after(&s, &["напомни", "remind me"]);
    let rest = wake.or(remind)?;
    let words: Vec<&str> = rest.split(' ').collect();
    let (when, left) = moment(&words)?;
    // У будильника лишних слов быть не должно, у напоминания это и есть подпись.
    match (remind.is_some(), left) {
        (false, []) => set(when, String::new()),
        (true, [_, ..]) => {
            let left = left.strip_prefix(&["что"]).or(left.strip_prefix(&["to"])).unwrap_or(left);
            set(when, left.join(" "))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(s: &str) -> String {
        let app = |id: &str, name: &str, words: &[&str]| App { id: id.into(), name: name.into(), words: words.iter().map(|w| w.to_string()).collect(), ..App::default() };
        let apps = [app("agos-browser", "Браузер", &["интернет"]), app("agos-files", "Файлы", &["папки"]), app("agos-player", "Проигрыватель", &["плеер", "музыка"])];
        let short = |c: Call| {
            let v: Value = serde_json::from_str(&c.arguments).unwrap();
            let args = v.as_object().unwrap().values().map(|v| v.as_str().map_or(v.to_string(), Into::into)).collect::<Vec<_>>().join("|");
            format!("{}({args})", c.name)
        };
        parse(s, &apps).into_iter().map(short).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn apps_sites_and_windows() {
        for (s, want) in [
            ("Открой браузер.", "open_app(Браузер)"),
            ("Пожалуйста, открой приложение Файлы!", "open_app(Файлы)"),
            ("Агос, запусти плеер", "open_app(Проигрыватель)"),
            ("Включи музыку", "open_app(Проигрыватель)"),
            ("Переключись на файлы", "open_app(Файлы)"),
            ("Open the site youtube.com", "open_site(youtube.com)"),
            ("Открой ютуб", "open_site(youtube.com)"),
            ("Открой сайт kaspi.kz", "open_site(kaspi.kz)"),
            ("открой каспи точка kz", "open_site(каспи.kz)"),
            ("Закрой браузер", "close_app(Браузер)"),
            ("Закрой это окно", "close_app()"),
            ("Домой", "switch_window(home)"),
            ("Открой браузер и прокрути вниз", "open_app(Браузер) navigate(1|down)"),
            ("Открой файлы, а потом поставь будильник на 7", "open_app(Файлы) set_alarm(|at 07:00)"),
        ] {
            assert_eq!(said(s), want.replace("navigate(1|down)", "navigate(1|down)"), "{s}");
        }
    }

    #[test]
    fn buttons_and_text() {
        for (s, want) in [
            ("Нажми Отправить.", "press(отправить)"),
            ("Нажми на кнопку «Войти»", "press(войти)"),
            ("Открой ссылку новости", "press(новости)"),
            ("Нажми 2", "press(#2)"),
            ("Нажми вторую", "press(#2)"),
            ("Что можно нажать?", "list_buttons()"),
            ("Открой новую вкладку", "navigate(1|new_tab)"),
            ("Напечатай Привет, Айгуль! Как дела?", "type_text(|Привет, Айгуль! Как дела?)"),
            ("Введи в поле Тема: Отчёт за год", "type_text(Тема|Отчёт за год)"),
            ("Введи: 42", "type_text(|42)"),
            ("Введи в поиск погода Алматы", ""),
            ("Введи меня в курс дела", ""),
            ("Нажми Enter", ""),
        ] {
            assert_eq!(said(s), want, "{s}");
        }
    }

    #[test]
    fn moving_inside() {
        for (s, want) in [
            ("Прокрути вниз", "navigate(1|down)"),
            ("Прокрути страницу вниз на две страницы", "navigate(2|down)"),
            ("Листай вниз 3 раза", "navigate(3|down)"),
            ("Прокрути в самый конец", "navigate(1|bottom)"),
            ("Вернись назад", "navigate(1|back)"),
            ("Обнови страницу", "navigate(1|reload)"),
            ("Открой новую вкладку", "navigate(1|new_tab)"),
            ("Перейди на следующую вкладку", "navigate(1|next_tab)"),
            ("Громкость тридцать процентов", "set_volume(30)"),
            ("Громкость на 45%", "set_volume(45)"),
            ("Сделай потише", "set_volume(-15)"),
        ] {
            assert_eq!(said(s), want, "{s}");
        }
    }

    #[test]
    fn alarms() {
        for (s, want) in [
            ("Поставь будильник на 7 утра", "set_alarm(|at 07:00)"),
            ("Поставь будильник на семь тридцать", "set_alarm(|at 07:30)"),
            ("Поставь будильник на 7:30.", "set_alarm(|at 07:30)"),
            ("Поставь будильник на 07.05", "set_alarm(|at 07:05)"),
            ("Поставь мне будильник на завтра на 6 часов 45 минут", "set_alarm(|at 06:45 tomorrow)"),
            ("Будильник на 8 вечера", "set_alarm(|at 20:00)"),
            ("Разбуди меня завтра в полвосьмого утра", "set_alarm(|at 07:30 tomorrow)"),
            ("Разбуди меня в половину седьмого", "set_alarm(|at 06:30)"),
            ("Поставь будильник на 7 утра каждый день", "set_alarm(|at 07:00 daily)"),
            ("Поставь будильник по будням на 6:30", "set_alarm(|at 06:30 workdays)"),
            ("Разбуди меня завтра в половине восьмого", "set_alarm(|at 07:30 tomorrow)"),
            ("Засеки двадцать минут", "set_alarm(|in 1200)"),
            ("Разбуди меня через полчаса", "set_alarm(|in 1800)"),
            ("Поставь таймер на 10 минут", "set_alarm(|in 600)"),
            ("Таймер на двадцать пять минут", "set_alarm(|in 1500)"),
            ("Поставь таймер на час 20 минут", "set_alarm(|in 4800)"),
            ("Поставь таймер на полтора часа", "set_alarm(|in 5400)"),
            ("Напомни через 10 минут выключить плиту", "set_alarm(выключить плиту|in 600)"),
            ("Напомни мне в 18:00 позвонить маме", "set_alarm(позвонить маме|at 18:00)"),
            ("Отмени будильник", "cancel_alarm()"),
            ("Отмени будильник на 7 утра", "cancel_alarm(07:00)"),
            ("Убери все будильники", "cancel_alarm(all)"),
            ("Какие у меня будильники?", "list_alarms()"),
            ("Set an alarm for 7:30", "set_alarm(|at 07:30)"),
            ("Будильник на 12 ночи", "set_alarm(|at 00:00)"),
            ("Будильник на 12 дня", "set_alarm(|at 12:00)"),
        ] {
            assert_eq!(said(s), want, "{s}");
        }
    }

    #[test]
    fn unclear_requests_go_to_the_model() {
        for s in [
            "", "Привет!", "Почему небо синее?", "Как открыть браузер в Windows?", "Открой тайну", "Открой мне глаза на мир", "Закрой дверь",
            "Поставь будильник", "Поставь будильник на семь тридцать пять сорок", "Поставь будильник на 25", "Поставь будильник в понедельник на 7",
            "Напомни, как варить рис", "Поставь будильник на 7 и купи хлеб", "Переведи: открой браузер", "Вниз по реке плывёт топор", "Назад в будущее, о чём фильм?",
            "Прокрути вниз 50 раз", "Громкость 300", "Открой браузер и расскажи про Казахстан", "Поставь будильник на 13 вечера",
        ] {
            assert_eq!(said(s), "", "{s}");
        }
    }

    #[test]
    fn search_is_not_a_command() {
        for q in ["Найди в интернете, какая погода в Алматы сегодня", "Поищи рецепт плова", "Какой сейчас курс доллара к тенге?", "Кто президент Франции?", "Найди в интернете звук моря", "Открой мне секрет хорошего сна"] {
            assert!(parse(q, &[]).is_empty(), "{q}");
        }
    }
}
