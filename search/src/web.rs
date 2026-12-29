//! Скачивание страниц: только https, только наружу, с пределами по времени и размеру.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;
use ureq::config::Config;
use ureq::http::Uri;
use ureq::unversioned::resolver::{DefaultResolver, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{DefaultConnector, NextTimeout};
use ureq::{Agent, Error};

/// Имени AgOS здесь нет намеренно: системой пользуется один человек, и оно выдавало бы его сайтам.
const NAME: &str = "Mozilla/5.0 (compatible; personal-search/1.0)";
const MAX_PAGE: u64 = 1_500_000;

/// Адрес в интернете, а не в домашней сети и не на этом компьютере. Без этой проверки
/// чужая страница могла бы перенаправить службу на роутер человека.
pub fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => public4(a),
        IpAddr::V6(a) => public6(a),
    }
}

fn public4(a: Ipv4Addr) -> bool {
    let [x, y, z, _] = a.octets();
    !(a.is_private()
        || a.is_loopback()
        || a.is_link_local()
        || a.is_documentation()
        || x == 0
        || x == 100 && (64..128).contains(&y)
        || (x, y, z) == (192, 0, 0)
        || x == 198 && (y == 18 || y == 19)
        // Групповые, запасные и общий широковещательный.
        || x >= 224)
}

fn public6(a: Ipv6Addr) -> bool {
    // Обычные адреса интернета лежат в 2000::/3. Внутри него 2002::/16 и 2001:0::/32 прячут адрес IPv4.
    let s = a.segments();
    s[0] & 0xe000 == 0x2000 && s[0] != 0x2002 && !(s[0] == 0x2001 && (s[1] == 0 || s[1] == 0xdb8))
}

/// Обычный DNS, из ответа которого убраны все домашние адреса. Соединение идёт ровно
/// на проверенный адрес, и при каждом перенаправлении проверка повторяется.
#[derive(Debug, Default)]
struct Outside(DefaultResolver);

impl Resolver for Outside {
    fn resolve(&self, uri: &Uri, config: &Config, timeout: NextTimeout) -> Result<ResolvedSocketAddrs, Error> {
        let mut out = self.empty();
        for a in self.0.resolve(uri, config, timeout)?.iter().filter(|a| public(a.ip()) && a.port() == 443) {
            out.push(*a);
        }
        if out.is_empty() { Err(Error::HostNotFound) } else { Ok(out) }
    }
}

pub struct Web(Agent);

#[derive(Debug, PartialEq, Eq)]
pub enum Fail {
    /// Не дозвонились: скорее всего, нет интернета.
    Offline,
    Refused(u16),
    Other(String),
}

impl Default for Web {
    fn default() -> Web {
        let config = Agent::config_builder()
            .https_only(true)
            .proxy(None)
            .user_agent(NAME)
            .accept("text/html,application/json;q=0.9,text/plain;q=0.8")
            .max_redirects(3)
            .timeout_connect(Some(Duration::from_secs(4)))
            .timeout_global(Some(Duration::from_secs(7)))
            .http_status_as_error(false)
            // Соединения и всё, что с ними связано, живут один запрос.
            .max_idle_connections(0)
            .build();
        Web(Agent::with_parts(config, DefaultConnector::default(), Outside::default()))
    }
}

impl Web {
    /// Текст страницы в UTF-8. Картинки и файлы не читаются.
    pub fn get(&self, url: &str) -> Result<String, Fail> {
        let mut r = self.0.get(url).header("Accept-Language", "ru,kk;q=0.8,en;q=0.6").call().map_err(|e| match e {
            Error::HostNotFound | Error::ConnectionFailed | Error::Io(_) => Fail::Offline,
            Error::Timeout(_) => Fail::Other("нет ответа вовремя".into()),
            e => Fail::Other(e.to_string()),
        })?;
        // DuckDuckGo на недоверие отвечает 202 без результатов.
        if r.status() != 200 {
            return Err(Fail::Refused(r.status().as_u16()));
        }
        let kind = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        if !(kind.starts_with("text/") || kind.contains("json") || kind.contains("xml")) {
            return Err(Fail::Other(format!("не страница: {kind}")));
        }
        let raw = r.body_mut().with_config().limit(MAX_PAGE).read_to_vec().map_err(|e| Fail::Other(e.to_string()))?;
        Ok(decode(&raw, &kind))
    }
}

/// Кодировка из заголовка, иначе из самой страницы, иначе UTF-8. Старые сайты ещё пишут в windows-1251.
fn decode(raw: &[u8], kind: &str) -> String {
    let named = |s: &str| {
        let rest = s.split_once("charset")?.1.trim_start_matches([' ', '=', '"', '\'']);
        let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || "-_".contains(*c)).collect();
        encoding_rs::Encoding::for_label(name.as_bytes())
    };
    let head = String::from_utf8_lossy(&raw[..raw.len().min(2048)]).to_ascii_lowercase();
    let encoding = named(kind).or_else(|| named(&head)).unwrap_or(encoding_rs::UTF_8);
    encoding.decode(raw).0.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn home_network_is_closed() {
        for ip in [
            "127.0.0.1", "10.0.0.1", "172.16.3.4", "192.168.1.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "224.0.0.1", "255.255.255.255", "198.18.0.1", "192.0.0.8",
            "::1", "::", "fe80::1", "fd00::1", "ff02::1", "::ffff:192.168.1.1", "64:ff9b::c0a8:101", "2002:c0a8:101::1", "2001:0:1::1",
        ] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["8.8.8.8", "95.56.234.1", "172.32.0.1", "2a02:6b8::2:242", "2606:4700::1111"] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn local_addresses_and_plain_http_are_refused_for_real() {
        let web = Web::default();
        assert_eq!(web.get("https://127.0.0.1/"), Err(Fail::Offline));
        assert_eq!(web.get("https://localhost/"), Err(Fail::Offline));
        assert_eq!(web.get("https://[::1]/"), Err(Fail::Offline));
        for url in ["http://example.com/", "file:///etc/passwd", "https://"] {
            assert!(matches!(web.get(url), Err(Fail::Other(_))), "{url}");
        }
    }

    #[test]
    fn old_encodings_are_read() {
        let old = [0xca, 0xf3, 0xf0, 0xf1];
        assert_eq!(decode(&old, "text/html; charset=windows-1251"), "Курс");
        assert_eq!(decode(&[b"<meta charset=\"windows-1251\">".as_slice(), &old].concat(), "text/html"), "<meta charset=\"windows-1251\">Курс");
        assert_eq!(decode("Курс".as_bytes(), "text/html"), "Курс");
    }
}
