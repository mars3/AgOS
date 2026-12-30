//! Быстрые команды: понятная просьба выполняется без модели.
//!
//! Так устроен и freefall (ADR 0026): сначала короткая грамматика, модель только для остального.
//! Команда становится таким же вызовом функции, как у модели, и идёт через ту же службу прав.
//! Разбираются только слова человека. Любое лишнее слово означает «не понял», и просьба идёт модели.

use crate::llm::Call;
use agos_control::apps::{self, App};
use agos_control::{look, sites};
use serde_json::{Value, json};

fn call(name: &str, arguments: Value) -> Call {
    Call { name: name.into(), arguments: arguments.to_string(), ..Call::default() }
}

const BROWSER: &str = "agos-browser";
const PLAYER: &str = "agos-player";

/// Правка в открытой программе. Имена из `control/src/keys.rs`.
const EDITS: &[(&str, &[&str])] = &[
    ("undo", &["отмени ввод", "отмени правку", "сотри", "сотри это", "убери текст", "undo typing"]),
    ("redo", &["верни правку", "верни ввод", "верни текст", "redo"]),
    ("copy", &["скопируй", "копируй", "скопируй это", "скопировать", "copy"]),
    ("cut", &["вырежи", "вырежи это", "вырезать", "cut"]),
    ("paste", &["вставь", "вставь текст", "вставь сюда", "вставить", "paste"]),
    ("select_all", &["выдели все", "выдели весь текст", "выделить все", "select all"]),
    ("save", &["сохрани", "сохрани файл", "сохрани документ", "сохранить", "save"]),
    ("close_tab", &["закрой вкладку", "закрой эту вкладку", "закрыть вкладку", "close tab", "close the tab"]),
    ("reopen_tab", &["верни вкладку", "верни закрытую вкладку", "открой закрытую вкладку", "reopen tab"]),
    ("full", &["на весь экран", "во весь экран", "полный экран", "видео на весь экран", "разверни видео", "разверни на весь экран", "выйди из полного экрана", "выйди из полноэкранного режима", "сверни видео", "full screen", "fullscreen", "exit full screen"]),
    ("find_next", &["следующее совпадение", "ищи дальше", "найди дальше", "find next"]),
];

