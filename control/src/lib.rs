//! Службы прав AgOS (веха M4, ADR 0021). Все, кроме `agos-root`, без root и без сети.
//!
//! - `agos-journal` дописывает журнал, записи связаны хешами;
//! - `agos-broker` решает по правилам из `broker/` и ждёт ответа человека;
//! - `agos-tools` выполняет то, что брокер разрешил, и больше никого не слушает;
//! - `agos-root` делает то же с файлами, командами и всей системой (ADR 0038);
//! - `agos-keys` нажимает для инструментов несколько безопасных клавиш (ADR 0026).
//!
//! Кто на другом конце сокета, говорит ядро, а не сообщение.

pub mod alarms;
pub mod clock;
pub mod desk;
pub mod command;
pub mod crash;
pub mod disk;
pub mod doctor;
pub mod journal;
pub mod kernel;
pub mod keys;
pub mod root;
pub mod service;
pub mod sites;
pub mod specs;
pub mod start;
pub mod tools;
pub mod trouble;
pub mod wire;

#[path = "../../voice/src/peer.rs"]
pub mod peer;

/// Список приложений у экрана, инструментов и ИИ один.
#[path = "../../shell/src/apps.rs"]
#[allow(dead_code)]
pub mod apps;

/// Вид экрана (ADR 0065): проверка одна и у службы инструментов, и у экрана.
#[path = "../../shell/src/look.rs"]
pub mod look;

pub const JOURNAL_SOCKET: &str = "/run/agos/journal.sock";
pub const BROKER_SOCKET: &str = "/run/agos/broker.sock";
pub const TRUST_SOCKET: &str = "/run/agos/trust.sock";
pub const TOOLS_SOCKET: &str = "/run/agos/tools.sock";
pub const ROOT_SOCKET: &str = "/run/agos/root.sock";
/// Сюда подключается экран человека (`desk.rs`).
pub const DESK_SOCKET: &str = "/run/agos/desk.sock";
/// Сюда подключается стол агента (ADR 0054), говорит тем же языком.
pub const PILOT_SOCKET: &str = "/run/agos/pilot.sock";
pub const KEYS_SOCKET: &str = "/run/agos/keys.sock";
/// Серверы MCP вызывает `agos-cloud`: сеть и ключи есть только там (ADR 0027).
pub const MCP_SOCKET: &str = "/run/agos/mcp-call.sock";
pub const JOURNAL_DIR: &str = "/var/agos/journal";
