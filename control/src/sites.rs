//! Сайты, которые человек называет словами, и как на них искать (ADR 0026).
//!
//! Один список у быстрых команд и у инструментов. Адреса постоянные: ни модель, ни страница
//! сюда ничего не добавляют, поэтому слова человека уходят только туда, где он просил искать.

use crate::apps::{plain, same};

pub struct Site {
    /// Как сайт называют. Падежи сравнивает `same`.
    names: &'static [&'static str],
    pub host: &'static str,
    /// Начало адреса поиска, дальше идут слова. Пусто: искать по сайту умеет только Google.
    search: &'static str,
}

const fn s(names: &'static [&'static str], host: &'static str, search: &'static str) -> Site {
    Site { names, host, search }
}

#[rustfmt::skip]
pub const SITES: &[Site] = &[
    s(&["гугл", "google"], "www.google.com", "https://www.google.com/search?q="),
    s(&["ютуб", "ютюб", "ютьюб", "youtube", "you tube"], "youtube.com", "https://www.youtube.com/results?search_query="),
    s(&["ютуб музыка", "youtube music"], "music.youtube.com", "https://music.youtube.com/search?q="),
    s(&["яндекс", "yandex"], "ya.ru", "https://ya.ru/search/?text="),
    s(&["википедия", "википедию", "wikipedia"], "ru.wikipedia.org", "https://ru.wikipedia.org/w/index.php?search="),
    s(&["гитхаб", "github"], "github.com", "https://github.com/search?q="),
    s(&["ватсап", "вацап", "whatsapp"], "web.whatsapp.com", ""),
    s(&["телеграм", "телеграмм", "telegram"], "web.telegram.org", ""),
    s(&["почту gmail", "gmail", "джимейл", "гугл почта", "гугл почту"], "mail.google.com", "https://mail.google.com/mail/u/0/#search/"),
    s(&["карты", "карту", "карта", "гугл карты", "google maps"], "www.google.com/maps", "https://www.google.com/maps/search/"),
    s(&["2гис", "2 гис", "дубльгис", "дубль гис", "2gis"], "2gis.kz", "https://2gis.kz/search/"),
    s(&["гугл переводчик", "google translate"], "translate.google.com", ""),
    s(&["гугл диск", "google drive"], "drive.google.com", ""),
    s(&["гугл документы", "google docs"], "docs.google.com", ""),
    s(&["гугл календарь", "google calendar"], "calendar.google.com", ""),
    s(&["инстаграм", "инстаграмм", "instagram"], "www.instagram.com", ""),
    s(&["фейсбук", "facebook"], "www.facebook.com", "https://www.facebook.com/search/top?q="),
    s(&["тикток", "тик ток", "tiktok"], "www.tiktok.com", "https://www.tiktok.com/search?q="),
    s(&["твиттер", "twitter"], "x.com", "https://x.com/search?q="),
    s(&["вк", "вконтакте", "vk"], "vk.com", ""),
    s(&["одноклассники"], "ok.ru", ""),
    s(&["реддит", "reddit"], "www.reddit.com", "https://www.reddit.com/search/?q="),
    s(&["линкедин", "linkedin"], "www.linkedin.com", ""),
    s(&["пинтерест", "pinterest"], "www.pinterest.com", "https://www.pinterest.com/search/pins/?q="),
    s(&["твич", "twitch"], "www.twitch.tv", "https://www.twitch.tv/search?term="),
    s(&["спотифай", "spotify"], "open.spotify.com", "https://open.spotify.com/search/"),
    s(&["нетфликс", "netflix"], "www.netflix.com", ""),
    s(&["кинопоиск"], "www.kinopoisk.ru", ""),
    s(&["чатгпт", "чат гпт", "chatgpt", "chat gpt"], "chatgpt.com", ""),
    s(&["каспи", "kaspi"], "kaspi.kz", "https://kaspi.kz/shop/search/?text="),
    s(&["егов", "egov", "электронное правительство"], "egov.kz", ""),
    s(&["крыша", "krisha"], "krisha.kz", ""),
    s(&["колеса", "kolesa"], "kolesa.kz", ""),
    s(&["олх", "олх кз", "olx"], "www.olx.kz", ""),
    s(&["тенгри", "тенгриньюс", "tengrinews"], "tengrinews.kz", ""),
    s(&["вайлдберриз", "вайлдберис", "wildberries"], "www.wildberries.kz", "https://www.wildberries.kz/catalog/0/search.aspx?search="),
    s(&["озон", "ozon"], "ozon.kz", "https://ozon.kz/search/?text="),
    s(&["алиэкспресс", "aliexpress"], "aliexpress.com", ""),
    s(&["амазон", "amazon"], "www.amazon.com", "https://www.amazon.com/s?k="),
    s(&["хабр", "habr"], "habr.com", "https://habr.com/ru/search/?q="),
];

