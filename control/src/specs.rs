//! Из чего состоит компьютер: модель, процессор, видеокарта, память, диски, экран.
//! Читает только открытые для всех файлы ядра, поэтому работает и у служб без прав.

use crate::clock;
use std::fs;
use std::path::{Path, PathBuf};

/// Числа здесь пишет ядро, названия производители. Вычёркиваем заглушки, которые они забывают убрать.
fn text(path: impl AsRef<Path>) -> String {
    let t = fs::read_to_string(path).unwrap_or_default().trim().to_string();
    if ["to be filled", "default string", "system product name", "none", "not specified"].iter().any(|w| t.to_lowercase().starts_with(w)) { String::new() } else { t }
}

fn dir(path: &Path) -> Vec<PathBuf> {
    let mut all: Vec<_> = fs::read_dir(path).into_iter().flatten().flatten().map(|d| d.path()).collect();
    all.sort();
    all
}

fn comma(n: f64) -> String {
    let s = format!("{n:.1}").replace('.', ",");
    s.strip_suffix(",0").map(Into::into).unwrap_or(s)
}

/// Имя устройства из справочника: строка `10de  NVIDIA`, под ней с отступом `1c8d  GP107M [GeForce GTX 1050]`.
fn named(ids: &str, vendor: &str, device: &str) -> String {
    let mut lines = ids.lines().skip_while(|l| !l.strip_prefix(vendor).is_some_and(|r| r.starts_with("  ")));
    let Some(maker) = lines.next().map(|l| l[vendor.len()..].trim()) else { return format!("{vendor}:{device}") };
    let model = lines.take_while(|l| l.starts_with('\t') || l.starts_with('#')).find_map(|l| l.strip_prefix('\t')?.strip_prefix(device)?.strip_prefix("  "));
    let short = |s: &str| s.rsplit_once('[').and_then(|(_, r)| r.strip_suffix(']')).unwrap_or(s).to_string();
    let maker = if maker.starts_with("Intel") { "Intel".into() } else { short(maker) };
    model.map_or_else(|| format!("{maker} {device}"), |m| format!("{maker} {}", short(m.trim())))
}

pub struct Specs {
    pub root: PathBuf,
}

impl Default for Specs {
    fn default() -> Specs {
        Specs { root: "/".into() }
    }
}

impl Specs {
    fn at(&self, path: &str) -> PathBuf {
        self.root.join(path)
    }

    fn model(&self) -> String {
        let (maker, name) = (text(self.at("sys/class/dmi/id/sys_vendor")), text(self.at("sys/class/dmi/id/product_name")));
        if name.to_lowercase().starts_with(&maker.to_lowercase()) { name } else { format!("{maker} {name}").trim().into() }
    }

    fn cpu(&self) -> String {
        let info = text(self.at("proc/cpuinfo"));
        let field = |name: &str| info.lines().find_map(|l| Some(l.strip_prefix(name)?.trim_start().strip_prefix(':')?.trim().to_string()));
        let threads = info.lines().filter(|l| l.starts_with("processor")).count();
        let Some(name) = field("model name") else { return if threads > 0 { format!("потоков {threads}") } else { String::new() } };
        let mut out = name.replace("(R)", "").replace("(TM)", "").split_whitespace().collect::<Vec<_>>().join(" ");
        if let Some(cores) = field("cpu cores") {
            out += &format!(", ядер {cores}, потоков {threads}");
        }
        if let Ok(khz) = text(self.at("sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq")).parse::<f64>() {
            out += &format!(", до {} ГГц", comma(khz / 1e6));
        }
        out
    }

    fn cards(&self) -> Vec<String> {
        let ids = fs::read(self.at("usr/share/hwdata/pci.ids")).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
        let id = |p: &Path, what: &str| text(p.join(what)).trim_start_matches("0x").to_string();
        let video = |p: &PathBuf| id(p, "class").starts_with("03");
        dir(&self.at("sys/bus/pci/devices")).into_iter().filter(video).map(|p| named(&ids, &id(&p, "vendor"), &id(&p, "device"))).collect()
    }

    fn memory(&self) -> String {
        let kb = text(self.at("proc/meminfo")).lines().find_map(|l| l.strip_prefix("MemTotal:")?.trim().strip_suffix(" kB")?.parse::<f64>().ok());
        // Часть памяти ядро забирает до подсчёта, поэтому 24 ГБ видны как 23,3.
        kb.map_or(String::new(), |kb| format!("{} ГБ доступно системе", comma(kb / 1_048_576.0)))
    }

