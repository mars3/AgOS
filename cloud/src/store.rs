//! Список агентов. Ключей в нём нет, их хранит magpie в соседней папке.

use crate::wire::{Agent, MAX_AGENTS, MAX_NAME, MAX_SERVERS};
use crate::vendors;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::{fs, io::ErrorKind};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub about: String,
    pub schema: serde_json::Value,
}

/// Чужой сервер MCP вместе с токеном. Из службы токен уходит только на сам сервер.
#[derive(Clone, Serialize, Deserialize)]
pub struct Server {
    pub id: String,
    pub name: String,
    pub url: String,
    pub token: String,
    /// Протокол 2026-07-28 и новее, без сеанса.
    pub modern: bool,
    /// Пусто, пока сервер не ответил в первый раз.
    pub tools: Vec<Tool>,
}

#[derive(Default, Clone, Serialize, Deserialize)]
struct Data {
    agents: Vec<Agent>,
    /// Подключение и узел, к которому ему можно.
    hosts: BTreeMap<String, String>,
    #[serde(default)]
    servers: Vec<Server>,
}

pub struct Store {
    dir: PathBuf,
    data: Data,
}

/// Пишет рядом и переименовывает: после сбоя питания остаётся старый или новый файл, не половина.
fn replace(path: &Path, text: &str) -> io::Result<()> {
    let new = path.with_extension("new");
    let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&new)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    fs::rename(new, path)
}

/// Управляющие и невидимые знаки в имени могли бы исказить вопрос на экране подтверждения.
fn plain(c: char) -> bool {
    !c.is_control() && !matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}')
}

impl Store {
    pub fn open(dir: &Path) -> io::Result<Store> {
        let mut data: Data = match fs::read_to_string(dir.join("agents.json")) {
            Ok(text) => serde_json::from_str(&text)?,
            Err(e) if e.kind() == ErrorKind::NotFound => Data::default(),
            Err(e) => return Err(e),
        };
        // Питание пропало посреди знакомства.
        data.servers.retain(|s| !s.tools.is_empty());
        let s = Store { dir: dir.into(), data };
        s.write_hosts()?;
        Ok(s)
    }

    fn save(&self) -> io::Result<()> {
        replace(&self.dir.join("agents.json"), &serde_json::to_string_pretty(&self.data)?)?;
        self.write_hosts()
    }

    fn write_hosts(&self) -> io::Result<()> {
        let servers = self.data.servers.iter().filter_map(|s| host_of(&s.url));
        let hosts: BTreeSet<_> = self.data.hosts.values().cloned().chain(servers).collect();
        replace(&hosts_file(&self.dir), &hosts.into_iter().collect::<Vec<_>>().join("\n"))
    }

    pub fn agents(&self) -> &[Agent] {
        &self.data.agents
    }

    pub fn links(&self) -> impl Iterator<Item = &str> {
        self.data.hosts.keys().map(String::as_str)
    }

    /// Подключения, которыми никто не пользуется: ключ ввели, а модель не выбрали.
    pub fn unused(&self) -> Vec<String> {
        self.links().filter(|l| !self.data.agents.iter().any(|a| a.link() == *l)).map(Into::into).collect()
    }

    pub fn allow(&mut self, link: &str, host: &str) -> io::Result<()> {
        self.data.hosts.insert(link.into(), host.into());
        self.save()
    }

    pub fn forbid(&mut self, link: &str) -> io::Result<()> {
        self.data.hosts.remove(link);
        self.data.agents.retain(|a| a.link() != link);
        self.save()
    }

