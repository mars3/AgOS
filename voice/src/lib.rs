//! Диктовка AgOS (ADR 0014).
//!
//! Два процесса, чтобы у того, кто разбирает звук чужой библиотекой, не было ни микрофона, ни сети:
//! - `agos-voice` в сеансе человека открывает микрофон, пока держат клавишу;
//! - `agos-stt` под своим пользователем и без сети превращает звук в текст.
//!
//! Звук живёт только в памяти. Текст возвращается в строку ввода и сам ничего не запускает.

pub mod idle;
pub mod mic;
pub mod peer;
pub mod session;
pub mod speech;
pub mod wire;

/// Whisper принимает только такой звук: 16 кГц, один канал.
pub const RATE: usize = 16_000;

/// Дольше одна запись не идёт: окно Whisper — 30 секунд.
pub const MAX_SECONDS: usize = 28;

pub const STT_SOCKET: &str = "/run/agos/stt.sock";
pub const MODEL: &str = "/var/agos/models/whisper/ggml-small-q8_0.bin";
