//! Озвучка AgOS (ADR 0033).
//!
//! `agos-tts` под своим пользователем и без сети превращает текст в звук. Динамиков у неё нет:
//! звук играет сеанс человека (`shell/src/say.rs`). Отдельная программа под GPL-3.0-or-later, как Piper.

pub mod numbers;
#[path = "../../voice/src/peer.rs"]
pub mod peer;
pub mod serve;
pub mod text;

pub const SOCKET: &str = "/run/agos/tts.sock";
pub const MODEL: &str = "/usr/share/agos/voice/ru.onnx";
pub const ESPEAK: &str = "/usr/share/agos/voice/espeak-ng-data";
