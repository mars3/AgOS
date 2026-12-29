//! Кнопки, ссылки и поля открытого приложения по их названиям (ADR 0026).
//!
//! Приложение само рассказывает о них через дерево доступности (AT-SPI), тем же путём, что и
//! программам для незрячих. У каждого приложения своя шина `$XDG_RUNTIME_DIR/<app_id>/a11y`,
//! поэтому захваченный сайтом браузер не дотянется до редактора. Экран доверия дерева не отдаёт
//! вовсе: на этих шинах его нет.

use agos_shell::{apps, windows};
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use zbus::blocking::{Connection, Proxy, connection::Builder};
use zbus::zvariant::OwnedObjectPath;

type Place = (String, OwnedObjectPath);
type Res<T> = Result<T, String>;

/// Зависшее приложение не должно держать ИИ.
const ANSWER: Duration = Duration::from_millis(1500);
const PATIENCE: Duration = Duration::from_secs(4);
/// Служба инструментов ждёт ответа 12 секунд, вместе с самим нажатием надо успеть.
const SETTLE: Duration = Duration::from_secs(4);
const MANY: usize = 400;
const SHOWN: usize = 12;

// Номера из atspi-constants.h.
const ACTIVE: u32 = 1;
const EDITABLE: u32 = 7;
const ENABLED: u32 = 8;
const FOCUSABLE: u32 = 11;
const FOCUSED: u32 = 12;
const MULTI_LINE: u32 = 17;
const SENSITIVE: u32 = 24;
const SHOWING: u32 = 25;
const LINK: u32 = 88;
const TAB: u32 = 37;
const MENU: u32 = 33;
/// Адресная строка браузера.
const ADDRESS: u32 = 11;
const PASSWORD: u32 = 40;
const PAGE: u32 = 95;
const HEADING: u32 = 83;
/// Флажок, меню и его пункты, вкладка, кнопка, переключатель, список, ссылка, кнопка с меню.
const PRESSED: &[u32] = &[7, 8, 11, MENU, 35, TAB, 43, 44, 45, 62, LINK, 129, 130];

#[derive(Clone)]
struct Found {
    place: Place,
    role: u32,
    name: String,
}

struct App {
    id: String,
    bus: Connection,
}

/// Что показано человеку последним: «нажми 2» и разрешённое нажатие относятся к этому.
#[derive(Default)]
struct Last {
    count: u64,
    /// Номер для службы инструментов.
    kept: HashMap<String, (String, Found, Instant)>,
    /// Пронумерованный список и приложение, из которого он.
    listed: (String, Vec<Found>),
    /// Поле, куда писали последним.
    field: Option<Place>,
    /// Где стоял курсор до Ctrl+F и строка поиска, которую уже находили.
    marked: Option<Place>,
    sought: Option<Place>,
}

static LAST: Mutex<Option<Last>> = Mutex::new(None);

fn last<T>(f: impl FnOnce(&mut Last) -> T) -> T {
    f(LAST.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default())
}

fn silent(name: &str) -> String {
    format!("«{name}» не рассказывает о своих кнопках, нажать их голосом нельзя")
}

impl App {
    /// Приложение, окно которого сейчас перед человеком.
    fn front() -> Res<App> {
        let id = windows::front().ok_or("Сначала откройте приложение")?.app;
        App::open(&id)
    }

    fn open(id: &str) -> Res<App> {
        // Имя окна придумывает программа, а здесь оно становится частью пути.
        let known = apps::load().into_iter().find(|a| a.owns(id)).ok_or("Это приложение AgOS не знает")?;
        let run = std::env::var("XDG_RUNTIME_DIR").map_err(|_| "Нет сеанса")?;
        let bus = Builder::address(format!("unix:path={run}/{id}/a11y").as_str()).and_then(|b| b.method_timeout(ANSWER).build());
        Ok(App { id: id.into(), bus: bus.map_err(|_| silent(&known.name))? })
    }