    pub fn add(&mut self, name: &str, model: &str) -> Result<(), String> {
        let name = name.trim();
        if name.is_empty() || name.chars().count() > MAX_NAME || !name.chars().all(plain) {
            return Err(format!("Имя агента: от 1 до {MAX_NAME} знаков"));
        }
        if self.data.agents.iter().any(|a| a.name.to_lowercase() == name.to_lowercase()) {
            return Err("Агент с таким именем уже есть".into());
        }
        if self.data.agents.len() >= MAX_AGENTS {
            return Err(format!("Больше {MAX_AGENTS} агентов подключить нельзя"));
        }
        let number = 1 + self.data.agents.iter().filter_map(|a| a.id.parse::<u32>().ok()).max().unwrap_or(0);
        self.data.agents.push(Agent { id: number.to_string(), name: name.into(), model: model.into() });
        self.save().map_err(|e| {
            self.data.agents.pop();
            format!("Не записалось: {e}")
        })
    }

    pub fn remove(&mut self, id: &str) -> io::Result<()> {
        self.data.agents.retain(|a| a.id != id);
        self.save()
    }

    pub fn servers(&self) -> &[Server] {
        &self.data.servers
    }

    /// Узел открывается сразу, а инструменты придут после знакомства. Возвращает имя для журнала.
    pub fn add_server(&mut self, name: &str, url: &str, token: &str) -> Result<String, String> {
        let (name, url, token) = (name.trim(), url.trim(), token.trim());
        let host = host_of(url).filter(|_| url.len() <= 1000).ok_or("Нужен адрес вида https://mcp.example.com/mcp")?;
        if name.is_empty() || name.chars().count() > MAX_NAME || !name.chars().all(plain) {
            return Err(format!("Имя сервера: от 1 до {MAX_NAME} знаков"));
        }
        if token.len() > 4096 || !token.chars().all(|c| c.is_ascii_graphic()) {
            return Err("Это не похоже на токен: в нём только латинские буквы, цифры и знаки, без пробелов".into());
        }
        if self.data.servers.iter().any(|s| s.url == url || s.name.to_lowercase() == name.to_lowercase()) {
            return Err("Сервер с таким адресом или именем уже есть".into());
        }
        if self.data.servers.len() >= MAX_SERVERS {
            return Err(format!("Больше {MAX_SERVERS} серверов подключить нельзя"));
        }
        let taken = |n: &str| self.data.servers.iter().any(|s| s.id == n);
        let id = (1..).map(|i| if i == 1 { host.clone() } else { format!("{host}-{i}") }).find(|n| !taken(n)).expect("чисел хватит");
        self.data.servers.push(Server { id: id.clone(), name: name.into(), url: url.into(), token: token.into(), modern: false, tools: vec![] });
        self.save().map_err(|e| {
            self.data.servers.pop();
            format!("Не записалось: {e}")
        })?;
        Ok(id)
    }

    pub fn met(&mut self, id: &str, modern: bool, tools: Vec<Tool>) -> io::Result<()> {
        if let Some(s) = self.data.servers.iter_mut().find(|s| s.id == id) {
            (s.modern, s.tools) = (modern, tools);
        }
        self.save()
    }

    pub fn remove_server(&mut self, id: &str) -> io::Result<()> {
        self.data.servers.retain(|s| s.id != id);
        self.save()
    }
}

pub fn hosts_file(dir: &Path) -> PathBuf {
    dir.join("hosts")
}

/// Узел из адреса сервиса, которого нет в списке. Только https и обычный порт: другое `egress` не пустит.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.strip_prefix("https://")?;
    let host = rest.split('/').next()?.strip_suffix(":443").unwrap_or(rest.split('/').next()?);
    let good = host.contains('.')
        && host.len() <= 253
        && host.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'))
        && !host.split('.').next_back()?.chars().all(|c| c.is_ascii_digit());
    (good && url.chars().all(|c| c.is_ascii_graphic())).then(|| host.to_ascii_lowercase())
}