    fn disks(&self) -> Vec<String> {
        let real = |p: &PathBuf| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| ["sd", "nvme", "vd", "mmcblk"].iter().any(|k| n.starts_with(k)) && !n.contains("boot"));
        let show = |p: PathBuf| {
            let blocks: f64 = text(p.join("size")).parse().ok().filter(|n| *n > 0.0)?;
            let kind = match (text(p.join("removable")).as_str(), text(p.join("queue/rotational")).as_str()) {
                ("1", _) => "флешка",
                (_, "1") => "жёсткий диск",
                _ => "SSD",
            };
            Some(format!("{kind} {} на {} ГБ", text(p.join("device/model")), comma(blocks * 512.0 / 1e9)).replace("  ", " "))
        };
        dir(&self.at("sys/block")).into_iter().filter(real).filter_map(show).collect()
    }

    fn screens(&self) -> Vec<String> {
        let on = dir(&self.at("sys/class/drm")).into_iter().filter(|p| text(p.join("status")) == "connected");
        on.filter_map(|p| {
            let mode = text(p.join("modes")).lines().next()?.replace('x', " на ");
            let own = p.file_name().is_some_and(|n| n.to_string_lossy().contains("eDP"));
            Some(format!("{}{mode}", if own { "встроенный " } else { "внешний " }))
        })
        .collect()
    }

    /// Одной строкой для указаний модели: спросят о компьютере любыми словами, и она уже знает.
    pub fn brief(&self) -> String {
        let parts = [("", self.model()), ("процессор ", self.cpu()), ("видеокарта ", self.cards().join(" и ")), ("память ", self.memory())];
        parts.into_iter().filter(|p| !p.1.is_empty()).map(|p| p.0.to_string() + &p.1).collect::<Vec<_>>().join("; ")
    }

    pub fn all(&self) -> String {
        let version = text(self.at("etc/agos-release")).lines().find_map(|l| l.strip_prefix("VERSION=").map(str::to_string)).unwrap_or_default();
        let kernel = text(self.at("proc/sys/kernel/osrelease"));
        let mut lines = vec![];
        let mut say = |name: &str, what: String| {
            if !what.trim().is_empty() {
                lines.push(format!("{name}: {what}"));
            }
        };
        say("Компьютер", self.model());
        say("Процессор", self.cpu());
        for card in self.cards() {
            say("Видеокарта", card);
        }
        say("Оперативная память", self.memory());
        for disk in self.disks() {
            say("Диск", disk);
        }
        for screen in self.screens() {
            say("Экран", screen);
        }
        say("Система", format!("AgOS {version}, ядро Linux {kernel}").replace(" ,", ","));
        lines.join("\n")
    }
}

/// «суббота, 26 декабря 2026, 19:17»
pub fn today(now: u64) -> String {
    const DAYS: [&str; 7] = ["четверг", "пятница", "суббота", "воскресенье", "понедельник", "вторник", "среда"];
    const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
    let [y, m, d, h, min, _] = clock::parts(now);
    format!("{}, {d} {} {y}, {h:02}:{min:02}", DAYS[(now / 86400 % 7) as usize], MONTHS[m as usize - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_laptop_in_words() {
        let d = std::env::temp_dir().join(format!("agos-specs-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        for (path, body) in [
            ("sys/class/dmi/id/sys_vendor", "ASUSTeK COMPUTER INC.\n"),
            ("sys/class/dmi/id/product_name", "ROG Strix GL503VD\n"),
            ("proc/cpuinfo", "processor\t: 0\nmodel name\t: Intel(R) Core(TM) i7-7700HQ CPU @ 2.80GHz\ncpu cores\t: 4\nprocessor\t: 1\n"),
            ("sys/devices/system/cpu/cpu0/cpufreq/cpuinfo_max_freq", "3800000\n"),
            ("sys/bus/pci/devices/0000:00:02.0/class", "0x030000\n"),
            ("sys/bus/pci/devices/0000:00:02.0/vendor", "0x8086\n"),
            ("sys/bus/pci/devices/0000:00:02.0/device", "0x591b\n"),
            ("sys/bus/pci/devices/0000:01:00.0/class", "0x030200\n"),
            ("sys/bus/pci/devices/0000:01:00.0/vendor", "0x10de\n"),
            ("sys/bus/pci/devices/0000:01:00.0/device", "0x1c8d\n"),
            ("sys/bus/pci/devices/0000:02:00.0/class", "0x020000\n"),
            ("usr/share/hwdata/pci.ids", "# x\n10de  NVIDIA Corporation\n\t1c8d  GP107M [GeForce GTX 1050 Mobile]\n\t\t1043 1  Sub\n8086  Intel Corporation\n\t591b  HD Graphics 630\n"),
            ("proc/meminfo", "MemTotal:       24576000 kB\n"),
            ("sys/block/nvme0n1/size", "1000215216\n"),
            ("sys/block/nvme0n1/removable", "0\n"),
            ("sys/block/nvme0n1/queue/rotational", "0\n"),
            ("sys/block/nvme0n1/device/model", "SAMSUNG MZ\n"),
            ("sys/block/loop0/size", "5\n"),
            ("sys/class/drm/card0-eDP-1/status", "connected\n"),
            ("sys/class/drm/card0-eDP-1/modes", "1920x1080\n1280x720\n"),
            ("sys/class/drm/card0-HDMI-A-1/status", "disconnected\n"),
            ("proc/sys/kernel/osrelease", "7.3.11-0-lts\n"),
            ("etc/agos-release", "NAME=AgOS\nVERSION=0.8\n"),
        ] {
            fs::create_dir_all(d.join(path).parent().unwrap()).unwrap();
            fs::write(d.join(path), body).unwrap();
        }
        let s = Specs { root: d };
        assert_eq!(s.all(), "Компьютер: ASUSTeK COMPUTER INC. ROG Strix GL503VD\nПроцессор: Intel Core i7-7700HQ CPU @ 2.80GHz, ядер 4, потоков 2, до 3,8 ГГц\nВидеокарта: Intel HD Graphics 630\nВидеокарта: NVIDIA Corporation GeForce GTX 1050 Mobile\nОперативная память: 23,4 ГБ доступно системе\nДиск: SSD SAMSUNG MZ на 512,1 ГБ\nЭкран: встроенный 1920 на 1080\nСистема: AgOS 0.8, ядро Linux 7.3.11-0-lts");
        assert!(s.brief().contains("видеокарта Intel HD Graphics 630 и NVIDIA"));
        // Ничего не известно: ничего и не выдумано.
        assert_eq!(Specs { root: "/nonexistent".into() }.brief(), "");
    }

    #[test]
    fn day_of_the_week() {
        assert_eq!(today(1_798_312_620), "суббота, 26 декабря 2026, 19:17");
    }
}
