//! Замер для `tests/speed_boot.py`, в образ не входит.
//!
//! `agos-speed open <app_id> <команда…>`: через сколько миллисекунд появилось окно и сколько прочитано с диска.
//! `agos-speed cached <каталог…>`: какие файлы сейчас лежат в памяти, в КиБ.

use std::os::fd::AsRawFd;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};
use wayland_client::protocol::wl_registry;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_handle_v1::{self as handle, ZwlrForeignToplevelHandleV1 as Handle};
use wayland_protocols_wlr::foreign_toplevel::v1::client::zwlr_foreign_toplevel_manager_v1::{self as manager, ZwlrForeignToplevelManagerV1 as Manager};

struct Watch(mpsc::Sender<String>);

impl Dispatch<wl_registry::WlRegistry, ()> for Watch {
    fn event(_: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, q: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = e
            && interface == Manager::interface().name
        {
            r.bind::<Manager, _, _>(name, version.min(3), q, ());
        }
    }
}

impl Dispatch<Manager, ()> for Watch {
    fn event(_: &mut Self, _: &Manager, _: manager::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
    event_created_child!(Watch, Manager, [manager::EVT_TOPLEVEL_OPCODE => (Handle, ())]);
}

impl Dispatch<Handle, ()> for Watch {
    fn event(w: &mut Self, _: &Handle, e: handle::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let handle::Event::AppId { app_id } = e {
            let _ = w.0.send(app_id);
        }
    }
}

/// Число из /sys/block/sda/stat: 2 — прочитано секторов, 4 — записей, 15 — сбросов кэша диска.
fn disk(field: usize) -> f64 {
    let text = std::fs::read_to_string("/sys/block/sda/stat").unwrap_or_default();
    text.split_whitespace().nth(field).and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

fn read_mib() -> f64 {
    disk(2) / 2048.0
}

fn open(app: &str, command: &[String]) {
    let (tx, rx) = mpsc::channel();
    let connection = Connection::connect_to_env().expect("нет экрана");
    let mut queue = connection.new_event_queue();
    connection.display().get_registry(&queue.handle(), ());
    let mut watch = Watch(tx);
    for _ in 0..3 {
        queue.roundtrip(&mut watch).expect("композитор не отвечает");
    }
    std::thread::spawn(move || while queue.blocking_dispatch(&mut watch).is_ok() {});
    // Окна, которые были открыты раньше.
    while let Ok(old) = rx.try_recv() {
        assert_ne!(old, app, "окно уже открыто");
    }
    let (before, writes, began) = (read_mib(), disk(4) + disk(15), Instant::now());
    Command::new(&command[0]).args(&command[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().expect("не запускается");
    let until = began + Duration::from_secs(120);
    loop {
        match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
            Ok(id) if id == app => break,
            Ok(_) => {}
            Err(_) => return println!("SPEED {app} окна нет 120 с"),
        }
    }
    let (ms, window, writes) = (began.elapsed().as_millis(), read_mib() - before, disk(4) + disk(15) - writes);
    // Окно часто пустое: читает ли программа с диска дальше.
    let (mut last, mut quiet, mut settled) = (read_mib(), Instant::now(), began.elapsed().as_millis());
    while quiet.elapsed() < Duration::from_secs(2) && began.elapsed() < Duration::from_secs(90) {
        std::thread::sleep(Duration::from_millis(100));
        let now = read_mib();
        if now - last > 0.2 {
            (last, quiet, settled) = (now, Instant::now(), began.elapsed().as_millis());
        }
    }
    println!("SPEED {app} окно {ms} мс, до окна {window:.0} МиБ и {writes} записей, чтение закончилось {settled} мс, всего {:.0} МиБ", read_mib() - before);
}

fn cached(dir: &Path, found: &mut Vec<(usize, String)>) {
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            cached(&entry.path(), found);
            continue;
        }
        if !kind.is_file() {
            continue;
        }
        let Ok(file) = std::fs::File::open(entry.path()) else { continue };
        let size = file.metadata().map_or(0, |m| m.len() as usize);
        if size == 0 {
            continue;
        }
        let mut pages = vec![0u8; size.div_ceil(4096)];
        // SAFETY: отображение только для чтения, mincore пишет по байту на страницу.
        let n = unsafe {
            let at = libc::mmap(std::ptr::null_mut(), size, libc::PROT_READ, libc::MAP_SHARED, file.as_raw_fd(), 0);
            if at == libc::MAP_FAILED {
                continue;
            }
            libc::mincore(at, size, pages.as_mut_ptr().cast());
            libc::munmap(at, size);
            pages.iter().filter(|p| **p & 1 == 1).count()
        };
        if n > 0 {
            found.push((n * 4, entry.path().display().to_string()));
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.split_first() {
        Some((word, [app, command @ ..])) if word == "open" && !command.is_empty() => open(app, command),
        Some((word, dirs)) if word == "cached" => {
            let mut found = vec![];
            dirs.iter().for_each(|d| cached(Path::new(d), &mut found));
            found.sort_by(|a, b| b.cmp(a));
            println!("CACHED всего {} МиБ, файлов {}", found.iter().map(|f| f.0).sum::<usize>() / 1024, found.len());
            found.iter().take(45).for_each(|(k, p)| println!("{k} {p}"));
        }
        _ => eprintln!("agos-speed: open <app_id> <команда…> | cached <каталог…>"),
    }
}