    fn at<'a>(&'a self, place: &'a Place, part: &'static str) -> zbus::Result<Proxy<'a>> {
        // Свойства не кэшируем: страница меняется между вопросом и нажатием.
        zbus::blocking::proxy::Builder::new(&self.bus)
            .destination(place.0.as_str())?
            .path(place.1.as_ref())?
            .interface(part)?
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build()
    }

    fn children(&self, place: &Place) -> zbus::Result<Vec<Place>> {
        self.at(place, "org.a11y.atspi.Accessible")?.call("GetChildren", &())
    }

    fn state(&self, place: &Place) -> zbus::Result<u64> {
        let bits: Vec<u32> = self.at(place, "org.a11y.atspi.Accessible")?.call("GetState", &())?;
        Ok(u64::from(bits.first().copied().unwrap_or(0)) | u64::from(bits.get(1).copied().unwrap_or(0)) << 32)
    }

    fn role(&self, place: &Place) -> zbus::Result<u32> {
        self.at(place, "org.a11y.atspi.Accessible")?.call("GetRole", &())
    }

    fn name(&self, place: &Place) -> zbus::Result<String> {
        Ok(clean(&self.at(place, "org.a11y.atspi.Accessible")?.get_property::<String>("Name")?))
    }

    /// Окна этого приложения, а если известно активное, то только оно: диалог закрывает остальное.
    fn frames(&self) -> zbus::Result<Vec<Place>> {
        let root = ("org.a11y.atspi.Registry".to_string(), OwnedObjectPath::try_from("/org/a11y/atspi/accessible/root")?);
        let mut all = vec![];
        for app in self.children(&root)? {
            for frame in self.children(&app).unwrap_or_default() {
                let state = self.state(&frame).unwrap_or(0);
                if has(state, SHOWING) {
                    all.push((has(state, ACTIVE), frame));
                }
            }
        }
        let any = all.iter().any(|f| f.0);
        Ok(all.into_iter().filter(|f| f.0 || !any).map(|f| f.1).collect())
    }

    /// Всё видимое с нужной ролью или состоянием. Ищет само приложение, одним запросом.
    fn matches(&self, frame: &Place, roles: &[u32], state: u32) -> zbus::Result<Vec<Place>> {
        const ALL: i32 = 1;
        const ANY: i32 = 2;
        let mut bits = [0u32; 4];
        // Ролей старше 127 в таком запросе нет, их видит только обход.
        roles.iter().filter(|r| **r < 128).for_each(|r| bits[(r / 32) as usize] |= 1 << (r % 32));
        let states = vec![(1u32 << SHOWING | 1 << state) as i32, 0];
        let none: HashMap<String, String> = HashMap::new();
        let rule = (states, ALL, none, ALL, bits.map(|b| b as i32).to_vec(), if roles.is_empty() { ALL } else { ANY }, Vec::<String>::new(), ALL, false);
        self.at(frame, "org.a11y.atspi.Collection")?.call("GetMatches", &(rule, 1u32, MANY as i32, true))
    }

    /// То же обходом: GTK 4 искать не умеет. Невидимые ветви не открываем.
    fn walk(&self, frame: &Place, wanted: impl Fn(u32, u64) -> bool) -> Vec<Place> {
        let until = Instant::now() + PATIENCE;
        let (mut stack, mut found) = (vec![frame.clone()], vec![]);
        while let Some(place) = stack.pop().filter(|_| Instant::now() < until && found.len() < MANY) {
            let Ok(state) = self.state(&place) else { continue };
            if !has(state, SHOWING) {
                continue;
            }
            if wanted(self.role(&place).unwrap_or(0), state) {
                found.push(place.clone());
            }
            stack.extend(self.children(&place).unwrap_or_default().into_iter().rev());
        }
        found
    }

    fn see(&self, roles: &'static [u32], state: u32, page: bool) -> Res<Vec<(Found, u64)>> {
        let broken = |_| "Приложение не отвечает".to_string();
        let mut all = vec![];
        let mut frames = self.frames().map_err(broken)?;
        if page {
            let pages: Vec<Place> = frames.iter().flat_map(|f| self.matches(f, &[PAGE], SHOWING).unwrap_or_default()).collect();
            frames = if pages.is_empty() { frames } else { pages };
        }
        for frame in frames {
            let places = self.matches(&frame, roles, state).unwrap_or_else(|_| self.walk(&frame, |r, s| has(s, state) && (roles.is_empty() || roles.contains(&r))));
            for place in places {
                let (Ok(name), Ok(role), Ok(state)) = (self.name(&place), self.role(&place), self.state(&place)) else { continue };
                // GTK 3 и браузер отмечают живое словом ENABLED, GTK 4 словом SENSITIVE.
                if has(state, ENABLED) || has(state, SENSITIVE) {
                    all.push((Found { place, role, name }, state));
                }
            }
        }
        Ok(all)
    }

    /// `page`: только внутри страницы, если она есть. Кнопки самого браузера человек и так знает.
    fn pressed(&self, page: bool, enough: impl Fn(&[Found]) -> bool) -> Res<Vec<Found>> {
        steady(|| self.pressed_now(page), enough)
    }

    fn pressed_now(&self, page: bool) -> Res<Vec<Found>> {
        let actions = |f: &Found| self.at(&f.place, "org.a11y.atspi.Action").and_then(|p| p.get_property::<i32>("NActions")).unwrap_or(0);
        Ok(self.see(PRESSED, SHOWING, page)?.into_iter().map(|f| f.0).filter(|f| !f.name.is_empty() && actions(f) > 0).collect())
    }

    fn pages(&self) -> Vec<Place> {
        self.frames().unwrap_or_default().iter().flat_map(|f| self.matches(f, &[PAGE], SHOWING).unwrap_or_default()).collect()
    }

    /// «Открой первый результат»: на страницах с найденным, в новостях и у роликов это заголовки-ссылки.
    fn result(&self, n: usize) -> Res<Found> {
        let link = |place: Place| (self.role(&place).ok()? == LINK).then_some(place);
        let of = |heading: &Place| {
            // Ссылка бывает и внутри заголовка, и вокруг него.
            let parent: Option<Place> = self.at(heading, "org.a11y.atspi.Accessible").ok()?.get_property("Parent").ok();
            parent.and_then(link).or_else(|| self.walk(heading, |r, _| r == LINK).into_iter().next())
        };
        let titles = || {
            let mut found: Vec<Found> = vec![];
            for heading in self.pages().iter().flat_map(|p| self.matches(p, &[HEADING], SHOWING).unwrap_or_default()) {
                let Some(place) = of(&heading) else { continue };
                let name = self.name(&place).unwrap_or_default();
                if !name.is_empty() && !found.iter().any(|f| f.place == place) {
                    found.push(Found { place, role: LINK, name });
                }
                if found.len() >= n {
                    break;
                }
            }
            Ok(found)
        };
        steady(titles, |all| all.len() >= n)?.into_iter().nth(n.wrapping_sub(1)).ok_or_else(|| "Не вижу здесь столько результатов. Спросите: «Что можно нажать?»".into())
    }

    /// Показать службе инструментов номер вместо пути.
    fn keep(self, f: Found) -> String {
        last(|l| {
            if l.kept.len() > 20 {
                l.kept.clear();
            }
            l.count += 1;
            let id = format!("{}#{}", self.id, l.count);
            l.kept.insert(id.clone(), (self.id, f, Instant::now()));
            id
        })
    }
}

