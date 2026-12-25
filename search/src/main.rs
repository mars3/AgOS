//! Поиск. Просьбы принимает только от agos-tools. Сеть есть, прав и файлов человека нет.

use agos_control::{peer, start};
use agos_search::service::{self, Get};
use agos_search::web::Web;
use agos_search::SEARCH_SOCKET;
use std::io::Error;
use std::sync::Arc;

fn main() {
    // Для проверки: тот же поиск из консоли, без службы.
    if let Some(query) = std::env::args().nth(1) {
        println!("{}", serde_json::to_string_pretty(&service::search(&get(), &query)).unwrap_or_default());
        return;
    }
    start::main("agos-search", || {
        let (me, tools) = (start::user("agos-search")?, start::user("agos-tools")?);
        if me.uid == 0 {
            return Err(Error::other("служба не работает от root"));
        }
        // Группа у сокета audio: в ней agos-tools и диктовка. Кто именно пришёл, сверяет uid.
        // У инструментов группа audio, в ней же и человек. Поэтому сокет их собственный, а не группы.
        let socket = start::listen(SEARCH_SOCKET, tools, me)?;
        peer::become_user(me)?;
        service::serve(&socket, &get(), tools.uid);
        Ok(())
    });
}

fn get() -> Arc<Get> {
    let web = Web::default();
    Arc::new(move |url: &str| web.get(url))
}
