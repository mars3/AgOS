//! Два входа в композитор: свой и для программ (ADR 0039).
//!
//! Hyprland отдаёт каждому, кто подключился к его сокету, виртуальную мышь и клавиатуру, снимки экрана
//! и слой поверх окон. Программе с такими правами ничего не стоит нажать «Да» за человека. Поэтому
//! настоящий сокет переезжает в закрытый каталог, а на обычном месте `wayland-0` появляется другой,
//! созданный через security-context-v1: композитор пускает оттуда только к окнам, вводу и буферу обмена.
//! Войти в закрытый каталог может только группа `agos-desk`, программы запускает без неё `agos-run`.

use std::io::{Error, Result};
use std::os::fd::{AsFd, OwnedFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, QueueHandle};
use wayland_protocols::wp::security_context::v1::client::wp_security_context_manager_v1::{self as manager, WpSecurityContextManagerV1 as Manager};
use wayland_protocols::wp::security_context::v1::client::wp_security_context_v1::{self as context, WpSecurityContextV1 as Context};

/// Имя, которое видят программы.
const OPEN: &str = "wayland-0";

pub fn runtime() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)
}

/// Закрытый каталог сеанса. Здесь же свои сокеты держит Hyprland. Готовит его root (`agos-session`),
/// иначе хозяин каталога, а им была бы любая программа человека, просто открыл бы его снова.
pub fn private() -> Option<PathBuf> {
    Some(runtime()?.join("hypr"))
}

struct Quiet;

impl Dispatch<WlRegistry, GlobalListContents> for Quiet {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<Manager, ()> for Quiet {
    fn event(_: &mut Self, _: &Manager, _: manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<Context, ()> for Quiet {
    fn event(_: &mut Self, _: &Context, _: context::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

/// Убирает настоящий сокет и открывает программам ограниченный. Пока результат жив, вход открыт.
/// Вызывается до создания потоков: меняет переменные окружения.
pub fn close() -> Result<OwnedFd> {
    let missing = |what| Error::other(format!("нет {what}"));
    let (runtime, private) = (runtime().ok_or_else(|| missing("XDG_RUNTIME_DIR"))?, private().ok_or_else(|| missing("XDG_RUNTIME_DIR"))?);
    let hidden = private.join("wayland");
    let told = std::env::var_os("WAYLAND_DISPLAY").map(|name| runtime.join(name));
    // Соединённый сокет переезд не замечает. После падения экрана он уже на новом месте.
    if let Some(old) = told.filter(|p| *p != hidden && p.exists() && !guarded(&runtime, p)) {
        std::fs::rename(old, &hidden)?;
    }
    // SAFETY: потоков ещё нет.
    unsafe { std::env::set_var("WAYLAND_DISPLAY", &hidden) };
    let door = offer(&runtime.join(OPEN))?;
    std::fs::write(private.join("guarded"), std::fs::metadata(runtime.join(OPEN))?.ino().to_string())?;
    Ok(door)
}

/// На месте `wayland-0` уже наш ограниченный вход, оставшийся от упавшего экрана.
fn guarded(runtime: &Path, at: &Path) -> bool {
    let known = std::fs::read_to_string(runtime.join("hypr/guarded")).unwrap_or_default();
    std::fs::metadata(at).is_ok_and(|m| m.ino().to_string() == known)
}

fn offer(at: &Path) -> Result<OwnedFd> {
    let broken = |e: String| Error::other(format!("ограниченный вход: {e}"));
    let connection = Connection::connect_to_env().map_err(|e| broken(e.to_string()))?;
    let (globals, mut queue) = registry_queue_init::<Quiet>(&connection).map_err(|e| broken(e.to_string()))?;
    let handle = queue.handle();
    let manager: Manager = globals.bind(&handle, 1..=1, ()).map_err(|e| broken(e.to_string()))?;
    let _ = std::fs::remove_file(at);
    let door = UnixListener::bind(at)?;
    // Композитор закроет вход, когда закроется второй конец, то есть вместе с этой программой.
    let (theirs, ours) = std::io::pipe()?;
    let context = manager.create_listener(door.as_fd(), theirs.as_fd(), &handle, ());
    context.set_sandbox_engine("agos".into());
    context.set_app_id("agos-programs".into());
    context.set_instance_id("1".into());
    context.commit();
    queue.roundtrip(&mut Quiet).map_err(|e| broken(e.to_string()))?;
    Ok(ours.into())
}