/// Браузер собирает сведения о странице только после первого вопроса, и сначала их не хватает.
/// Верим ответу, который не изменился за четверть секунды. Если нужного в нём нет, ждём до двух секунд.
fn steady<T>(ask: impl Fn() -> Res<Vec<T>>, enough: impl Fn(&[T]) -> bool) -> Res<Vec<T>> {
    let mut all = ask()?;
    for _ in 0..8 {
        std::thread::sleep(Duration::from_millis(250));
        let again = ask()?;
        let same = again.len() == all.len();
        all = again;
        if same && enough(&all) {
            break;
        }
    }
    Ok(all)
}

fn has(state: u64, bit: u32) -> bool {
    state >> bit & 1 == 1
}

/// Название пишет сайт. Человек увидит одну строку без невидимых знаков.
fn clean(s: &str) -> String {
    let hidden = |c: &char| c.is_control() && !c.is_whitespace() || matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{fffc}' | '\u{feff}' | '\u{e000}'..='\u{f8ff}');
    let line = s.chars().filter(|c| !hidden(c)).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > 80 { line.chars().take(79).chain(['…']).collect() } else { line }
}

/// Насколько название подходит к сказанному. Меньше значит лучше.
fn fit(name: &str, said: &str) -> Option<u8> {
    let (n, s) = (apps::plain(name), apps::plain(said));
    if s.is_empty() || n.is_empty() {
        return None;
    }
    let same = |a: &String, b: &String| apps::same(a, b);
    match () {
        () if n == s => Some(0),
        () if n.len() == s.len() && n.iter().zip(&s).all(|(a, b)| same(a, b)) => Some(1),
        () if n.starts_with(&s) => Some(2),
        () if s.iter().all(|w| n.iter().any(|m| same(m, w))) => Some(3),
        () => None,
    }
}

