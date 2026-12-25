//! Единственный выход magpie наружу: прокси CONNECT, который пускает только к узлам из списка.
//!
//! Шифрование идёт насквозь, от magpie до сервиса: здесь видно только имя узла.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Shutdown, TcpListener, TcpStream, ToSocketAddrs};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use std::{fs, thread};

const MAX_HEAD: usize = 8 * 1024;
const MAX_OPEN: usize = 64;

/// Узел из первой строки `CONNECT узел:443 HTTP/1.1`.
fn target(head: &str) -> Option<&str> {
    let mut words = head.lines().next()?.split(' ');
    let (verb, to) = (words.next()?, words.next()?);
    to.strip_suffix(":443").filter(|h| verb == "CONNECT" && !h.is_empty())
}

fn allowed(hosts: &str, host: &str) -> bool {
    hosts.lines().any(|h| h.eq_ignore_ascii_case(host))
}

/// Адрес в интернете. Сервис не может показать своим именем на этот компьютер или на домашнюю сеть.
fn public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [b, c, ..] = a.octets();
            !(a.is_private() || a.is_loopback() || a.is_link_local() || a.is_unspecified() || a.is_broadcast() || a.is_multicast() || a.is_documentation())
                && b != 0
                && !(b == 100 && (64..128).contains(&c))
        }
        IpAddr::V6(a) => match a.to_ipv4_mapped() {
            Some(v4) => public(v4.into()),
            None => !(a.is_loopback() || a.is_unspecified() || a.is_multicast() || a.is_unique_local() || a.is_unicast_link_local()),
        },
    }
}

fn read_head(s: &mut TcpStream) -> io::Result<String> {
    let mut head = vec![];
    let mut byte = [0];
    // По байту: всё, что после заголовка, уже принадлежит шифрованному разговору.
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= MAX_HEAD || s.read(&mut byte)? == 0 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        head.push(byte[0]);
    }
    String::from_utf8(head).map_err(|_| io::ErrorKind::InvalidData.into())
}

fn connect(host: &str) -> io::Result<TcpStream> {
    let mut last = io::Error::other("нет открытого адреса");
    for a in (host, 443).to_socket_addrs()?.filter(|a| public(a.ip())) {
        match TcpStream::connect_timeout(&a, Duration::from_secs(10)) {
            Ok(s) => return Ok(s),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn pump(mut from: TcpStream, mut to: TcpStream) {
    let _ = io::copy(&mut from, &mut to);
    let _ = to.shutdown(Shutdown::Write);
}

fn answer(mut s: TcpStream, hosts: &Path) -> io::Result<()> {
    s.set_read_timeout(Some(Duration::from_secs(10)))?;
    let head = read_head(&mut s)?;
    let Some(host) = target(&head).filter(|h| fs::read_to_string(hosts).is_ok_and(|all| allowed(&all, h))) else {
        return s.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    };
    let out = match connect(host) {
        Ok(out) => out,
        Err(_) => return s.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    };
    s.write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")?;
    s.set_read_timeout(None)?;
    let (a, b) = (s.try_clone()?, out.try_clone()?);
    let back = thread::spawn(move || pump(b, a));
    pump(s, out);
    let _ = back.join();
    Ok(())
}

pub fn serve(listener: &TcpListener, hosts: PathBuf) {
    static OPEN: AtomicUsize = AtomicUsize::new(0);
    for s in listener.incoming().flatten() {
        if OPEN.fetch_add(1, Ordering::Relaxed) >= MAX_OPEN {
            OPEN.fetch_sub(1, Ordering::Relaxed);
            continue;
        }
        let hosts = hosts.clone();
        thread::spawn(move || {
            let _ = answer(s, &hosts);
            OPEN.fetch_sub(1, Ordering::Relaxed);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_listed_hosts_and_only_https() {
        assert_eq!(target("CONNECT api.x.ai:443 HTTP/1.1\r\nHost: api.x.ai\r\n\r\n"), Some("api.x.ai"));
        for bad in ["CONNECT api.x.ai:80 HTTP/1.1", "GET http://api.x.ai/ HTTP/1.1", "GET api.x.ai:443 HTTP/1.1", "CONNECT :443 HTTP/1.1", ""] {
            assert_eq!(target(bad), None, "{bad}");
        }
        assert!(allowed("api.openai.com\napi.x.ai", "API.x.ai"));
        assert!(!allowed("api.x.ai", "evil.api.x.ai"));
        assert!(!allowed("", ""));
    }

    #[test]
    fn home_network_is_closed() {
        for ip in ["127.0.0.1", "10.0.0.1", "192.168.1.1", "172.16.0.1", "169.254.169.254", "100.64.0.1", "0.0.0.0", "::1", "fd00::1", "fe80::1", "::ffff:192.168.1.1"] {
            assert!(!public(ip.parse().unwrap()), "{ip}");
        }
        for ip in ["1.1.1.1", "104.18.0.1", "2606:4700::1"] {
            assert!(public(ip.parse().unwrap()), "{ip}");
        }
    }

    #[test]
    fn stranger_gets_a_refusal() {
        let hosts = std::env::temp_dir().join(format!("agos-hosts-{}", std::process::id()));
        fs::write(&hosts, "api.x.ai").unwrap();
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = l.local_addr().unwrap();
        thread::spawn(move || serve(&l, hosts));
        let mut s = TcpStream::connect(at).unwrap();
        s.write_all(b"CONNECT usemagpie.ai:443 HTTP/1.1\r\n\r\n").unwrap();
        let mut said = String::new();
        s.read_to_string(&mut said).unwrap();
        assert!(said.starts_with("HTTP/1.1 403 "), "{said}");
    }
}
