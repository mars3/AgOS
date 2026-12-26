//! Внешние ИИ-агенты AgOS (ADR 0027).
//!
//! `agos-cloud` это единственная служба, где есть ключи внешних ИИ. Внутри работает magpie:
//! он говорит с каждым сервисом на его языке, а наружу к нему ведёт один сокет.
//!
//! - человек подключает и отключает агентов через `MANAGE_SOCKET`, ключ обратно не отдаётся;
//! - `agos-agent` задаёт вопросы через `CHAT_SOCKET`, ключей не видит;
//! - серверы MCP подключает тоже человек, а вызывает их только служба прав (`mcp`);
//! - magpie сидит в пустой сети, выход из неё только к сервисам подключённых агентов (`egress`).

#[cfg(feature = "service")]
pub mod chat;
pub mod egress;
pub mod magpie;
#[cfg(feature = "service")]
pub mod manage;
#[cfg(feature = "service")]
pub mod mcp;
#[cfg(feature = "service")]
pub mod spent;
pub mod store;
pub mod vendors;
pub mod wire;

pub use agos_control::peer;

pub const MANAGE_SOCKET: &str = "/run/agos/cloud.sock";
pub const CHAT_DIR: &str = "/run/agos-cloud";
pub const CHAT_SOCKET: &str = "/run/agos-cloud/chat.sock";
/// На шифрованном разделе, читает только agos-cloud.
pub const DATA: &str = "/var/agos/cloud";