fn lines(all: &[Found]) -> String {
    let mut lines: Vec<String> = all.iter().take(SHOWN).enumerate().map(|(i, f)| format!("{}. {}", i + 1, f.name)).collect();
    if all.len() > SHOWN {
        lines.push(format!("и ещё {}", all.len() - SHOWN));
    }
    // Одна строка: переводы строк в протоколе служебные.
    lines.join("; ")
}

/// Как это могут назвать: у кнопки ролика на разных языках разные имена. Берём первое, которое нашлось.
fn variant<'a>(all: &[Found], said: &'a str) -> &'a str {
    if !said.contains('|') {
        return said;
    }
    said.split('|').find(|name| all.iter().any(|f| fit(&f.name, name).is_some())).unwrap_or("")
}

fn choose(app: &App, all: Vec<Found>, said: &str) -> Res<Found> {
    if let Some(n) = said.strip_prefix('#').and_then(|n| n.parse::<usize>().ok()) {
        return last(|l| if l.listed.0 == app.id { l.listed.1.get(n.wrapping_sub(1)).filter(|_| n <= SHOWN).cloned() } else { None }).ok_or_else(|| "Под этим номером ничего нет. Спросите: «Что можно нажать?»".into());
    }
    let best = all.iter().filter_map(|f| fit(&f.name, said)).min().ok_or_else(|| format!("Не вижу здесь «{}». Спросите: «Что можно нажать?»", clean(said)))?;
    let mut right: Vec<Found> = all.into_iter().filter(|f| fit(&f.name, said) == Some(best)).collect();
    if right.len() == 1 {
        return Ok(right.remove(0));
    }
    let text = format!("Подходит несколько: {}. Скажите, например: «Нажми 2»", lines(&right));
    last(|l| l.listed = (app.id.clone(), right));
    Err(text)
}

/// Номер, вид (`go` или `press`) и название того, что будет нажато.
pub fn find(said: &str) -> Res<String> {
    let app = App::front()?;
    let f = if let Some(n) = said.strip_prefix('@').and_then(|n| n.parse().ok()) {
        app.result(n)?
    } else {
        let all = if said.starts_with('#') { vec![] } else { app.pressed(false, |all| said.split('|').any(|s| all.iter().any(|f| fit(&f.name, s).is_some())))? };
        let one = variant(&all, said);
        if one.is_empty() {
            return Err("Не вижу здесь такой кнопки. Спросите: «Что можно нажать?»".into());
        }
        let said = one;
        choose(&app, all, said)?
    };
    let kind = if [LINK, TAB, MENU].contains(&f.role) { "go" } else { "press" };
    let name = f.name.clone();
    Ok(format!("{}\t{kind}\t{name}", app.keep(f)))
}

/// Почему найденное раньше сейчас трогать нельзя.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Changed {
    Name,
    Role,
    Hidden,
    Gone,
    Silent,
}

impl Changed {
    fn say(&self) -> &'static str {
        match self {
            Changed::Name => "На экране уже другое: название сменилось. Ничего не трогаю",
            Changed::Role => "На экране уже другое: на этом месте не то, что было. Ничего не трогаю",
            Changed::Hidden => "Этого больше не видно на экране, ничего не трогаю",
            Changed::Gone => "Этого больше нет на экране, ничего не трогаю",
            Changed::Silent => "Приложение не отвечает, ничего не трогаю",
        }
    }
}

