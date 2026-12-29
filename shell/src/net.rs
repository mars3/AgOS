//! Сеть через nmcli. Своего кода для Wi-Fi здесь нет.

use std::process::{Command, Stdio};

#[derive(Clone, Debug, PartialEq)]
pub struct Wifi {
    pub ssid: String,
    pub signal: u8,
    pub locked: bool,
    /// Вход по логину, как в офисах. Здесь не поддержан.
    pub enterprise: bool,
    pub active: bool,
    pub known: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Net {
    /// NetworkManager отвечает.
    pub ready: bool,
    pub has_wifi: bool,
    pub cable: bool,
    pub address: String,
    pub wifi: Vec<Wifi>,
    /// Что не так с адаптером, словами службы agos-wifi.
    pub trouble: Option<Trouble>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    /// Wi-Fi выключен клавишей или настройкой: включается кнопкой.
    pub off: bool,
    pub text: String,
}

/// Строка /run/agos/wifi: слово состояния и текст для человека (ADR 0041). Файла может не быть.
fn trouble(told: &str) -> Option<Trouble> {
    let (word, text) = told.trim().split_once(' ')?;
    (word != "ok").then(|| Trouble { off: word == "off", text: text.trim().into() })
}

/// Включает Wi-Fi после клавиши с самолётиком: NetworkManager помнит её и после перезагрузки.
pub fn enable() -> bool {
    nmcli(&["radio", "wifi", "on"]).is_some()
}

/// Поля nmcli -t разделены двоеточием, двоеточие внутри поля экранировано.
fn fields(line: &str) -> Vec<String> {
    let mut out = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => out.last_mut().unwrap().extend(chars.next()),
            ':' => out.push(String::new()),
            c => out.last_mut().unwrap().push(c),
        }
    }
    out
}

fn networks(list: &str, known: &[String]) -> Vec<Wifi> {
    let mut nets: Vec<Wifi> = Vec::new();
    for f in list.lines().map(fields) {
        let [active, signal, security, ssid] = &f[..] else { continue };
        if ssid.is_empty() {
            continue;
        }
        let w = Wifi {
            ssid: ssid.clone(),
            signal: signal.parse().unwrap_or(0),
            locked: !security.is_empty() && security != "--",
            enterprise: security.contains("802.1X"),
            active: active == "*",
            known: known.contains(ssid),
        };
        // Одна сеть часто видна с нескольких точек.
        match nets.iter_mut().find(|n| n.ssid == w.ssid) {
            Some(n) => {
                n.active |= w.active;
                n.signal = n.signal.max(w.signal);
            }
            None => nets.push(w),
        }
    }
    nets.sort_by_key(|n| (!n.active, !n.known, u8::MAX - n.signal));
    nets
}

fn nmcli(args: &[&str]) -> Option<String> {
    let o = Command::new("nmcli").env("LC_ALL", "C.UTF-8").args(args).stderr(Stdio::null()).output().ok()?;
    o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
}

impl Net {
    pub fn load() -> Net {
        let Some(devices) = nmcli(&["-t", "-f", "DEVICE,TYPE,STATE", "device"]) else { return Net::default() };
        let mut net = Net { ready: true, trouble: trouble(&std::fs::read_to_string("/run/agos/wifi").unwrap_or_default()), ..Net::default() };
        let mut online = None;
        for f in devices.lines().map(fields) {
            let [dev, kind, state] = &f[..] else { continue };
            let up = state == "connected";
            net.has_wifi |= kind == "wifi" && state != "unmanaged";
            net.cable |= kind == "ethernet" && up;
            if up && (kind == "ethernet" || (kind == "wifi" && online.is_none())) {
                online = Some(dev.clone());
            }
        }
        if let Some(a) = online.and_then(|d| nmcli(&["-g", "IP4.ADDRESS", "device", "show", &d])) {
            net.address = a.lines().next().unwrap_or("").split('/').next().unwrap_or("").trim().to_string();
        }
        if net.has_wifi {
            let known: Vec<String> = nmcli(&["-t", "-f", "TYPE,NAME", "connection"]).unwrap_or_default().lines().map(fields).filter(|f| f.len() == 2 && f[0].contains("wireless")).map(|f| f[1].clone()).collect();
            net.wifi = networks(&nmcli(&["-t", "-f", "IN-USE,SIGNAL,SECURITY,SSID", "device", "wifi", "list"]).unwrap_or_default(), &known);
        }
        net
    }

