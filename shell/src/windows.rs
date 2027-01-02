//! Открытые окна и переключение между ними: протокол wlr-foreign-toplevel-management.

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use serde_json::Value;
use std::sync::{Mutex, OnceLock};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, backend::ObjectId, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1 as Handle};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1 as Manager};

/// Так ИИ называет домашний экран. Окна у него нет: он виден там, где нет других окон.
pub const HOME: &str = "agos-shell";

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub id: ObjectId,
    /// `app_id`, по нему находится приложение.
    pub app: String,
    pub title: String,
    pub active: bool,
    /// Закрывает собой и полосу.
    pub full: bool,
    /// Развёрнуто на весь стол. Сообщает только запасной labwc.
    pub max: bool,
}

/// Куда Hyprland убирает свёрнутые окна.
const HIDDEN: &str = "special:min";

/// Что человек делает с окном (кнопки на заголовке и меню окна).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    Hide,
    Max,
    /// Плиткой или свободно.
    Tile,
    /// На другой монитор.
    Screen,
    Desktop(u8),
}

impl Act {
    pub fn parse(word: &str) -> Option<Act> {
        Some(match word {
            "hide" => Act::Hide,
            "max" => Act::Max,
            "tile" => Act::Tile,
            "screen" => Act::Screen,
            n => Act::Desktop(n.parse().ok().filter(|n| (1..=9).contains(n))?),
        })
    }

    fn dispatch(self) -> String {
        match self {
            Act::Hide => format!("movetoworkspacesilent {HIDDEN}"),
            Act::Max => "fullscreen 1".into(),
            Act::Tile => "togglefloating".into(),
            Act::Screen => "movewindow mon:+1".into(),
            Act::Desktop(n) => format!("movetoworkspace {n}"),
        }
    }
}

/// Окно в ответе `j/clients`: его адрес и свёрнуто ли оно. Из одинаковых берётся то, где были последним.
fn client(clients: &str, app: &str, title: &str) -> Option<(String, bool)> {
    let all: Vec<Value> = serde_json::from_str(clients).ok()?;
    let ours = |c: &&Value| c["class"].as_str() == Some(app);
    let recent = |c: &&Value| c["focusHistoryID"].as_i64().unwrap_or(i64::MAX);
    let best = all.iter().filter(ours).filter(|c| c["title"].as_str() == Some(title)).min_by_key(recent).or_else(|| all.iter().filter(ours).min_by_key(recent))?;
    Some((best["address"].as_str()?.to_string(), best["workspace"]["name"].as_str() == Some(HIDDEN)))
}

/// Свёрнутое окно возвращается на стол, который сейчас перед человеком.
fn restore(app: &str, title: &str) -> Option<String> {
    let (address, hidden) = client(&ask("j/clients")?, app, title)?;
    if hidden {
        let desktop: Value = serde_json::from_str(&ask("j/activeworkspace")?).ok()?;
        ask(&format!("dispatch movetoworkspacesilent {},address:{address}", desktop["id"].as_i64()?))?;
    }
    Some(address)
}

struct Entry {
    window: Window,
    /// Диалог принадлежит другому окну, отдельно его не показываем.
    child: bool,
    /// Композитор ещё не досказал, что это за окно.
    fresh: bool,
    handle: Handle,
}

struct Desk {
    entries: Vec<Entry>,
    seat: Option<WlSeat>,
    connection: Connection,
}

static DESK: OnceLock<Mutex<Desk>> = OnceLock::new();

struct Watch {
    tell: Box<dyn Fn(Vec<Window>) + Send>,
    /// Окна, открытые раньше экрана, уже пересчитаны.
    counted: bool,
}

fn desk() -> std::sync::MutexGuard<'static, Desk> {
    DESK.get().expect("стол создан до событий").lock().expect("стол не ломается")
}

/// Открытые окна сейчас. Пусто, если `watch` ещё не начал.
pub fn list() -> Vec<Window> {
    if DESK.get().is_some() { visible(&desk()) } else { vec![] }
}

fn visible(desk: &Desk) -> Vec<Window> {
    desk.entries.iter().filter(|e| !e.child && !e.window.app.is_empty()).map(|e| e.window.clone()).collect()
}

/// Окно перед человеком. `None`: он на домашнем экране.
pub fn front() -> Option<Window> {
    list().into_iter().find(|w| w.active)
}

/// Кто перед человеком, для режима фокуса (ADR 0057): программа, к которой перешли, оживает.
fn front_changed(windows: &[Window]) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let app = windows.iter().find(|w| w.active).map_or("", |w| &w.app);
    let _ = std::fs::write(std::path::Path::new(&dir).join("agos-front"), app);
}