/// Пока вопрос закрывал экран, приложение могло замереть, поэтому молчанию и невидимости даём время.
/// Другое название или вид окончательны: это подмена, ждать нечего. Сверяется всё сразу и каждый раз заново.
fn settle(patience: Duration, check: impl Fn() -> Result<(), Changed>) -> Result<(), Changed> {
    let start = Instant::now();
    let mut waited = None;
    loop {
        match check() {
            Ok(()) => {
                if let Some(why) = waited {
                    eprintln!("руки: приложение пришло в себя за {} мс, было {why:?}", start.elapsed().as_millis());
                }
                return Ok(());
            }
            Err(why) if matches!(why, Changed::Name | Changed::Role) || start.elapsed() >= patience => {
                eprintln!("руки: отказ через {} мс, {why:?}", start.elapsed().as_millis());
                return Err(why);
            }
            Err(why) => waited = Some(why),
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn kept(id: &str) -> Res<(App, Found)> {
    let (app, f, since) = last(|l| l.kept.remove(id)).ok_or("Эта просьба уже устарела, повторите её")?;
    let app = App::open(&app)?;
    app.unchanged(&f, SETTLE)?;
    // Человек думал над вопросом, и вопрос закрывал окно.
    if browser(&app.id) && since.elapsed() > Duration::from_secs(1) {
        app.fresh(&f)?;
        app.unchanged(&f, Duration::ZERO)?;
    }
    Ok((app, f))
}

impl App {
    /// Пока человек думал, страница могла подставить на это место другое.
    fn unchanged(&self, f: &Found, patience: Duration) -> Res<()> {
        let failed = |e: zbus::Error| if matches!(e, zbus::Error::MethodError(..)) { Changed::Gone } else { Changed::Silent };
        let check = || {
            let (name, role, state) = (self.name(&f.place).map_err(failed)?, self.role(&f.place).map_err(failed)?, self.state(&f.place).map_err(failed)?);
            match () {
                () if name != f.name => Err(Changed::Name),
                () if role != f.role => Err(Changed::Role),
                () if !has(state, SHOWING) => Err(Changed::Hidden),
                () => Ok(()),
            }
        };
        Ok(settle(patience, check).map_err(|why| why.say())?)
    }

    /// Закрытое окно браузер не обновляет: сразу после вопроса он ещё называет кнопку по-старому,
    /// хотя на странице уже другая. Новые названия он сообщает раньше, чем новый курсор, поэтому
    /// переставляем курсор и ждём, пока он появится.
    fn fresh(&self, f: &Found) -> Res<()> {
        let stale = |_| Changed::Silent.say().to_string();
        let focus = |place: &Place| self.at(place, "org.a11y.atspi.Component").and_then(|p| p.call::<_, _, bool>("GrabFocus", &()));
        let focused = || self.state(&f.place).is_ok_and(|s| has(s, FOCUSED));
        let state = self.state(&f.place).map_err(stale)?;
        if !has(state, FOCUSABLE) {
            std::thread::sleep(Duration::from_secs(1));
            return Ok(());
        }
        if has(state, FOCUSED) {
            let page = self.frames().map_err(stale)?.iter().find_map(|w| self.matches(w, &[PAGE], SHOWING).ok()?.into_iter().next());
            focus(&page.ok_or_else(|| Changed::Silent.say().to_string())?).map_err(stale)?;
            if !soon(|| !focused()) {
                return Err(Changed::Silent.say().into());
            }
        }
        focus(&f.place).map_err(stale)?;
        if soon(focused) { Ok(()) } else { Err(Changed::Silent.say().into()) }
    }
}

pub fn press(id: &str) -> Res<String> {
    let start = Instant::now();
    let (app, f) = kept(id)?;
    // Служба инструментов скоро перестанет ждать. Нажать после её отказа хуже, чем не нажать.
    if start.elapsed() > Duration::from_secs(9) {
        return Err(Changed::Silent.say().into());
    }
    let done: bool = app.at(&f.place, "org.a11y.atspi.Action").and_then(|p| p.call("DoAction", &(0i32,))).map_err(|_| "Приложение не дало это нажать")?;
    if done { Ok(f.name) } else { Err("Приложение не дало это нажать".into()) }
}

/// Ставит курсор на найденное, ничего не нажимая.
pub fn focus(id: &str) -> Res<String> {
    let (app, f) = kept(id)?;
    let _ = app.at(&f.place, "org.a11y.atspi.Component").and_then(|p| p.call::<_, _, bool>("GrabFocus", &()));
    if soon(|| app.state(&f.place).is_ok_and(|s| has(s, FOCUSED))) { Ok(f.name) } else { Err("Приложение не дало это выбрать".into()) }
}

/// Что здесь можно нажать.
pub fn look() -> Res<String> {
    let app = App::front()?;
    let all = app.pressed(true, |all| !all.is_empty())?;
    if all.is_empty() {
        return Err("Кнопок с названиями здесь не видно".into());
    }
    let text = lines(&all);
    last(|l| l.listed = (app.id, all));
    Ok(text)
}

/// Поле, куда попадёт текст: названное, иначе то, где курсор, иначе единственное.
pub fn field(said: &str) -> Res<String> {
    let app = App::front()?;
    let mut all = steady(|| app.see(&[], EDITABLE, false), |all| all.iter().any(|(f, _)| if said.is_empty() { f.role != ADDRESS } else { fit(&f.name, said).is_some() }))?;
    all.retain(|(f, _)| app.at(&f.place, "org.a11y.atspi.EditableText").is_ok());
    let f = if said.is_empty() {
        match all.iter().position(|(_, s)| has(*s, FOCUSED)) {
            Some(i) => all.remove(i).0,
            // Человек продолжает диктовать туда же.
            None if all.iter().any(|(f, _)| last(|l| l.field.as_ref() == Some(&f.place))) => all.into_iter().map(|f| f.0).find(|f| last(|l| l.field.as_ref() == Some(&f.place))).ok_or("Не вижу поля для текста")?,
            // Адресная строка браузера есть всегда, сама по себе она не цель.
            None => {
                let mut fields: Vec<Found> = all.into_iter().map(|f| f.0).filter(|f| f.role != ADDRESS).collect();
                match fields.len() {
                    0 => return Err("Не вижу поля для текста".into()),
                    1 => fields.remove(0),
                    _ => return Err(format!("Полей несколько: {}. Скажите, в какое", lines(&fields.into_iter().filter(|f| !f.name.is_empty()).collect::<Vec<_>>()))),
                }
            }
        }
    } else {
        let named: Vec<Found> = all.into_iter().map(|f| f.0).filter(|f| !f.name.is_empty()).collect();
        let best = named.iter().filter_map(|f| fit(&f.name, said)).min().ok_or_else(|| format!("Не вижу поля «{}»", clean(said)))?;
        let mut right: Vec<Found> = named.into_iter().filter(|f| fit(&f.name, said) == Some(best)).collect();
        if right.len() > 1 {
            return Err(format!("Полей с таким названием несколько: {}", lines(&right)));
        }
        right.remove(0)
    };
    if f.role == PASSWORD {
        return Err("Пароли голосом не ввожу".into());
    }
    let name = f.name.clone();
    Ok(format!("{}\t{name}", app.keep(f)))
}

/// Ждёт до полутора секунд, пока приложение не сделает то, о чём просили.
fn soon(done: impl Fn() -> bool) -> bool {
    (0..15).any(|_| {
        std::thread::sleep(Duration::from_millis(100));
        done()
    })
}

/// Окно браузера: самого или сайта-приложения (ADR 0046).
fn browser(id: &str) -> bool {
    id == "agos-browser" || id.starts_with("agos-site-")
}

/// Имя сайта, который открыт в браузере перед человеком.
pub fn site() -> Option<String> {
    let app = App::front().ok().filter(|a| browser(&a.id))?;
    let page = app.pages().into_iter().next()?;
    let url: String = app.at(&page, "org.a11y.atspi.Document").ok()?.call("GetAttributeValue", &("DocURL",)).ok()?;
    let host = url.strip_prefix("https://")?.split(['/', '?', '#', ':']).next()?;
    (host.len() < 254 && host.chars().all(|c| c.is_alphanumeric() || ".-".contains(c))).then(|| host.to_lowercase())
}

impl App {
    fn cursor(&self) -> Option<(Found, u64)> {
        self.see(&[], EDITABLE, false).ok()?.into_iter().find(|(_, s)| has(*s, FOCUSED))
    }
}

/// Перед Ctrl+F: запоминает, где курсор стоит сейчас.
pub fn mark() -> Res<String> {
    let place = App::front()?.cursor().map(|c| c.0.place);
    last(|l| l.marked = place);
    Ok(String::new())
}

/// Слова для строки поиска, которую программа только что открыла по Ctrl+F. Прошлые слова заменяются,
/// поэтому это должна быть именно она: одна строка, и до Ctrl+F курсор стоял не в ней.
/// Иначе программа поиск не открыла, а курсор остался в тексте человека.
pub fn seek(text: &str) -> Res<String> {
    let app = App::front()?;
    let (marked, sought) = last(|l| (l.marked.take(), l.sought.clone()));
    let line = || app.cursor().filter(|(f, s)| f.role != PASSWORD && !has(*s, MULTI_LINE) && (Some(&f.place) != marked.as_ref() || Some(&f.place) == sought.as_ref())).map(|c| c.0);
    let until = Instant::now() + PATIENCE;
    let f = loop {
        match line() {
            Some(f) => break f,
            None if Instant::now() > until => return Err("Эта программа не дала искать внутри".into()),
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    last(|l| l.sought = Some(f.place.clone()));
    let now = || -> zbus::Result<String> { app.at(&f.place, "org.a11y.atspi.Text")?.call("GetText", &(0i32, -1i32)) };
    let work = || -> zbus::Result<bool> {
        let part = app.at(&f.place, "org.a11y.atspi.EditableText")?;
        // Браузер сам выделяет прошлые слова и пишет вместо них, остальным помогаем.
        if !browser(&app.id) {
            let _ = part.call::<_, _, bool>("DeleteText", &(0i32, now()?.chars().count() as i32));
        }
        let _: bool = part.call("InsertText", &(0i32, text, text.len() as i32))?;
        Ok(soon(|| now().is_ok_and(|t| t.trim() == text)))
    };
    if work().unwrap_or(false) { Ok(String::new()) } else { Err("Эта программа не дала искать внутри".into()) }
}

/// Только добавляет в конец: написанное человеком не стирается.
pub fn write(id: &str, text: &str) -> Res<String> {
    let (app, f) = kept(id)?;
    let count = || app.at(&f.place, "org.a11y.atspi.Text")?.get_property::<i32>("CharacterCount");
    let work = || -> zbus::Result<bool> {
        let _ = app.at(&f.place, "org.a11y.atspi.Component")?.call::<_, _, bool>("GrabFocus", &());
        // Браузер пишет туда, где курсор (`browser/typing.c`). Без курсора текст ушёл бы в чужое поле.
        if !soon(|| app.state(&f.place).is_ok_and(|s| has(s, FOCUSED))) && browser(&app.id) {
            return Ok(false);
        }
        let had = count()?;
        let part = app.at(&f.place, "org.a11y.atspi.Text")?;
        let before: String = if had > 0 { part.call("GetText", &(had - 1, had))? } else { String::new() };
        let _ = part.call::<_, _, bool>("SetCaretOffset", &(had,));
        let text = if before.is_empty() || before.ends_with(char::is_whitespace) { text.to_string() } else { format!(" {text}") };
        let _: bool = app.at(&f.place, "org.a11y.atspi.EditableText")?.call("InsertText", &(had, text.as_str(), text.len() as i32))?;
        // «Готово» приложение отвечает всегда, поэтому смотрим на само поле.
        Ok(soon(|| count().is_ok_and(|now| now != had)))
    };
    if work().unwrap_or(false) {
        last(|l| l.field = Some(f.place.clone()));
        Ok(f.name)
    } else { Err("Приложение не приняло текст".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_matched_like_people_say_them() {
        for (name, said, want) in [
            ("Отправить", "отправить", Some(0)),
            ("Новости", "новость", Some(1)),
            ("Читать далее о погоде", "читать далее", Some(2)),
            ("Все новости спорта", "спорт", Some(3)),
            ("Удалить", "отправить", None),
            ("★", "отправить", None),
            ("Отправить", "", None),
        ] {
            assert_eq!(fit(name, said), want, "{name} / {said}");
        }
    }

    #[test]
    fn a_pause_is_waited_out_but_a_swap_is_not() {
        let turn = std::cell::Cell::new(0);
        let play = |answers: &'static [Option<Changed>]| {
            turn.set(0);
            let got = settle(Duration::from_millis(250), || {
                let now = answers[turn.get().min(answers.len() - 1)];
                turn.set(turn.get() + 1);
                now.map_or(Ok(()), Err)
            });
            (got, turn.get())
        };
        assert_eq!(play(&[None]), (Ok(()), 1));
        assert_eq!(play(&[Some(Changed::Silent), Some(Changed::Hidden), None]), (Ok(()), 3));
        // Прежнее название после подмены уже не поможет.
        assert_eq!(play(&[Some(Changed::Name), None]), (Err(Changed::Name), 1));
        assert_eq!(play(&[Some(Changed::Hidden), Some(Changed::Role), None]), (Err(Changed::Role), 2));
        assert_eq!(play(&[Some(Changed::Hidden)]).0, Err(Changed::Hidden));
    }

    #[test]
    fn a_site_cannot_hide_anything_in_a_name() {
        assert_eq!(clean("Опла\u{202e}тить\n\t 100\u{200b} ₸"), "Оплатить 100 ₸");
        assert_eq!(clean(&"а".repeat(500)).chars().count(), 80);
    }
}