/// Имя подключения, которое поймёт magpie и которое не занято.
pub fn free_link(store: &Store, host: &str) -> String {
    let base: String = host.chars().map(|c| if c == '.' { '-' } else { c }).collect();
    let taken = |n: &str| store.links().any(|l| l == n) || vendors::find(n).is_some();
    (1..).map(|i| if i == 1 { base.clone() } else { format!("{base}-{i}") }).find(|n| !taken(n)).expect("чисел хватит")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn store(name: &str) -> (PathBuf, Store) {
        let dir = std::env::temp_dir().join(format!("agos-cloud-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let s = Store::open(&dir).unwrap();
        (dir, s)
    }

    #[test]
    fn several_agents_survive_restart() {
        let (dir, mut s) = store("many");
        s.allow("openai", "api.openai.com").unwrap();
        s.allow("openrouter", "openrouter.ai").unwrap();
        s.add("ChatGPT", "openai/gpt").unwrap();
        s.add("Лама", "openrouter/meta/llama").unwrap();
        s.add("Квен", "openrouter/qwen/big").unwrap();
        assert!(s.add("chatgpt", "openai/gpt").is_err(), "два агента с одним именем не различить");
        assert_eq!(fs::read_to_string(hosts_file(&dir)).unwrap(), "api.openai.com\nopenrouter.ai");
        let mut s = Store::open(&dir).unwrap();
        assert_eq!(s.agents().iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["1", "2", "3"]);
        assert_eq!((s.agents()[1].link(), s.agents()[1].model_name()), ("openrouter", "meta/llama"));
        s.remove("2").unwrap();
        assert!(s.unused().is_empty(), "ключ ещё нужен третьему");
        s.remove("3").unwrap();
        assert_eq!(s.unused(), ["openrouter"]);
        s.forbid("openrouter").unwrap();
        assert_eq!(fs::read_to_string(hosts_file(&dir)).unwrap(), "api.openai.com");
    }

    #[test]
    fn mcp_server_opens_its_host_only_while_connected() {
        let (dir, mut s) = store("mcp");
        let hosts = || fs::read_to_string(hosts_file(&dir)).unwrap();
        assert!(s.add_server("С", "http://mcp.example.com/", "").is_err() && s.add_server("С", "https://mcp.example.com/", "два слова").is_err());
        let id = s.add_server("Поиск", "https://mcp.example.com/mcp", "t0k").unwrap();
        assert_eq!((id.as_str(), hosts().as_str()), ("mcp.example.com", "mcp.example.com"));
        assert!(s.add_server("поиск", "https://other.example.com/mcp", "").is_err());
        assert_eq!(s.add_server("Второй", "https://mcp.example.com/two", "").unwrap(), "mcp.example.com-2");
        s.met(&id, true, vec![Tool { name: "find".into(), about: String::new(), schema: serde_json::json!({}) }]).unwrap();
        // Второй сервер так и не ответил: после перезапуска его нет.
        let mut s = Store::open(&dir).unwrap();
        assert_eq!(s.servers().iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["mcp.example.com"]);
        s.remove_server(&id).unwrap();
        assert_eq!(hosts(), "");
    }

    #[test]
    fn names_cannot_trick_the_eye() {
        let (_dir, mut s) = store("names");
        for bad in ["", "  ", "а\u{202e}б", "две\nстроки", &"я".repeat(MAX_NAME + 1)] {
            assert!(s.add(bad, "a/b").is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_ordinary_https_addresses() {
        assert_eq!(host_of("https://API.Example.com/v1").as_deref(), Some("api.example.com"));
        assert_eq!(host_of("https://example.com:443/v1").as_deref(), Some("example.com"));
        for bad in ["http://example.com", "https://localhost/v1", "https://127.0.0.1/v1", "https://a@example.com/", "https://example.com:8443/", "https://[::1]/", "https://example.com/ x"] {
            assert_eq!(host_of(bad), None, "{bad}");
        }
        let (_dir, mut s) = store("free");
        s.allow("example-com", "example.com").unwrap();
        assert_eq!(free_link(&s, "example.com"), "example-com-2");
    }
}
