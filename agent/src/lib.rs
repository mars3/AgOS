//! ИИ-служба AgOS (ADR 0017), первый кусок `agos-agent` из вехи M8.
//!
//! Два процесса, оба без сети и без root:
//! - `agos-llm` запускает `llama-server` с весами модели, говорит с ним только `agos-agent`;
//! - `agos-agent` принимает вопрос человека и отдаёт ответ текстом.
//!
//! Сама модель ничего не делает. Просьбу о действии `agos-agent` передаёт брокеру прав,
//! тот решает по правилам и спрашивает человека (ADR 0021).

pub mod llm;
pub mod mcp;
pub mod model;
pub mod outside;
pub mod service;
pub mod skills;
pub mod wire;

/// Тот же код, что у диктовки: кто на другом конце сокета и отказ от прав.
#[path = "../../voice/src/peer.rs"]
pub mod peer;

pub const AGENT_SOCKET: &str = "/run/agos/agent.sock";
/// Вопросы внешним агентам (ADR 0027).
pub const OUTSIDE_SOCKET: &str = "/run/agos/outside.sock";
/// AgOS как сервер MCP для программ человека (ADR 0027).
pub const MCP_SOCKET: &str = "/run/agos/mcp.sock";
pub const LLM_DIR: &str = "/run/agos-llm";
pub const LLM_SOCKET: &str = "/run/agos-llm/llm.sock";
pub const MODELS: &str = "/var/agos/models/llm";
