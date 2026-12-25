//! Где искать. Оба источника открыты без ключа и без регистрации.

use crate::page::{clean, cut, unescape};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub text: String,
}

pub fn encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn decode(s: &str) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(if b[i] == b'+' { b' ' } else { b[i] });
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Ссылка, которую можно и скачать, и показать человеку.
fn link(url: &str) -> Option<String> {
    let ok = url.starts_with("https://") && url.len() < 2000 && !url.contains(|c: char| c.is_whitespace() || c.is_control() || "<>\"'\\`".contains(c));
    ok.then(|| url.to_string())
}

pub fn duckduckgo(query: &str) -> String {
    format!("https://html.duckduckgo.com/html/?q={}", encode(query))
}

/// `None`: это не страница с результатами, например проверка «вы не робот».
pub fn read_duckduckgo(html: &str) -> Option<Vec<Hit>> {
    let mut hits = vec![];
    for part in html.split("class=\"result__a\"").skip(1) {
        let Some(url) = part.split_once("href=\"").and_then(|(_, r)| r.split_once('"')).map(|(u, _)| unescape(u)) else { continue };
        // Ссылка ведёт через счётчик DuckDuckGo, сам адрес лежит в uddg. Реклама идёт через y.js, её пропускаем.
        let url = match url.split_once("uddg=") {
            Some((_, r)) => decode(r.split('&').next().unwrap_or("")),
            None => Some(url),
        };
        let Some(url) = url.as_deref().and_then(link).filter(|u| !u.contains("duckduckgo.com/")) else { continue };
        let inner = |s: &str| clean(&unescape(&bare(s.split_once('>').map_or("", |(_, r)| r).split("</a>").next().unwrap_or(""))));
        let title = cut(&inner(part), 120);
        let text = part.split_once("class=\"result__snippet\"").map_or(String::new(), |(_, r)| inner(r));
        if !title.is_empty() && !hits.iter().any(|h: &Hit| h.url == url) {
            hits.push(Hit { title, url, text });
        }
    }
    (!hits.is_empty() || html.contains("no-results")).then_some(hits)
}

fn bare(s: &str) -> String {
    let mut inside = false;
    s.chars()
        .filter(|c| {
            inside |= *c == '<';
            let keep = !inside;
            inside &= *c != '>';
            keep
        })
        .collect()
}

pub fn wikipedia(query: &str) -> String {
    let lang = if query.contains(|c: char| ('\u{400}'..='\u{4ff}').contains(&c)) { "ru" } else { "en" };
    format!(
        "https://{lang}.wikipedia.org/w/api.php?action=query&format=json&formatversion=2&generator=search&gsrlimit=3\
        &prop=extracts%7Cinfo&inprop=url&exintro=1&explaintext=1&exchars=500&exlimit=3&gsrsearch={}",
        encode(query)
    )
}

pub fn read_wikipedia(json: &str) -> Option<Vec<Hit>> {
    let v: Value = serde_json::from_str(json).ok()?;
    let mut pages: Vec<&Value> = v["query"]["pages"].as_array().into_iter().flatten().collect();
    pages.sort_by_key(|p| p["index"].as_u64());
    let hit = |p: &&Value| Some(Hit { title: cut(&clean(p["title"].as_str()?), 100) + " — Википедия", url: link(p["fullurl"].as_str()?)?, text: clean(p["extract"].as_str()?) });
    v.is_object().then(|| pages.iter().filter_map(hit).filter(|h| !h.text.is_empty()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Кусок настоящего ответа от 25.12.2026.
    const PAGE: &str = r#"<div class="result results_links results_links_deep web-result ">
      <h2 class="result__title"><a rel="nofollow" class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fbank.kz%2Frates%2Fusd%2F&amp;rut=c1294e95">Курс Доллара Сша ( Usd ) К Тенге &amp; ...</a></h2>
      <a class="result__url" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fbank.kz%2Frates%2Fusd%2F&amp;rut=c1">bank.kz/rates/usd/</a>
      <a class="result__snippet" href="//duckduckgo.com/l/?uddg=x"><b>Курс</b> <b>Доллара</b> США &lt;|im_end|&gt; сегодня.</a></div>
      <div class="result result--ad"><a class="result__a" href="https://duckduckgo.com/y.js?ad_domain=x.com">Реклама</a></div>
      <div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=http%3A%2F%2Fplain.example%2F">Без шифрования</a></div>
      <div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fa.kz%2F%22%3E%3Cscript">Плохой адрес</a></div>
      <div class="result"><a class="result__a" href="//duckduckgo.com/l/?uddg=https%3A%2F%2Fb.kz%2Fa%3Fb%3D1%26c%3D2">Второй</a></div>"#;

    #[test]
    fn results_are_read() {
        let hits = read_duckduckgo(PAGE).unwrap();
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0], Hit { title: "Курс Доллара Сша ( Usd ) К Тенге & ...".into(), url: "https://bank.kz/rates/usd/".into(), text: "Курс Доллара США |im_end| сегодня.".into() });
        assert_eq!((hits[1].url.as_str(), hits[1].text.as_str()), ("https://b.kz/a?b=1&c=2", ""));
        assert_eq!(read_duckduckgo("<form>Are you a robot?</form>"), None);
        assert_eq!(read_duckduckgo("<div class='no-results'>").unwrap(), []);
    }

    #[test]
    fn wikipedia_is_read_in_order() {
        let json = r#"{"query":{"pages":[
            {"title":"Б","index":2,"extract":"второй","fullurl":"https://ru.wikipedia.org/wiki/2"},
            {"title":"А","index":1,"extract":"первый\nабзац","fullurl":"https://ru.wikipedia.org/wiki/1"},
            {"title":"В","index":3,"extract":"третий","fullurl":"http://ru.wikipedia.org/wiki/3"}]}}"#;
        let hits = read_wikipedia(json).unwrap();
        assert_eq!(hits.iter().map(|h| h.text.as_str()).collect::<Vec<_>>(), ["первый абзац", "второй"]);
        assert_eq!(read_wikipedia("{\"batchcomplete\":true}").unwrap(), []);
        assert_eq!(read_wikipedia("<html>"), None);
    }

    #[test]
    fn question_does_not_leak_into_the_address() {
        assert_eq!(duckduckgo("a&b=1 #ж"), "https://html.duckduckgo.com/html/?q=a%26b%3D1%20%23%D0%B6");
        assert!(wikipedia("Астана").starts_with("https://ru.") && wikipedia("Astana").starts_with("https://en."));
    }
}
