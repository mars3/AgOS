//! Одна просьба: найти, прочитать первые страницы, вернуть выдержки.

use crate::engine::{self, Hit};
use crate::page;
use crate::web::Fail;
use agos_control::{peer, wire};
use serde::{Deserialize, Serialize};
use std::io::{BufReader, Result};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::Arc;
use std::sync::mpsc::channel;
use std::time::{Duration, Instant};

/// Длиннее в поиск не уходит: в длинный вопрос человек мог вставить чужой или личный текст.
pub const MAX_QUERY: usize = 200;
/// Служба прав ждёт инструмент 20 секунд.
const TIME: Duration = Duration::from_secs(16);
/// Столько страниц открываем и отдаём. Модель прочтёт первые, остальные ждут повторного вопроса (ADR 0044).
const OPEN: usize = 8;
/// Когда открылось столько, отставших ждём ещё секунду.
const ENOUGH: usize = 4;

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ask {
    pub query: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub title: String,
    pub url: String,
    pub text: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reply {
    Found(Vec<Source>),
    Error(String),
}

/// Чем скачивать. В проверках вместо интернета подставные страницы.
pub type Get = dyn Fn(&str) -> std::result::Result<String, Fail> + Send + Sync;

pub fn search(get: &Arc<Get>, query: &str) -> Reply {
    let until = Instant::now() + TIME;
    let query = page::clean(query);
    if query.is_empty() || query.chars().count() > MAX_QUERY {
        return Reply::Error("Вопрос для поиска должен быть короче 200 знаков".into());
    }
    let (hits, offline) = hits(get, &query);
    if hits.is_empty() {
        return Reply::Error(if offline { "Нет подключения к интернету" } else { "Поиск ничего не нашёл" }.into());
    }
    Reply::Found(read(get, hits, &page::stems(&query), until))
}

fn hits(get: &Arc<Get>, query: &str) -> (Vec<Hit>, bool) {
    type Read = fn(&str) -> Option<Vec<Hit>>;
    let engines: [(&str, String, Read); 2] =
        [("DuckDuckGo", engine::duckduckgo(query), engine::read_duckduckgo), ("Википедия", engine::wikipedia(query), engine::read_wikipedia)];
    let mut offline = true;
    for (name, url, read) in engines {
        // Слов человека в журнале службы нет, только причина.
        match get(&url).map(|body| read(&body)) {
            Ok(Some(hits)) if !hits.is_empty() => return (hits, false),
            Ok(Some(_)) => offline = false,
            Ok(None) => {
                offline = false;
                eprintln!("agos-search: {name}: вместо результатов другая страница");
            }
            Err(e) => {
                offline &= e == Fail::Offline;
                eprintln!("agos-search: {name}: {e:?}");
            }
        }
    }
    (vec![], offline)
}

/// Открывает первые страницы разом и ждёт, пока есть время. Не открылась: остаётся описание из поиска.
fn read(get: &Arc<Get>, hits: Vec<Hit>, stems: &[String], until: Instant) -> Vec<Source> {
    let (tx, rx) = channel();
    let mut waiting = 0;
    for (i, hit) in hits.iter().take(OPEN).enumerate() {
        let (tx, get, url, stems) = (tx.clone(), get.clone(), hit.url.clone(), stems.to_vec());
        waiting += 1;
        std::thread::spawn(move || {
            let found = get(&url).ok().and_then(|html| page::excerpt(&page::text(&html), &stems));
            let _ = tx.send((i, found));
        });
    }
    let mut texts = vec![None; hits.len()];
    let mut until = until;
    while waiting > 0 {
        let Ok((i, found)) = rx.recv_timeout(until.saturating_duration_since(Instant::now())) else { break };
        texts[i] = found;
        waiting -= 1;
        if texts.iter().flatten().count() == ENOUGH {
            until = until.min(Instant::now() + Duration::from_secs(1));
        }
    }
    let mut all: Vec<(bool, Source)> = hits
        .into_iter()
        .zip(texts)
        .filter_map(|(h, found)| {
            let read = found.is_some();
            let text = match found {
                Some(t) if h.text.is_empty() => t,
                Some(t) => format!("{}\n{t}", page::cut(&h.text, 200)),
                None => h.text,
            };
            (!text.is_empty()).then_some((read, Source { title: h.title, url: h.url, text }))
        })
        .collect();
    // Прочитанные страницы вперёд, внутри порядок поиска.
    all.sort_by_key(|(read, _)| !read);
    all.into_iter().take(OPEN).map(|(_, s)| s).collect()
}

pub fn serve(listener: &UnixListener, get: &Arc<Get>, client: u32) {
    for s in listener.incoming().flatten() {
        if peer::uid_of(&s).ok() == Some(client)
            && let Err(e) = answer(&s, get)
        {
            eprintln!("agos-search: {e}");
        }
    }
}

fn answer(s: &UnixStream, get: &Arc<Get>) -> Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(5)))?;
    let ask: Ask = wire::receive(&mut BufReader::new(s))?;
    wire::send(s, &search(get, &ask.query))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const RESULTS: &str = r#"<a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fone.kz%2F">Закрытая</a><a class="result__snippet">Описание курса</a>
        <a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Ftwo.kz%2F">Открытая</a>"#;

    fn web(answer: fn(&str) -> std::result::Result<String, Fail>) -> (Arc<Get>, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(vec![]));
        let log = seen.clone();
        (Arc::new(move |url: &str| { log.lock().unwrap().push(url.to_string()); answer(url) }), seen)
    }

    #[test]
    fn pages_that_opened_come_first() {
        let (get, _) = web(|url| match url {
            "https://one.kz/" => Err(Fail::Refused(403)),
            "https://two.kz/" => Ok("<p>Курс доллара 512,4</p>".into()),
            _ => Ok(RESULTS.into()),
        });
        let Reply::Found(s) = search(&get, "курс доллара") else { panic!() };
        assert_eq!(s.iter().map(|s| (s.title.as_str(), s.text.as_str())).collect::<Vec<_>>(), [("Открытая", "Курс доллара 512,4"), ("Закрытая", "Описание курса")]);
    }

    #[test]
    fn wikipedia_when_the_engine_refuses() {
        let (get, seen) = web(|url| {
            if url.contains("duckduckgo") { return Err(Fail::Refused(202)) }
            if url.contains("api.php") { return Ok(r#"{"query":{"pages":[{"title":"Астана","index":1,"extract":"Столица","fullurl":"https://ru.wikipedia.org/wiki/x"}]}}"#.into()) }
            Err(Fail::Offline)
        });
        let Reply::Found(s) = search(&get, "Астана") else { panic!() };
        assert_eq!(s[0].text, "Столица");
        assert_eq!(seen.lock().unwrap().len(), 3);
    }

    #[test]
    fn says_why_nothing_was_found() {
        let error = |f| match search(&web(f).0, "курс") { Reply::Error(e) => e, r => panic!("{r:?}") };
        assert_eq!(error(|_| Err(Fail::Offline)), "Нет подключения к интернету");
        assert_eq!(error(|_| Err(Fail::Refused(500))), "Поиск ничего не нашёл");
        let (get, seen) = web(|_| Err(Fail::Offline));
        assert!(matches!(search(&get, &"я".repeat(201)), Reply::Error(_)));
        assert!(matches!(search(&get, " \n"), Reply::Error(_)));
        assert!(seen.lock().unwrap().is_empty(), "длинный текст не уходит в интернет");
    }
}
