//! ИИ-служба. Слушает экран, спрашивает модель. Без сети и без root, действия только через брокер прав.

use agos_agent::openai::OpenAi;
use agos_agent::outside::Outside;
use agos_agent::service::Agent;
use agos_agent::{AGENT_SOCKET, LLM_SOCKET, MCP_SOCKET, MODELS, OPENAI_SOCKET, OUTSIDE_SOCKET, SETTINGS, mcp, peer};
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
    let (outside, openai, mcp) = {
        use agos_control::start::{listen, user};
        let (me, human) = (user("agos-agent")?, user("agos")?);
        (listen(OUTSIDE_SOCKET, me, human)?, listen(OPENAI_SOCKET, me, human)?, listen(MCP_SOCKET, me, human)?)
    };
    peer::leave_network()?;
    peer::become_user(user)?;
    let mut own = Agent::new(client.uid, MODELS.into(), LLM_SOCKET.into(), agos_control::BROKER_SOCKET.into(), SETTINGS.into());
    own.cloud = Some(agos_cloud::CHAT_SOCKET.into());
    let own = Arc::new(own);
    let agents = Arc::new(Outside { client: client.uid, cloud: agos_cloud::CHAT_SOCKET.into(), broker: agos_control::BROKER_SOCKET.into() });
    let programs = Arc::new(OpenAi { agent: own.clone(), outside: agents.clone() });
    std::thread::spawn(move || agents.serve(&outside));
    std::thread::spawn(move || programs.serve(&openai));
    std::thread::spawn(move || mcp::serve(&mcp, client.uid, agos_control::BROKER_SOCKET.as_ref()));
    own.serve(&listener);
    Ok(())
}