/// Видео и музыка: что сказали, клавиша проигрывателя, название кнопки на сайтах.
const MEDIA: &[(&[&str], &str, &str)] = &[
    (&["пауза", "поставь на паузу", "на паузу", "останови", "останови видео", "останови музыку", "останови песню", "pause", "pause the video"], "player_pause", "пауза k|пауза|приостановить|pause k|pause"),
    (
        &["играй", "продолжай", "продолжи", "продолжи видео", "сними с паузы", "воспроизведи", "включи видео", "запусти видео", "play", "resume"],
        "player_pause",
        "смотреть k|воспроизвести|смотреть|слушать|play k|play",
    ),
    (&["пропусти рекламу", "пропусти", "skip ad", "skip the ad"], "", "пропустить|skip"),
    (&["перемотай вперед", "перемотай дальше", "вперед на полминуты"], "player_ahead", ""),
    (&["перемотай назад"], "player_behind", ""),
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

/// Вид экрана словами (ADR 0065): «сделай акцент синим», «тема океан», «верни обычный вид».
fn appearance(s: &str) -> Option<Call> {
    let none = || Some(call("reset_look", json!({})));
    match s {
        "верни обычный вид" | "обычный вид" | "верни обычный интерфейс" | "сбрось интерфейс" | "сбрось оформление" | "сбрось вид" | "reset the look" => return none(),
        "крупный шрифт" | "сделай шрифт крупнее" => return Some(call("set_text_size", json!({"percent": "120"}))),
        "мелкий шрифт" | "сделай шрифт мельче" => return Some(call("set_text_size", json!({"percent": "90"}))),
        "обычный шрифт" => return Some(call("set_text_size", json!({"percent": "100"}))),
        "панель вниз" | "полосу вниз" | "перенеси панель вниз" | "перенеси полосу вниз" => return Some(call("move_bar", json!({"to": "bottom"}))),
        "панель наверх" | "панель вверх" | "полосу наверх" | "перенеси панель наверх" | "перенеси полосу наверх" => return Some(call("move_bar", json!({"to": "top"}))),
        _ => {}
    }
    let theme = |name: &str| match name {
        "светлая" | "светлую" | "light" => Some("paper"),
        "темная" | "темную" | "обычная" | "обычную" | "dark" => Some("agos"),
        "океан" => Some("ocean"),
        "лес" => Some("forest"),
        "графит" => Some("graphite"),
        "закат" => Some("sunset"),
        _ => None,
    };
    let rest = ["сделай", "поставь", "включи", "смени", "поменяй", "измени"].iter().find_map(|v| after(s, &[v])).unwrap_or(s);
    let words: Vec<&str> = rest.split(' ').collect();
    match words[..] {
        ["тема" | "тему", name] | [name, "тема" | "тему" | "theme"] => return theme(name).map(|t| call("set_theme", json!({"theme": t}))),
        _ => {}
    }
    let part = |word: &str| match word {
        "фон" | "background" => Some("background"),
        "акцент" | "accent" => Some("accent"),
        _ => None,
    };
    // «фон синий», «синий фон», «акцент на зеленый», «цвет фона черный».
    let words: Vec<&str> = words.into_iter().filter(|w| !["на", "цвет", "to"].contains(w)).collect();
    let [a, b] = words[..] else { return None };
    let of = |w: &str| part(w).or_else(|| (w == "фона").then_some("background")).or_else(|| (w == "акцента").then_some("accent"));
    let (part, said) = of(a).map(|p| (p, b)).or_else(|| of(b).map(|p| (p, a)))?;
    look::color(said).map(|_| call("set_color", json!({"part": part, "color": said})))
}

/// Режим фокуса (ADR 0057). Окно перед человеком не замораживается.
fn focus(s: &str, front: &str) -> Option<Call> {
    let state = match s {
        "тишина" | "режим тишины" | "включи режим тишины" | "режим фокуса" | "включи режим фокуса" | "включи фокус" | "не отвлекайте меня" | "не отвлекай меня" | "focus mode" | "focus mode on" => "on",
        "выключи режим тишины" | "выключи режим фокуса" | "выключи фокус" | "хватит тишины" | "конец тишины" | "верни программы" | "разморозь программы" | "focus mode off" => "off",
        _ => return None,
    };
    Some(call("focus", json!({"state": state, "front": front})))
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

const FIND: &[&str] = &["найди", "найдите", "найти", "поищи", "поищите", "ищи", "искать", "загугли", "погугли", "гугли", "search for", "search", "find"];
/// «Включи на ютубе джаз»: без названия сайта это не поиск.
const PLAY: &[&str] = &["включи", "покажи", "открой", "поставь", "запусти", "play", "show"];

/// Без «мне, пожалуйста» в начале и знаков по краям.
fn polite(s: &str) -> &str {
    let mut s = s;
    loop {
        s = s.trim_matches([' ', ',', ':', '.', '«', '»', '"']);
        let Some(rest) = ["мне", "нам", "пожалуйста", "please", "for"].iter().find_map(|w| s.strip_prefix(w).filter(|r| r.starts_with([' ', ',']))) else { return s };
        s = rest;
    }
}

/// Искать в браузере: где и что. Без браузера перед глазами и без названного сайта отвечает сам ИИ (ADR 0025).
fn search(s: &str, front: &str) -> Option<Call> {
    let at = |place: &str, text: &str| {
        let text = polite(text);
        (!text.is_empty()).then(|| call("search_site", json!({"where": place, "text": text})))
    };
    let asked = after(s, FIND);
    let rest = asked.or_else(|| after(s, PLAY))?;
    let rest = polite(rest);
    let browsing = front == BROWSER;
    if asked.is_some() && !["", "agos-shell"].contains(&front) {
        for place in ["на этой странице", "на странице", "в этом тексте", "в тексте", "в документе", "on the page", "on this page"] {
            if let Some(text) = after(rest, &[place]).or_else(|| rest.strip_suffix(place)?.strip_suffix(' ')) {
                return Some(call("edit", json!({"what": "find", "text": text.trim_matches(['«', '»', '"', ' '])})));
            }
        }
    }
    let words: Vec<&str> = rest.split(' ').collect();
    let into = |w: &str| ["на", "в", "во", "по", "on", "in"].contains(&w);
    // Где искать, говорят в начале или в конце: «на ютубе котиков», «котиков на ютубе».
    let start = into(words[0]).then(|| (2..words.len().min(4)).rev().map(|n| (words[1..n].join(" "), words[n..].join(" ")))).into_iter().flatten();
    let end = (1..words.len()).rev().filter(|i| into(words[*i]) && words.len() - i <= 3).map(|i| (words[i + 1..].join(" "), words[..i].join(" ")));
    for (place, text) in start.chain(end) {
        let place = place.trim_matches([',', '.', ':']);
        let place = after(place, &["сайте"]).unwrap_or(place);
        if let Some(site) = sites::named(place) {
            return at(site.host, &text);
        }
        if asked.is_some() && place == "браузере" || browsing && ["интернете", "интернету", "сети", "the internet"].contains(&place) {
            return at("web", &text);
        }
        if browsing && ["этом сайте", "сайте", "сайту", "этому сайту"].contains(&place) {
            return at("only here", &text);
        }
        // «Найди на рабочем столе»: место названо, но это не сайт.
        if ["компьютере", "диске", "флешке", "файлах", "папке", "заметках"].contains(&place) {
            return None;
        }
    }
    let files = ["файл", "папк", "документ", "заметк"].iter().any(|f| words[0].starts_with(f));
    let tell = ["кнопк", "вкладк", "ссылк"].iter().any(|f| words[0].starts_with(f));
    if !browsing || asked.is_none() || files || tell {
        return None;
    }
    let google = ["загугли", "погугли", "гугли"].iter().any(|g| s.starts_with(g));
    at(if google { "web" } else { "here" }, after(rest, &["здесь", "тут"]).unwrap_or(rest))
}

/// То, что понятно, только когда известно, какая программа перед человеком.
fn inside(s: &str, front: &str) -> Option<Call> {
    if ["", "agos-shell"].contains(&front) {
        return None;
    }
    if let Some(e) = EDITS.iter().find(|e| e.1.contains(&s)) {
        return Some(call("edit", json!({"what": e.0})));
    }
    if let Some((_, key, name)) = MEDIA.iter().find(|m| m.0.contains(&s)) {
        return match front {
            PLAYER if !key.is_empty() => Some(call("edit", json!({"what": key, "times": if key.ends_with("ahead") || key.ends_with("behind") { 6 } else { 1 }}))),
            PLAYER => None,
            _ if name.is_empty() => None,
            _ => Some(call("press", json!({"name": name}))),
        };
    }
    // «Открой первый результат», «включи второе видео».
    let rest = after(s, &["открой", "включи", "покажи", "запусти", "нажми на", "нажми", "перейди по", "перейди на", "зайди на", "open", "play"])?;
    let (nth, what) = rest.split_once(' ')?;
    let n = ORDER.iter().position(|o| o.contains(&nth))? + 1;
    const THINGS: &[&str] = &["результат", "ссылк", "видео", "ролик", "стать", "новост", "сайт", "страниц", "result", "link", "video", "article"];
    let one = !what.contains(' ') && THINGS.iter().any(|t| what.starts_with(t));
    (front == BROWSER && one).then(|| call("press", json!({"name": format!("@{n}")})))
}

const ORDER: &[&[&str]] = &[
    &["первый", "первую", "первое", "первой", "1", "first", "the first"],
    &["второй", "вторую", "второе", "2", "second"],
    &["третий", "третью", "третье", "третьей", "3", "third"],
    &["четвертый", "четвертую", "четвертое", "четвертой", "4", "fourth"],
    &["пятый", "пятую", "пятое", "пятой", "5", "fifth"],
];

/// Последнее средство: «открой корзину» в открытой программе это её кнопка или ссылка.
fn own(s: &str, front: &str) -> Option<Call> {
    if ["", "agos-shell", "agos-files", PLAYER].contains(&front) {
        return None;
    }
    let site = after(s, &["открой сайт", "зайди на сайт", "перейди на сайт"]).filter(|_| front == BROWSER);
    if let Some(name) = site.filter(|n| n.split(' ').count() <= 4) {
        return Some(call("search_site", json!({"where": "web", "text": name})));
    }
    let what = after(s, &["открой", "зайди в", "зайди на", "перейди в", "перейди на", "перейди к", "выбери", "open", "go to"])?;
    let vague = ["его", "ее", "их", "это", "мне", "все", "глаза"].contains(&what.split(' ').next().unwrap_or(""));
    (!vague && what.split(' ').count() <= 3).then(|| call("press", json!({"name": what})))
}

/// Какое окно будет перед человеком после этой команды.
fn next<'a>(call: &Call, apps: &'a [App], front: &'a str) -> &'a str {
    let args: Value = serde_json::from_str(&call.arguments).unwrap_or_default();
    match call.name.as_str() {
        "open_site" | "search_site" => BROWSER,
        "open_app" => apps.iter().find(|a| args["name"] == a.name.as_str()).map_or("", |a| if a.window.is_empty() { &a.id } else { &a.window }),
        "switch_window" | "close_app" => "",
        _ => front,
    }
}

/// Просьба целиком или пусто, если хотя бы часть неясна: половину просьбы не выполняем.
/// `front`: `app_id` окна, которое видит человек.
pub fn parse(said: &str, apps: &[App], front: &str) -> Vec<Call> {
    if said.chars().count() > 160 {
        return vec![];
    }
    if let Some(text) = typing(said) {
        return vec![text];
    }
    let s = tidy(said);
    if let Some(one) = one(&s, apps, front) {
        return vec![one];
    }
    if let Some(both) = then_search(&s, apps, front) {
        return both;
    }
    let mut parts = vec![s];
    for sep in [" а потом ", " и потом ", " потом ", " а затем ", " и затем ", " затем ", " и ", ", ", " and then ", " then ", " and "] {
        parts = parts.iter().flat_map(|p| p.split(sep)).map(|p| p.trim_matches([' ', ',']).to_string()).filter(|p| !p.is_empty()).collect();
    }
    let (mut calls, mut front) = (vec![], front);
    for part in &parts {
        let Some(call) = one(&tidy(part), apps, front) else { break };
        front = next(&call, apps, front);
        calls.push(call);
    }
    if calls.len() == parts.len() && (2..=3).contains(&calls.len()) {
        return calls;
    }
    if parts.len() == 1 { own(&parts[0], front).into_iter().collect() } else { vec![] }
}

/// «Открой ютуб и найди кошек и собак»: слова поиска тянутся до конца, их не делим.
fn then_search(s: &str, apps: &[App], front: &str) -> Option<Vec<Call>> {
    let (at, find) = [", ", " и ", " потом ", " затем ", " and "].iter().flat_map(|sep| FIND.iter().map(move |f| format!("{sep}{f} ")).filter_map(|f| s.find(&f))).map(|at| (at, &s[at..])).min_by_key(|f| f.0)?;
    let first = s[..at].trim_end_matches([' ', ',']).trim_end_matches(" а").trim_end_matches(" и");
    let find = find.trim_start_matches([' ', ',']);
    let find = after(find, &["и", "потом", "затем", "and"]).unwrap_or(find);
    let first = one(&tidy(first), apps, front)?;
    let then = search(find, next(&first, apps, front))?;
    let args = |c: &Call| serde_json::from_str::<Value>(&c.arguments).unwrap_or_default();
    // Сайт открывать отдельно незачем: сразу откроется страница с найденным.
    if first.name == "open_site" && args(&then)["where"] == "here" {
        let site = sites::SITES.iter().find(|s| args(&first)["address"] == s.host);
        return Some(vec![call("search_site", json!({"where": site.map_or("only here", |s| s.host), "text": args(&then)["text"]}))]).filter(|_| site.is_some());
    }
    if first.name == "open_app" && then.name == "search_site" && next(&first, apps, front) == BROWSER {
        let place = if args(&then)["where"] == "here" { json!("web") } else { args(&then)["where"].clone() };
        return Some(vec![call("search_site", json!({"where": place, "text": args(&then)["text"]}))]);
    }
    Some(vec![first, then])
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

fn one(s: &str, apps: &[App], front: &str) -> Option<Call> {
    focus(s, front).or_else(|| inside(s, front)).or_else(|| search(s, front)).or_else(|| phrase(s)).or_else(|| appearance(s)).or_else(|| moves(s)).or_else(|| alarm(s)).or_else(|| level(s)).or_else(|| press(s)).or_else(|| open(s, apps)).or_else(|| close(s, apps))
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
    let what = site.or_else(|| after(s, &["открой", "открыть", "запусти", "запустить", "включи", "покажи", "переключись на", "перейди в", "перейди на", "перейди к", "зайди в", "зайди на", "зайди", "заходи на", "go to", "open", "launch", "start"]))?;
    let what = after(what, APP).unwrap_or(what);
    if site.is_none() && let Some(app) = apps::named(apps, what) {
        return Some(call("open_app", json!({"name": app.name})));
    }
    let what = what.strip_prefix("сайт ").unwrap_or(what);
    let spoken = what.replace(" точка ", ".").replace(" dot ", ".");
    let what = what.strip_suffix(" в браузере").or_else(|| what.strip_suffix(" в новой вкладке")).unwrap_or(what);
    let known = sites::named(what).map(|s| s.host.to_string());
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
        inside_of("", s)
    }

    fn inside_of(front: &str, s: &str) -> String {
        let app = |id: &str, name: &str, words: &[&str]| App { id: id.into(), name: name.into(), words: words.iter().map(|w| w.to_string()).collect(), ..App::default() };
        let apps = [app("agos-browser", "Браузер", &["интернет"]), app("agos-files", "Файлы", &["папки"]), app("agos-player", "Проигрыватель", &["плеер", "музыка"])];
        let short = |c: Call| {
            let v: Value = serde_json::from_str(&c.arguments).unwrap();
            let args = v.as_object().unwrap().values().map(|v| v.as_str().map_or(v.to_string(), Into::into)).collect::<Vec<_>>().join("|");
            format!("{}({args})", c.name)
        };
        parse(s, &apps, front).into_iter().map(short).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn quiet_is_focus_mode() {
        assert_eq!(said("Тишина"), "focus(|on)");
        assert_eq!(inside_of("agos-browser", "включи режим фокуса"), "focus(agos-browser|on)");
        assert_eq!(said("верни программы"), "focus(|off)");
        assert_eq!(said("тишина в библиотеке"), "");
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
    fn named_sites_and_search_there() {
        for (s, want) in [
            ("Перейди на ютуб", "open_site(youtube.com)"),
            ("Зайди в инстаграм", "open_site(www.instagram.com)"),
            ("Открой гугл карты", "open_site(www.google.com/maps)"),
            ("Открой Каспи в браузере", "open_site(kaspi.kz)"),
            ("Найди на ютубе котиков", "search_site(котиков|youtube.com)"),
            ("Найди песни Димаша на YouTube.", "search_site(песни димаша|youtube.com)"),
            ("Включи на ютубе джаз", "search_site(джаз|youtube.com)"),
            ("Найди в Википедии Алматы", "search_site(алматы|ru.wikipedia.org)"),
            ("Найди в гугле рейсы в Астану", "search_site(рейсы в астану|www.google.com)"),
            ("Открой ютуб и найди кошек и собак", "search_site(кошек и собак|youtube.com)"),
            ("Открой браузер и найди рецепт плова", "search_site(рецепт плова|web)"),
            ("Открой браузер, потом найди на ютубе джаз", "search_site(джаз|youtube.com)"),
            ("Найди рецепт плова в браузере", "search_site(рецепт плова|web)"),
            // Браузера перед глазами нет: ищет и отвечает сам ИИ.
            ("Найди рецепт плова", ""),
            ("Найди в интернете рецепт плова", ""),
            ("Пауза", ""),
        ] {
            assert_eq!(said(s), want, "{s}");
        }
    }

    #[test]
    fn inside_the_open_program() {
        for (front, s, want) in [
            (BROWSER, "Найди рецепт плова", "search_site(рецепт плова|here)"),
            (BROWSER, "Поищи мне, пожалуйста, отели в Стамбуле", "search_site(отели в стамбуле|here)"),
            (BROWSER, "Найди в интернете рецепт плова", "search_site(рецепт плова|web)"),
            (BROWSER, "Найди на этом сайте доставку", "search_site(доставку|only here)"),
            (BROWSER, "Найди на странице цена", "edit(цена|find)"),
            (BROWSER, "Найди файл с отчетом", ""),
            (BROWSER, "Открой первый результат", "press(@1)"),
            (BROWSER, "Включи второе видео", "press(@2)"),
            (BROWSER, "Открой сайт школы номер пять", "search_site(школы номер пять|web)"),
            (BROWSER, "Открой корзину", "press(корзину)"),
            (BROWSER, "Перейди в раздел спорт", "press(раздел спорт)"),
            (BROWSER, "Перейди на ютуб", "open_site(youtube.com)"),
            (BROWSER, "Открой файлы", "open_app(Файлы)"),
            (BROWSER, "Закрой вкладку", "edit(close_tab)"),
            (BROWSER, "Закрой", "close_app()"),
            (BROWSER, "Какая погода в Алматы?", ""),
            (BROWSER, "Открой мне глаза на мир", ""),
            ("agos-editor", "Выдели всё и скопируй", "edit(select_all) edit(copy)"),
            ("agos-editor", "Сохрани", "edit(save)"),
            ("agos-editor", "Найди рецепт плова", ""),
            (PLAYER, "Пауза", "edit(1|player_pause)"),
            (BROWSER, "Видео на весь экран", "edit(full)"),
            (PLAYER, "Перемотай вперёд", "edit(6|player_ahead)"),
            ("agos-shell", "Открой корзину", ""),
        ] {
            assert_eq!(inside_of(front, s), want, "{front}: {s}");
        }
        assert!(inside_of(BROWSER, "Поставь на паузу").starts_with("press(пауза k|"));
    }

    #[test]
    fn the_look_of_the_screen() {
        assert_eq!(said("Сделай акцент синим"), "set_color(синим|accent)");
        assert_eq!(said("поставь зелёный фон"), "set_color(зеленый|background)");
        assert_eq!(said("смени цвет фона на белый"), "set_color(белый|background)");
        assert_eq!(said("включи тему океан"), "set_theme(ocean)");
        assert_eq!(said("светлая тема"), "set_theme(paper)");
        assert_eq!(said("верни обычный вид"), "reset_look()");
        for vague in ["сделай фон как на прошлой неделе", "фон", "что такое тема", "акцент в слове"] {
            assert!(!said(vague).starts_with("set_"), "{vague}: {}", said(vague));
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
            assert!(parse(q, &[], "").is_empty(), "{q}");
        }
    }
}
