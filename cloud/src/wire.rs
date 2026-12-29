//! Разговор программы «Агенты» со службой: строка JSON в каждую сторону.
//! Файл общий с экраном, поэтому зависит только от serde.

use serde::{Deserialize, Serialize};

/// Имя агента видно на экране подтверждения, поэтому короткое.
pub const MAX_NAME: usize = 30;
/// Столько агентов помещается на экран, и столько вопросов уходит разом.
pub const MAX_AGENTS: usize = 12;
/// Описания всех инструментов уходят агенту с каждым вопросом.
pub const MAX_SERVERS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Agent {
    pub id: String,
    pub name: String,
    /// Как его знает magpie: `сервис/модель`.
    pub model: String,
}

impl Agent {
    /// Подключение, то есть один ключ. У одного ключа бывает несколько агентов.
    pub fn link(&self) -> &str {
        self.model.split_once('/').map_or(&self.model, |(link, _)| link)
    }

    pub fn model_name(&self) -> &str {
        self.model.split_once('/').map_or(&self.model, |(_, name)| name)
    }
}

/// Чужой сервер MCP. Токен обратно не отдаётся.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub url: String,
    pub tools: Vec<String>,
}

/// Сколько слов прошло через модель. Считается в токенах, как в счёте сервиса.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Spent {
    /// Как в [`Agent::model`].
    pub model: String,
    pub today: u64,
    /// Сегодня и шесть дней до него.
    pub week: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Ask {
    Agents,
    Spent,
    /// Новый ключ. Ответ: какие модели он открывает.
    Connect { vendor: String, key: String },
    /// Сервис, которого нет в списке, с адресом вида OpenAI.
    ConnectOther { url: String, key: String },
    /// Модели ключа, который уже есть.
    Models { link: String },
    Add { name: String, model: String },
    Remove { id: String },
    Servers,
    /// Пустой токен: сервер открыт всем.
    AddServer { name: String, url: String, token: String },
    RemoveServer { id: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Agents(Vec<Agent>),
    Models { link: String, models: Vec<String> },
    Servers(Vec<Server>),
    Spent(Vec<Spent>),
    /// Объяснение для человека.
    Error(String),
}