/// Новый список после каждой перемены. Композитор не умеет: список не придёт никогда.
pub fn watch(tell: impl Fn(Vec<Window>) + Send + 'static) {
    std::thread::spawn(move || {
        let Ok(connection) = Connection::connect_to_env() else { return };
        if DESK.set(Mutex::new(Desk { entries: vec![], seat: None, connection: connection.clone() })).is_err() {
            return;
        }
        let mut queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        let mut state = Watch { tell: Box::new(tell), counted: false };
        // Первый круг приносит список возможностей, второй окна, которые уже есть.
        state.counted = (0..2).all(|_| queue.roundtrip(&mut state).is_ok());
        while queue.blocking_dispatch(&mut state).is_ok() {}
        // Композитора больше нет, и экрану жить незачем.
        std::process::exit(1);
    });
}

/// Показывает окно поверх остальных, свёрнутое разворачивает. `false`: такого окна нет.
pub fn show(wanted: impl Fn(&Window) -> bool) -> bool {
    if let Some(found) = list().into_iter().find(|w| wanted(w)) {
        restore(&found.app, &found.title);
    }
    act(wanted, |e, seat| {
        e.handle.unset_minimized();
        e.handle.activate(seat)
    })
}

/// Действие с одним окном, `id == None`: с тем, что перед человеком.
pub fn manage(id: Option<ObjectId>, what: Act) -> bool {
    let Some(window) = list().into_iter().find(|w| id.as_ref().map_or(w.active, |id| w.id == *id)) else { return false };
    if hyprland_runs() {
        if id.is_some() {
            // Свёрнутое сначала вернуть, потом сделать окно текущим: не всякое действие принимает адрес.
            let Some(address) = restore(&window.app, &window.title) else { return false };
            if ask(&format!("dispatch focuswindow address:{address}")).is_none() {
                return false;
            }
        }
        return ask(&format!("dispatch {}", what.dispatch())).is_some_and(|a| done(&a));
    }
    // Запасной labwc: один рабочий стол, перенос на другой монитор делают клавиши из rc.xml.
    act(
        |w| w.id == window.id,
        |e, seat| match what {
            Act::Hide => e.handle.set_minimized(),
            Act::Max => {
                e.handle.activate(seat);
                if e.window.max { e.handle.unset_maximized() } else { e.handle.set_maximized() }
            }
            Act::Tile | Act::Screen | Act::Desktop(_) => {}
        },
    )
}

pub fn close(wanted: impl Fn(&Window) -> bool) -> bool {
    act(wanted, |e, _| e.handle.close())
}

fn act(wanted: impl Fn(&Window) -> bool, act: impl Fn(&Entry, &WlSeat)) -> bool {
    if DESK.get().is_none() {
        return false;
    }
    let desk = desk();
    let (Some(seat), Some(entry)) = (&desk.seat, desk.entries.iter().find(|e| !e.child && wanted(&e.window))) else { return false };
    act(entry, seat);
    desk.connection.flush().is_ok()
}

/// Показать окно из программы: список окон есть только у экрана. `false`: такого окна нет.
pub fn raise(app: &str) -> bool {
    std::process::Command::new("agos-shell").args(["raise", app]).status().is_ok_and(|s| s.success())
}

/// Следующее или прошлое окно по кругу.
pub fn next(back: bool) -> Option<Window> {
    let all = list();
    let step = if back { all.len().checked_sub(1)? } else { 1 };
    let at = all.iter().position(|w| w.active).map_or(0, |i| (i + step) % all.len());
    let next = all.get(at)?.clone();
    show(|w| w.id == next.id).then_some(next)
}

/// Домашний экран виден там, где нет окон. В Hyprland это пустой рабочий стол, а в запасном labwc
/// рабочий стол один, и окна сворачиваются.
pub fn home() -> bool {
    if let Some(told) = hyprland("dispatch workspace emptym") {
        return told;
    }
    if DESK.get().is_none() {
        return false;
    }
    let desk = desk();
    desk.entries.iter().for_each(|e| e.handle.set_minimized());
    desk.connection.flush().is_ok()
}

/// Hyprland отказывает, если переключаться некуда: пустой стол уже открыт. Для «домой» это успех.
fn done(answer: &str) -> bool {
    matches!(answer.trim(), "ok" | "Previous workspace doesn't exist")
}

pub fn hyprland_runs() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

