//! Внешние ИИ: хранит ключи и передаёт вопросы. Без root, magpie внутри пустой сети.
//!
//! Процессов два. `agos-cloud --egress` остаётся в обычной сети и пускает наружу только к узлам
//! из списка. Основной процесс вместе с magpie живёт в сети, где кроме него никого нет, поэтому
//! ни сайт в браузере, ни другая программа не может потратить деньги через шлюз magpie.

use agos_cloud::manage::Cloud;
use agos_cloud::{CHAT_DIR, CHAT_SOCKET, DATA, MANAGE_SOCKET, egress, magpie, peer, store};
use agos_control::start;
use std::fs::{self, File, Permissions};
use std::io::{Error, Result};
use std::net::TcpListener;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::{PermissionsExt, chown};
use std::path::Path;
use std::process::{Command, Stdio};

fn check(rc: libc::c_int) -> Result<()> {
    if rc == 0 { Ok(()) } else { Err(Error::last_os_error()) }
}

fn loopback_up() -> Result<()> {
    let s = std::net::UdpSocket::bind("0.0.0.0:0")?;
    // SAFETY: структура обнулена, имя короче поля, дескриптор жив.
    unsafe {
        let mut r: libc::ifreq = std::mem::zeroed();
        for (to, from) in r.ifr_name.iter_mut().zip(b"lo") {
            *to = *from as _;
        }
        r.ifr_ifru.ifru_flags = (libc::IFF_UP | libc::IFF_RUNNING) as _;
        check(libc::ioctl(s.as_raw_fd(), libc::SIOCSIFFLAGS as _, &r))
    }
}

fn enter(network: &File) -> Result<()> {
    // SAFETY: дескриптор открыт на пространство сети этого же процесса.
    check(unsafe { libc::setns(network.as_raw_fd(), libc::CLONE_NEWNET) })
}

/// Умереть вместе с основным процессом. Ставится после смены пользователя: она это сбрасывает.
fn die_with_parent() {
    // SAFETY: вызов без указателей.
    unsafe { libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) };
}

fn egress() -> Result<()> {
    peer::become_user(start::user("agos-cloud")?)?;
    die_with_parent();
    // SAFETY: родитель передал слушающий сокет вместо ввода, больше его никто не читает.
    let listener = TcpListener::from(unsafe { OwnedFd::from_raw_fd(0) });
    egress::serve(&listener, store::hosts_file(Path::new(DATA)));
    Ok(())
}

fn run() -> Result<()> {
    if std::env::args().nth(1).as_deref() == Some("--egress") {
        return egress();
    }
    let (me, human, agent) = (start::user("agos-cloud")?, start::user("agos")?, start::user("agos-agent")?);
    let broker = start::user("agos-broker")?;
    fs::create_dir_all(DATA)?;
    chown(DATA, Some(me.uid), Some(me.gid))?;
    fs::set_permissions(DATA, Permissions::from_mode(0o700))?;

    let manage = start::listen(MANAGE_SOCKET, me, human)?;
    // Человек задаёт вопросы через agos-agent: там журнал. Прямой дороги нет.
    fs::create_dir_all(CHAT_DIR)?;
    chown(CHAT_DIR, Some(me.uid), Some(agent.gid))?;
    fs::set_permissions(CHAT_DIR, Permissions::from_mode(0o750))?;
    let chat = start::listen(CHAT_SOCKET, me, agent)?;
    let mcp = start::listen(agos_control::MCP_SOCKET, me, broker)?;

    let network = || File::open("/proc/thread-self/ns/net");
    let outside = network()?;
    peer::leave_network()?;
    loopback_up()?;
    let inside = network()?;
    let door = TcpListener::bind(magpie::PROXY)?;
    enter(&outside)?;
    let mut egress = Command::new(std::env::current_exe()?).arg("--egress").stdin(Stdio::from(OwnedFd::from(door))).spawn()?;
    enter(&inside)?;
    drop((outside, inside));
    // Пока ещё root: после смены пользователя этот файл закрыт.
    fs::write("/proc/self/oom_score_adj", "500")?;
    peer::become_user(me)?;
    // SAFETY: вызов без указателей. Файлы с ключами не открыть никому другому.
    unsafe { libc::umask(0o077) };

    std::thread::spawn(move || {
        let _ = egress.wait();
        eprintln!("agos-cloud: выход в сеть закрылся");
        std::process::exit(1);
    });
    let cloud = Cloud::new(DATA.into(), "/usr/libexec/agos/magpie".into())?;
    let me = cloud.clone();
    std::thread::spawn(move || me.serve(&manage, human.uid));
    let me = cloud.clone();
    std::thread::spawn(move || me.serve_mcp(&mcp, broker.uid));
    cloud.serve_chat(&chat, agent.uid);
    Ok(())
}

fn main() {
    start::main("agos-cloud", run);
}
