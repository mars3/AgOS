//! ИИ-служба AgOS (ADR 0017), первый кусок `agos-agent` из вехи M8.
//!
//! Два процесса, оба без сети и без root:
//! - `agos-llm` запускает `llama-server` с весами модели, говорит с ним только `agos-agent`;
//! - `agos-agent` принимает вопрос человека и отдаёт ответ текстом.
//!
//! Инструментов у модели нет. Они появятся только через брокер прав.

pub mod llm;
pub mod model;
pub mod service;
pub mod wire;

/// Тот же код, что у диктовки: кто на другом конце сокета и отказ от прав.
#[path = "../../voice/src/peer.rs"]
pub mod peer;

pub const AGENT_SOCKET: &str = "/run/agos/agent.sock";
pub const LLM_DIR: &str = "/run/agos-llm";
pub const LLM_SOCKET: &str = "/run/agos-llm/llm.sock";
pub const MODELS: &str = "/var/agos/models/llm";