/// Сайт, который человек назвал: все слова названия по порядку, ни одного лишнего.
pub fn named(said: &str) -> Option<&'static Site> {
    let said = plain(said);
    let fits = |name: &str, like: fn(&str, &str) -> bool| {
        let name = plain(name);
        name.len() == said.len() && name.iter().zip(&said).all(|(a, b)| like(a, b))
    };
    let find = |like| SITES.iter().find(|s| s.names.iter().any(|n| fits(n, like)));
    find(|a, b| a == b).or_else(|| find(same))
}

/// Сайт из списка по имени открытой страницы.
fn open(host: &str) -> Option<&'static Site> {
    let bare = |h: &str| h.strip_prefix("www.").or_else(|| h.strip_prefix("m.")).unwrap_or(h).to_string();
    SITES.iter().find(|s| bare(s.host) == bare(host)).or_else(|| match bare(host).as_str() {
        "yandex.ru" | "yandex.kz" => named("яндекс"),
        h if h.ends_with(".wikipedia.org") => named("википедия"),
        h if h.starts_with("google.") => named("гугл"),
        _ => None,
    })
}

fn encoded(words: &str) -> String {
    words.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { char::from(b).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Адрес страницы с найденным и где ищем.
///
/// `place`: имя сайта из списка, `web` для всего интернета, `here` для открытой страницы
/// и `only here`, если человек просил искать именно на ней. `host`: что сейчас открыто.
pub fn search(place: &str, words: &str, host: &str) -> (String, String) {
    let web = |q: String, name: String| (format!("{}{}", SITES[0].search, encoded(&q)), name);
    let site = match place {
        "web" => None,
        "here" | "only here" => open(host),
        name => SITES.iter().find(|s| s.host == name),
    };
    match site {
        Some(s) if !s.search.is_empty() => (format!("{}{}", s.search, encoded(words)), s.host.trim_start_matches("www.").into()),
        Some(s) if place != "here" => web(format!("{words} site:{}", s.host.trim_start_matches("www.")), "google.com".into()),
        None if place == "only here" && host.contains('.') => web(format!("{words} site:{}", host.trim_start_matches("www.")), "google.com".into()),
        _ => web(words.into(), "google.com".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn people_name_sites_in_any_case() {
        for (said, host) in [
            ("ютуб", "youtube.com"), ("Ютубе", "youtube.com"), ("YouTube", "youtube.com"), ("википедии", "ru.wikipedia.org"), ("гугле", "www.google.com"), ("гугл карты", "www.google.com/maps"),
            ("каспи", "kaspi.kz"), ("инстаграме", "www.instagram.com"), ("вк", "vk.com"), ("чат гпт", "chatgpt.com"), ("ютуб музыке", "music.youtube.com"), ("карте", "www.google.com/maps"),
        ] {
            assert_eq!(named(said).map(|s| s.host), Some(host), "{said}");
        }
        for said in ["", "корзину", "новости", "дверь", "ютуб котики", "тайну"] {
            assert!(named(said).is_none(), "{said}");
        }
    }

    #[test]
    fn search_goes_where_it_was_asked() {
        let url = |place, words, host| search(place, words, host).0;
        assert_eq!(url("here", "рок & ролл", "www.youtube.com"), "https://www.youtube.com/results?search_query=%D1%80%D0%BE%D0%BA%20%26%20%D1%80%D0%BE%D0%BB%D0%BB");
        assert_eq!(url("here", "a", "en.wikipedia.org"), "https://ru.wikipedia.org/w/index.php?search=a");
        assert_eq!(url("here", "a", "tengrinews.kz"), "https://www.google.com/search?q=a");
        assert_eq!(url("here", "a", ""), "https://www.google.com/search?q=a");
        assert_eq!(url("web", "a", "www.youtube.com"), "https://www.google.com/search?q=a");
        assert_eq!(url("only here", "a", "news.example.kz"), "https://www.google.com/search?q=a%20site%3Anews.example.kz");
        assert_eq!(url("krisha.kz", "дом", ""), format!("https://www.google.com/search?q={}", encoded("дом site:krisha.kz")));
        // Чужая страница не подсунет свой поиск: сверяется имя целиком.
        assert_eq!(url("here", "a", "youtube.com.evil.kz"), "https://www.google.com/search?q=a");
    }
}