/// Ответ Hyprland. `None`: композитор другой или молчит.
pub fn ask(question: &str) -> Option<String> {
    let place = std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("hypr").join(std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE")?);
    let mut answer = String::new();
    UnixStream::connect(place.join(".socket.sock"))
        .and_then(|mut s| {
            s.set_read_timeout(Some(std::time::Duration::from_secs(1)))?;
            s.write_all(question.as_bytes())?;
            s.read_to_string(&mut answer)
        })
        .ok()?;
    Some(answer)
}

/// Просьба к Hyprland. `None`: композитор другой.
fn hyprland(question: &str) -> Option<bool> {
    hyprland_runs().then(|| ask(question).is_some_and(|a| done(&a)))
}

impl Dispatch<wl_registry::WlRegistry, ()> for Watch {
    fn event(_: &mut Self, registry: &wl_registry::WlRegistry, event: wl_registry::Event, _: &(), _: &Connection, queue: &QueueHandle<Self>) {
        let wl_registry::Event::Global { name, interface, version } = event else { return };
        if interface == WlSeat::interface().name {
            desk().seat = Some(registry.bind(name, 1, queue, ()));
        } else if interface == Manager::interface().name {
            registry.bind::<Manager, _, _>(name, version.min(3), queue, ());
        }
    }
}

impl Dispatch<WlSeat, ()> for Watch {
    fn event(_: &mut Self, _: &WlSeat, _: <WlSeat as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<Manager, ()> for Watch {
    fn event(_: &mut Self, _: &Manager, event: manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let manager::Event::Toplevel { toplevel } = event {
            let window = Window { id: toplevel.id(), app: String::new(), title: String::new(), active: false, full: false, max: false };
            desk().entries.push(Entry { window, child: false, fresh: true, handle: toplevel });
        }
    }

    event_created_child!(Watch, Manager, [manager::EVT_TOPLEVEL_OPCODE => (Handle, ())]);
}

impl Dispatch<Handle, ()> for Watch {
    fn event(watch: &mut Self, of: &Handle, event: handle::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        let mut desk = desk();
        let Some(at) = desk.entries.iter().position(|e| e.handle == *of) else { return };
        let entry = &mut desk.entries[at];
        match event {
            handle::Event::Title { title } => entry.window.title = title,
            handle::Event::AppId { app_id } => entry.window.app = app_id,
            handle::Event::Parent { parent } => entry.child = parent.is_some(),
            handle::Event::State { state } => {
                let is = |one: handle::State| state.chunks_exact(4).any(|s| u32::from_ne_bytes(s.try_into().expect("четыре байта")) == one as u32);
                entry.window.active = is(handle::State::Activated);
                entry.window.full = is(handle::State::Fullscreen);
                entry.window.max = is(handle::State::Maximized);
            }
            handle::Event::Closed => {
                desk.entries.remove(at).handle.destroy();
                let now = visible(&desk);
                front_changed(&now);
                (watch.tell)(now);
            }
            handle::Event::Done => {
                // Пока человек печатает на домашнем экране, Hyprland оставляет клавиатуру там, и пароль
                // для нового терминала ушёл бы ИИ. Новое окно получает клавиатуру всегда.
                let entry = &mut desk.entries[at];
                if std::mem::take(&mut entry.fresh) && watch.counted && !entry.window.active {
                    let handle = entry.handle.clone();
                    if let Some(seat) = &desk.seat {
                        handle.activate(seat);
                        let _ = desk.connection.flush();
                    }
                }
                let now = visible(&desk);
                front_changed(&now);
                (watch.tell)(now);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_is_found_by_program_and_title() {
        let clients = r#"[
            {"address":"0x1","class":"foot","title":"один","focusHistoryID":2,"workspace":{"name":"1"}},
            {"address":"0x2","class":"foot","title":"два","focusHistoryID":1,"workspace":{"name":"special:min"}},
            {"address":"0x3","class":"mpv","title":"один","focusHistoryID":0,"workspace":{"name":"2"}}
        ]"#;
        assert_eq!(client(clients, "foot", "один"), Some(("0x1".into(), false)));
        assert_eq!(client(clients, "foot", "два"), Some(("0x2".into(), true)));
        assert_eq!(client(clients, "foot", "новое имя"), Some(("0x2".into(), true)));
        assert_eq!(client(clients, "xeyes", ""), None);
        assert_eq!(client("не ответ", "foot", ""), None);
    }

    #[test]
    fn words_of_window_actions() {
        assert_eq!(Act::parse("hide"), Some(Act::Hide));
        assert_eq!(Act::parse("3"), Some(Act::Desktop(3)));
        assert_eq!(Act::parse("0"), None);
        assert_eq!(Act::parse("exec"), None);
    }
}