    pub fn active(&self) -> Option<&Wifi> {
        self.wifi.iter().find(|w| w.active)
    }
}

/// Значок сети в полосе. `None`: подключения нет.
pub fn link() -> Option<&'static str> {
    link_of(&nmcli(&["-t", "-f", "TYPE,STATE", "device"])?)
}

fn link_of(devices: &str) -> Option<&'static str> {
    let up = |kind: &str| devices.lines().any(|l| l.split_once(':') == Some((kind, "connected")));
    if up("ethernet") { Some("cable") } else { up("wifi").then_some("wifi") }
}

/// Подключение. Ошибка уже написана для человека.
pub fn connect(ssid: &str, password: Option<&str>) -> Result<(), String> {
    let mut args = vec!["--wait", "40", "device", "wifi", "connect", ssid];
    if let Some(p) = password {
        args.extend(["password", p]);
    }
    let o = Command::new("nmcli").env("LC_ALL", "C.UTF-8").args(&args).output().map_err(|_| "Служба сети не запущена".to_string())?;
    if o.status.success() {
        return Ok(());
    }
    if password.is_some() {
        // Профиль с неверным паролем nmcli оставляет, и сеть выглядела бы знакомой.
        let _ = nmcli(&["connection", "delete", "id", ssid]);
    }
    Err(explain(&String::from_utf8_lossy(&o.stderr)))
}

fn explain(err: &str) -> String {
    let e = err.to_lowercase();
    if e.contains("secrets were required") || e.contains("802-11-wireless-security") || e.contains("psk") {
        "Пароль не подошёл. Проверьте раскладку и попробуйте ещё раз"
    } else if e.contains("no network with ssid") {
        "Сеть пропала из виду. Подойдите ближе к роутеру"
    } else if e.contains("timeout") || e.contains("timed out") {
        "Роутер не ответил. Попробуйте ещё раз"
    } else {
        "Не получилось подключиться. Попробуйте ещё раз"
    }
    .into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escaped_names() {
        assert_eq!(fields(r"*:70:WPA2:Дом\: 5G\\x"), ["*", "70", "WPA2", r"Дом: 5G\x"]);
    }

    #[test]
    fn one_row_per_network_active_first() {
        let list = " :90:WPA2:Сосед\n :40:WPA2:Дом\n*:60:WPA2:Дом\n :99::\n :50:--:Кафе\n :30:WPA2 802.1X:Офис\n";
        let n = networks(list, &["Кафе".into()]);
        let names: Vec<_> = n.iter().map(|w| (w.ssid.as_str(), w.signal, w.active, w.locked)).collect();
        assert_eq!(names, [("Дом", 60, true, true), ("Кафе", 50, false, false), ("Сосед", 90, false, true), ("Офис", 30, false, true)]);
        assert!(n[3].enterprise);
    }

    #[test]
    fn adapter_trouble() {
        assert_eq!(trouble("ok\n"), None);
        assert_eq!(trouble(""), None);
        assert_eq!(trouble("off Wi‑Fi выключен.\n"), Some(Trouble { off: true, text: "Wi‑Fi выключен.".into() }));
        assert!(!trouble("lost Адаптер отпал").unwrap().off);
    }

    #[test]
    fn link_icon() {
        assert_eq!(link_of("wifi:connected\nethernet:unavailable\nloopback:connected (externally)\n"), Some("wifi"));
        assert_eq!(link_of("wifi:connected\nethernet:connected\n"), Some("cable"));
        assert_eq!(link_of("wifi:disconnected\n"), None);
    }

    #[test]
    fn errors_are_plain() {
        assert!(explain("Error: Connection activation failed: Secrets were required, but not provided.").starts_with("Пароль"));
        assert!(explain("Error: No network with SSID 'x' found.").starts_with("Сеть пропала"));
        assert!(explain("???").starts_with("Не получилось"));
    }
}
