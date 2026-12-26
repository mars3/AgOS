//! Просьбы человека: подключить, выбрать модель, отключить.

use crate::magpie::Magpie;
use crate::spent::Ledger;
use crate::store::{Server, Store, free_link, host_of};
use crate::wire::{self as talk, Agent, Ask, Reply};
use crate::{mcp, vendors};
use agos_control::{peer, wire};
use std::io::{self, BufReader};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

pub struct Cloud {
    store: Mutex<Store>,
    /// Менять подключения можно по одному: magpie правит один файл.
    changing: Mutex<()>,
    pub magpie: Magpie,
    pub spent: Ledger,
}

impl Cloud {
    pub fn new(dir: PathBuf, program: PathBuf) -> io::Result<Arc<Cloud>> {
        let store = Store::open(&dir)?;
        let spent = Ledger::open(&dir);
        let cloud = Cloud { store: Mutex::new(store), changing: Mutex::new(()), magpie: Magpie::new(program, dir), spent };
        cloud.sweep()?;
        Ok(Arc::new(cloud))
    }

    fn store(&self) -> MutexGuard<'_, Store> {
        self.store.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn agents(&self) -> Vec<Agent> {
        self.store().agents().to_vec()
    }

    pub fn servers(&self) -> Vec<Server> {
        self.store().servers().iter().filter(|s| !s.tools.is_empty()).cloned().collect()
    }

    fn shown(&self) -> Reply {
        let open = |s: Server| talk::Server { id: s.id, name: s.name, url: s.url, tools: s.tools.into_iter().map(|t| t.name).collect() };
        Reply::Servers(self.servers().into_iter().map(open).collect())
    }

    /// Стирает ключи, которыми никто не пользуется.
    fn sweep(&self) -> io::Result<()> {
        let unused = self.store().unused();
        for link in unused {
            self.magpie.forget(&link)?;
            self.store().forbid(&link)?;
        }
        if self.store().agents().is_empty() {
            self.magpie.stop();
        }
        Ok(())
    }

    fn connect(&self, link: &str, host: &str, url: Option<&str>, key: &str) -> io::Result<Reply> {
        let key = key.trim();
        if key.is_empty() || key.len() > 4096 || !key.chars().all(|c| c.is_ascii_graphic()) {
            return Ok(Reply::Error("Это не похоже на ключ: в нём только латинские буквы, цифры и знаки, без пробелов".into()));
        }
        // Узел открывается до проверки ключа, а при неудаче закрывается вместе с ключом.
        self.store().allow(link, host)?;
        match self.magpie.connect(link, url, key) {
            Ok(Ok(models)) => Ok(Reply::Models { link: link.into(), models }),
            Ok(Err(no)) => self.sweep().map(|()| Reply::Error(no.words().into())),
            Err(e) => self.sweep().and(Err(e)),
        }
    }

    fn answer(&self, ask: Ask) -> io::Result<Reply> {
        if ask == Ask::Agents {
            return Ok(Reply::Agents(self.agents()));
        }
        if ask == Ask::Servers {
            return Ok(self.shown());
        }
        if ask == Ask::Spent {
            return Ok(Reply::Spent(self.spent.sum(self.agents().into_iter().map(|a| a.model))));
        }
        let Ok(_one) = self.changing.try_lock() else { return Ok(Reply::Error("Подождите, прошлое изменение ещё не закончено".into())) };
        match ask {
            Ask::Agents | Ask::Servers | Ask::Spent => {}
            Ask::Connect { vendor, key } => {
                let Some(v) = vendors::find(&vendor) else { return Ok(Reply::Error("Такого сервиса AgOS не знает".into())) };
                // Ключ, введённый заново, заменяет ключ без агентов. Ключ с агентами сначала отключают.
                self.sweep()?;
                if self.store().links().any(|l| l == v.id) {
                    return Ok(Reply::Error("Ключ этого сервиса уже есть. Чтобы сменить его, отключите агентов сервиса".into()));
                }
                return self.connect(v.id, v.host, None, &key);
            }
            Ask::ConnectOther { url, key } => {
                let url = url.trim();
                let Some(host) = host_of(url) else { return Ok(Reply::Error("Нужен адрес вида https://api.example.com/v1".into())) };
                self.sweep()?;
                let link = free_link(&self.store(), &host);
                return self.connect(&link, &host, Some(url), &key);
            }
            Ask::Models { link } => {
                if !self.store().links().any(|l| l == link) {
                    return Ok(Reply::Error("Этот сервис не подключён".into()));
                }
                return Ok(match self.magpie.models(&link)? {
                    Ok(models) => Reply::Models { link, models },
                    Err(no) => Reply::Error(no.words().into()),
                });
            }
            Ask::Add { name, model } => {
                let known = model.split_once('/').is_some_and(|(link, m)| !m.is_empty() && m.len() <= 200 && m.chars().all(|c| c.is_ascii_graphic()) && self.store().links().any(|l| l == link));
                if !known {
                    return Ok(Reply::Error("Сначала подключите сервис этой модели".into()));
                }
                if let Err(why) = self.store().add(&name, &model) {
                    return Ok(Reply::Error(why));
                }
            }
            Ask::Remove { id } => {
                self.store().remove(&id)?;
                self.sweep()?;
            }
            Ask::AddServer { name, url, token } => {
                let added = self.store().add_server(&name, &url, &token);
                let id = match added {
                    Ok(id) => id,
                    Err(why) => return Ok(Reply::Error(why)),
                };
                match mcp::meet(url.trim(), token.trim()) {
                    Ok((modern, tools)) => self.store().met(&id, modern, tools)?,
                    Err(why) => {
                        self.store().remove_server(&id)?;
                        return Ok(Reply::Error(why));
                    }
                }
                return Ok(self.shown());
            }
            Ask::RemoveServer { id } => {
                self.store().remove_server(&id)?;
                return Ok(self.shown());
            }
        }
        Ok(Reply::Agents(self.agents()))
    }

    pub fn serve(self: Arc<Cloud>, listener: &UnixListener, human: u32) {
        for s in listener.incoming().flatten() {
            if peer::uid_of(&s).ok() != Some(human) {
                continue;
            }
            let me = self.clone();
            std::thread::spawn(move || {
                if let Err(e) = me.one(&s) {
                    eprintln!("agos-cloud: {e}");
                }
            });
        }
    }

    fn one(&self, s: &UnixStream) -> io::Result<()> {
        s.set_read_timeout(Some(Duration::from_secs(5)))?;
        s.set_write_timeout(Some(Duration::from_secs(5)))?;
        let ask: Ask = wire::receive(&mut BufReader::new(s))?;
        let reply = self.answer(ask).unwrap_or_else(|e| {
            eprintln!("agos-cloud: {e}");
            Reply::Error("Не получилось. Попробуйте ещё раз".into())
        });
        wire::send(s, &reply)
    }
}
