//! ИИ-служба AgOS (ADR 0017), первый кусок `agos-agent` из вехи M8.
//!
//! Два процесса, оба без сети и без root:
//! - `agos-llm` запускает `llama-server` с весами модели, говорит с ним только `agos-agent`;
//! - `agos-agent` принимает вопрос человека и отдаёт ответ текстом.
//!
//! Третий, `agos-models`, скачивает модель сильнее встроенной, если человек её выбрал (ADR 0032).
//! Только у него есть сеть, а вопросов и ответов он не видит.
//!
//! Сама модель ничего не делает. Просьбу о действии `agos-agent` передаёт брокеру прав,
//! тот решает по правилам и спрашивает человека (ADR 0021). Ищет в интернете отдельная
//! служба `agos-search`, просьба к ней идёт той же дорогой (ADR 0025).

pub mod aside;
pub mod calc;
pub mod faults;
pub mod commands;
pub mod instant;
pub mod gpu;
pub mod harness;
pub mod learn;
pub mod lessons;
pub mod llm;
pub mod local;
pub mod mcp;
pub mod memory;
pub mod model;
pub mod openai;
pub mod search;
pub mod outside;
pub mod reading;
pub mod router;
pub mod rules;
pub mod service;
pub mod settings;
pub mod skills;
pub mod teach;
pub mod verify;
pub mod tier;
pub mod wire;

/// Тот же код, что у диктовки: кто на другом конце сокета и отказ от прав.
#[path = "../../voice/src/peer.rs"]
pub mod peer;

pub const AGENT_SOCKET: &str = "/run/agos/agent.sock";
/// Вопросы внешним агентам (ADR 0027).
pub const OUTSIDE_SOCKET: &str = "/run/agos/outside.sock";
/// ИИ для программ человека в формате OpenAI (ADR 0028).
pub const OPENAI_SOCKET: &str = "/run/agos/openai.sock";
/// AgOS как сервер MCP для программ человека (ADR 0027).
pub const MCP_SOCKET: &str = "/run/agos/mcp.sock";
pub const LLM_DIR: &str = "/run/agos-llm";
pub const LLM_SOCKET: &str = "/run/agos-llm/llm.sock";
/// Модель другого своего устройства: сокет есть, пока оно отвечает (ADR 0060).
pub const BORROWED_SOCKET: &str = "/run/agos-link/llm.sock";
pub const SETTINGS: &str = "/var/agos/ai/settings";
pub const MODELS: &str = "/var/agos/models/llm";
