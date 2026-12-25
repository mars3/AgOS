//! ИИ-служба. Слушает экран, спрашивает модель. Без сети и без root, действия только через брокер прав.

use agos_agent::service::Agent;
use agos_agent::{AGENT_SOCKET, LLM_SOCKET, MODELS, SETTINGS, peer};
use std::os::unix::fs::{PermissionsExt, chown};
use std::os::unix::net::UnixListener;
use std::sync::Arc;
use std::{fs, io};

fn main() {
    if let Err(e) = run() {
        eprintln!("agos-agent: {e}");
        std::process::exit(1);
    }
}

fn run() -> io::Result<()> {
    let find = |name: &str| peer::find(name).ok_or_else(|| io::Error::other(format!("нет пользователя {name}")));
    let (user, client) = (find("agos-agent")?, find("agos")?);
    if user.uid == 0 {
        return Err(io::Error::other("служба не работает от root"));
    }
    let _ = fs::remove_file(AGENT_SOCKET);
    let listener = UnixListener::bind(AGENT_SOCKET)?;
    chown(AGENT_SOCKET, Some(user.uid), Some(client.gid))?;
    fs::set_permissions(AGENT_SOCKET, fs::Permissions::from_mode(0o660))?;
    peer::leave_network()?;
    peer::become_user(user)?;
    Arc::new(Agent::new(client.uid, MODELS.into(), LLM_SOCKET.into(), agos_control::BROKER_SOCKET.into(), SETTINGS.into())).serve(&listener);
    Ok(())
}
