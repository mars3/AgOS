//! Открытые окна и переключение между ними: протокол wlr-foreign-toplevel-management.

use iced::futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use std::sync::{Mutex, OnceLock};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, backend::ObjectId, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1 as Handle};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1 as Manager};

/// Окно самого экрана: «домой» показывает его.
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
}

struct Entry {
    window: Window,
    /// Диалог принадлежит другому окну, отдельно его не показываем.
    child: bool,
    handle: Handle,
}

struct Desk {
    entries: Vec<Entry>,
    seat: Option<WlSeat>,
    connection: Connection,
}

static DESK: OnceLock<Mutex<Desk>> = OnceLock::new();

struct Watch(UnboundedSender<Vec<Window>>);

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

/// Кто перед человеком, для режима фокуса (ADR 0046): программа, к которой перешли, оживает.
fn front_changed(windows: &[Window]) {
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else { return };
    let app = windows.iter().find(|w| w.active).map_or("", |w| &w.app);
    let _ = std::fs::write(std::path::Path::new(&dir).join("agos-front"), app);
}

/// Новый список после каждой перемены. Композитор не умеет: список не придёт никогда.
pub fn watch() -> UnboundedReceiver<Vec<Window>> {
    let (tx, rx) = unbounded();
    std::thread::spawn(move || {
        let Ok(connection) = Connection::connect_to_env() else { return };
        if DESK.set(Mutex::new(Desk { entries: vec![], seat: None, connection: connection.clone() })).is_err() {
            return;
        }
        let mut queue = connection.new_event_queue();
        connection.display().get_registry(&queue.handle(), ());
        let mut state = Watch(tx);
        while queue.blocking_dispatch(&mut state).is_ok() {}
    });
    rx
}

/// Показывает окно поверх остальных. `false`: такого окна нет.
pub fn show(wanted: impl Fn(&Window) -> bool) -> bool {
    act(wanted, |e, seat| e.handle.activate(seat))
}

pub fn close(wanted: impl Fn(&Window) -> bool) -> bool {
    act(|w| w.app != HOME && wanted(w), |e, _| e.handle.close())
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

/// Показать окно программы из процесса, у которого своего списка окон нет.
pub fn raise(app: &str) -> bool {
    command(app)
}

/// Для клавиш labwc: `agos-shell home` и `agos-shell close`.
pub fn command(name: &str) -> bool {
    let mut lists = watch();
    let until = std::time::Instant::now() + std::time::Duration::from_secs(2);
    let mut done = false;
    while !done && std::time::Instant::now() < until {
        done = match lists.try_recv() {
            Ok(_) if name == "home" => show(|w| w.app == HOME),
            Ok(_) if name != "close" => show(|w| w.app == name),
            // Клавиша закрывает то окно, которое видно. Домашний экран закрыть нельзя.
            Ok(list) => list.iter().any(|w| w.active && (w.app == HOME || close(|o| o.id == w.id))),
            Err(_) => {
                std::thread::sleep(std::time::Duration::from_millis(10));
                false
            }
        };
    }
    done && desk().connection.roundtrip().is_ok()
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
            let window = Window { id: toplevel.id(), app: String::new(), title: String::new(), active: false, full: false };
            desk().entries.push(Entry { window, child: false, handle: toplevel });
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
            }
            handle::Event::Closed => {
                desk.entries.remove(at).handle.destroy();
                let now = visible(&desk);
                front_changed(&now);
                let _ = watch.0.unbounded_send(now);
            }
            handle::Event::Done => {
                let now = visible(&desk);
                front_changed(&now);
                let _ = watch.0.unbounded_send(now);
            }
            _ => {}
        }
    }
}
