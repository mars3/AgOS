//! Что система знает о себе. Только чтение /proc и /sys.

use crate::lang;
use std::fs;
use std::path::Path;
use std::process::Command;

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().to_string()
}

/// Счётчики процессора: всего и из них простой.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ticks {
    total: u64,
    idle: u64,
}

impl Ticks {
    fn parse(stat: &str) -> Ticks {
        let n: Vec<u64> = stat.lines().next().unwrap_or("").split_whitespace().skip(1).take(8).filter_map(|x| x.parse().ok()).collect();
        Ticks { total: n.iter().sum(), idle: n.iter().skip(3).take(2).sum() }
    }

    pub fn load_since(self, before: Ticks) -> f32 {
        let total = self.total.saturating_sub(before.total);
        let idle = self.idle.saturating_sub(before.idle).min(total);
        if total == 0 { 0.0 } else { (total - idle) as f32 / total as f32 }
    }
}

/// Занято и всего, в байтах.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Usage {
    pub used: u64,
    pub total: u64,
}

impl Usage {
    pub fn share(self) -> f32 {
        if self.total == 0 { 0.0 } else { self.used as f32 / self.total as f32 }
    }
}

fn memory(meminfo: &str) -> Usage {
    let kib = |key: &str| {
        meminfo.lines().find_map(|l| l.strip_prefix(key)?.trim().split(' ').next()?.parse::<u64>().ok()).unwrap_or(0) * 1024
    };
    let total = kib("MemTotal:");
    Usage { used: total.saturating_sub(kib("MemAvailable:")), total }
}

fn root_disk(df: &str) -> Usage {
    let f: Vec<u64> = df.lines().nth(1).unwrap_or("").split_whitespace().skip(1).take(2).filter_map(|x| x.parse().ok()).collect();
    match f[..] {
        [total, used] => Usage { used: used * 1024, total: total * 1024 },
        _ => Usage::default(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Disk {
    pub name: String,
    pub bytes: u64,
    pub read_only: bool,
}

/// Диски компьютера, кроме того, с которого работает AgOS.
fn other_disks(sys: &Path, root_dev: &str) -> Vec<Disk> {
    let mut disks = Vec::new();
    for e in fs::read_dir(sys.join("block")).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if ["loop", "ram", "zram", "dm-", "sr", "fd"].iter().any(|p| name.starts_with(p)) {
            continue;
        }
        let bytes = read(e.path().join("size")).parse::<u64>().unwrap_or(0) * 512;
        let own = fs::read_dir(e.path()).into_iter().flatten().flatten().any(|p| read(p.path().join("dev")) == root_dev);
        if own || bytes == 0 {
            continue;
        }
        let model = read(e.path().join("device/model"));
        let read_only = read(e.path().join("ro")) == "1";
        disks.push(Disk { name: if model.is_empty() { name } else { model }, bytes, read_only });
    }
    disks.sort_by(|a, b| a.name.cmp(&b.name));
    disks
}

/// Раздел с копией системы. Корень AgOS это слой без своего диска, поэтому номер записывает `image/init`.
fn system_dev() -> String {
    let told = read("/run/agos-system");
    if told.is_empty() { root_dev(&read("/proc/self/mountinfo")) } else { told }
}

fn root_dev(mountinfo: &str) -> String {
    mountinfo.lines().map(|l| l.split(' ').collect::<Vec<_>>()).find(|f| f.get(4) == Some(&"/")).map(|f| f[2].to_string()).unwrap_or_default()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

fn battery(sys: &Path) -> Option<Battery> {
    fs::read_dir(sys.join("class/power_supply")).ok()?.flatten().find_map(|e| {
        let p = e.path();
        // Мыши и наушники тоже показывают заряд, у них scope = Device.
        if read(p.join("type")) != "Battery" || read(p.join("scope")) == "Device" {
            return None;
        }
        Some(Battery { percent: read(p.join("capacity")).parse().ok()?, charging: matches!(read(p.join("status")).as_str(), "Charging" | "Full" | "Not charging") })
    })
}

/// Не меняется, пока компьютер включён.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub model: String,
    pub cpu: String,
    pub graphics: String,
    /// Кто рисует экран: видеокарта или процессор.
    pub painter: String,
    /// Какой драйвер выбрала служба видеокарты и почему (ADR 0040). Пусто: выбирать было нечего.
    pub driver: String,
    /// Откуда работает система: от этого зависит, как быстро открываются программы.
    pub system: String,
    pub wifi: String,
    pub sound: String,
    pub kernel: String,
    pub version: String,
}

fn vendor(id: &str) -> String {
    match id {
        "0x8086" => "Intel".to_string(),
        "0x1002" | "0x1022" => "AMD".into(),
        "0x10de" => "NVIDIA".into(),
        "0x14c3" => "MediaTek".into(),
        "0x10ec" => "Realtek".into(),
        "0x168c" | "0x17cb" => "Qualcomm".into(),
        "0x14e4" => "Broadcom".into(),
        "0x1af4" | "0x1b36" | "0x1234" => "Виртуальная машина".into(),
        other => format!("Устройство {}", other.trim_start_matches("0x")),
    }
}

/// Диск, с которого работает система, и как он подключён.
fn system_disk(sys: &Path, root_dev: &str) -> String {
    let Ok(path) = fs::canonicalize(sys.join("dev/block").join(root_dev)) else { return String::new() };
    // Скорость есть только у устройств USB, у ближайшего к диску и берём.
    let Some(usb) = path.ancestors().find(|p| p.join("speed").is_file() && p.join("bcdDevice").is_file()) else {
        return "Внутренний диск".into();
    };
    match read(usb.join("speed")).parse::<f64>() {
        Ok(s) if s >= 5000.0 => "Флешка или внешний диск, USB 3".into(),
        // Устройство USB 3 на медленном соединении называет себя 2.10.
        Ok(_) if read(usb.join("version")) == "2.10" => "Флешка или внешний диск, USB 2. В порту USB 3 будет быстрее".into(),
        _ => "Флешка или внешний диск, USB 2 (медленно)".into(),
    }
}

/// Чью видеокарту открыл композитор. Не открыл никакую: рисует процессор.
fn painter(proc: &Path, sys: &Path) -> String {
    let composer = fs::read_dir(proc).into_iter().flatten().flatten().find(|e| ["Hyprland", "labwc"].contains(&read(e.path().join("comm")).as_str()));
    let files = composer.and_then(|e| fs::read_dir(e.path().join("fd")).ok()).into_iter().flatten().flatten();
    let card = files.filter_map(|f| fs::read_link(f.path()).ok()).find_map(|p| Some(p.to_str()?.strip_prefix("/dev/dri/")?.to_string()).filter(|n| n.starts_with("renderD")));
    card.map_or("Процессор".into(), |c| format!("Видеокарта {}", vendor(&read(sys.join("class/drm").join(c).join("device/vendor")))))
}

/// Производитель и драйвер устройств PCI одного класса.
fn pci(sys: &Path, class: &str) -> String {
    let mut found = Vec::new();
    for e in fs::read_dir(sys.join("bus/pci/devices")).into_iter().flatten().flatten() {
        if !read(e.path().join("class")).starts_with(class) {
            continue;
        }
        let vendor = vendor(&read(e.path().join("vendor")));
        let driver = fs::read_link(e.path().join("driver")).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
        let line = match driver {
            Some(d) => format!("{vendor}, работает ({d})"),
            None => format!("{vendor}, нет драйвера"),
        };
        if !found.contains(&line) {
            found.push(line);
        }
    }
    found.join("; ")
}

impl Machine {
    pub fn load() -> Machine {
        let sys = Path::new("/sys");
        let or = |s: String, no: &str| if s.is_empty() { no.to_string() } else { s };
        let dmi = |f: &str| read(sys.join("class/dmi/id").join(f));
        let vendor = dmi("sys_vendor");
        let product = dmi("product_name");
        let cpu = read("/proc/cpuinfo").lines().find_map(|l| Some(l.strip_prefix("model name")?.split_once(':')?.1.trim().to_string())).unwrap_or_default();
        Machine {
            model: or(if product.starts_with(&vendor) { product } else { format!("{vendor} {product}").trim().to_string() }, "Не определена"),
            cpu: or(cpu, "Не определён"),
            graphics: or(pci(sys, "0x03"), "Не найдена"),
            painter: painter(Path::new("/proc"), sys),
            driver: std::fs::read_to_string("/run/agos/gpu").unwrap_or_default().trim().into(),
            system: or(system_disk(sys, &system_dev()), "Не определён"),
            wifi: or(pci(sys, "0x0280"), "Не найден (USB-адаптеры здесь не видны)"),
            sound: or(pci(sys, "0x0403"), "Не найден"),
            kernel: read("/proc/sys/kernel/osrelease"),
            version: read("/etc/agos-release").lines().find_map(|l| Some(l.strip_prefix("VERSION=")?.to_string())).unwrap_or_else(|| "вне образа".into()),
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct State {
    pub ticks: Ticks,
    pub memory: Usage,
    pub disk: Usage,
    pub uptime_min: u64,
    pub battery: Option<Battery>,
    pub others: Vec<Disk>,
    /// (часы, минуты, день недели с понедельника, число, месяц с января)
    pub clock: Option<Clock>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clock {
    pub hour: u8,
    pub minute: u8,
    pub weekday: u8,
    pub day: u8,
    pub month: u8,
}

const DAYS: [&str; 7] = ["Понедельник", "Вторник", "Среда", "Четверг", "Пятница", "Суббота", "Воскресенье"];
const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];

impl Clock {
    fn parse(date: &str) -> Option<Clock> {
        let n: Vec<u8> = date.split_whitespace().map_while(|x| x.parse().ok()).collect();
        let [hour, minute, weekday, day, month] = n[..] else { return None };
        ((1..=7).contains(&weekday) && (1..=12).contains(&month)).then_some(Clock { hour, minute, weekday, day, month })
    }

    pub fn time(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }

    pub fn date(self) -> String {
        // Дата составная, поэтому слова переводятся здесь, а не целой строкой в `link.rs`.
        format!("{}, {} {}", lang::tr(DAYS[self.weekday as usize - 1]), self.day, lang::tr(MONTHS[self.month as usize - 1]))
    }
}

fn output(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

impl State {
    pub fn load() -> State {
        let sys = Path::new("/sys");
        let (clock, battery) = clock_and_battery();
        State {
            ticks: Ticks::parse(&read("/proc/stat")),
            memory: memory(&read("/proc/meminfo")),
            // Копия системы всегда заполнена, поэтому место считается по данным.
            disk: root_disk(&output("df", &["-kP", "/home"])),
            uptime_min: read("/proc/uptime").split('.').next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0) / 60,
            battery,
            others: other_disks(sys, &system_dev()),
            clock,
        }
    }
}

/// Для полосы: только часы и батарея.
pub fn clock_and_battery() -> (Option<Clock>, Option<Battery>) {
    (Clock::parse(&output("date", &["+%H %M %u %d %m"])), battery(Path::new("/sys")))
}

/// «7,6 ГБ», «512 ГБ», «1,8 ТБ». Как в Windows, 1 ГБ = 1024³.
pub fn bytes(n: u64) -> String {
    let gb = n as f64 / (1u64 << 30) as f64;
    let (v, unit) = if gb >= 1000.0 { (gb / 1024.0, "ТБ") } else { (gb, "ГБ") };
    let s = if v < 100.0 { format!("{v:.1}").trim_end_matches(".0").replace('.', ",") } else { format!("{v:.0}") };
    format!("{s} {unit}")
}

pub fn uptime(min: u64) -> String {
    match (min / 60, min % 60) {
        (0, 0) => "меньше минуты".into(),
        (0, m) => format!("{m} мин"),
        (h, m) => format!("{h} ч {m} мин"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_counts_iowait_as_idle() {
        let a = Ticks::parse("cpu  10 0 10 70 10 0 0 0 0 0\ncpu0 1");
        let b = Ticks::parse("cpu  40 0 30 110 20 0 0 0 0 0");
        assert_eq!(b.load_since(a), 0.5);
        assert_eq!(a.load_since(a), 0.0);
        assert_eq!(a.load_since(b), 0.0);
    }

    #[test]
    fn memory_and_disk() {
        let m = memory("MemTotal:       8000000 kB\nMemFree: 1 kB\nMemAvailable:   6000000 kB\n");
        assert_eq!(m.share(), 0.25);
        let d = root_disk("Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/sda2 1000 250 750 25% /\n");
        assert_eq!(d, Usage { used: 250 * 1024, total: 1000 * 1024 });
        assert_eq!(root_disk("").share(), 0.0);
    }

    #[test]
    fn clock_in_russian() {
        let c = Clock::parse("09 05 5 01 01\n").unwrap();
        assert_eq!((c.time().as_str(), c.date().as_str()), ("09:05", "Пятница, 1 января"));
        assert_eq!(Clock::parse("09 05"), None);
        assert_eq!(Clock::parse("09 05 0 01 13"), None);
    }

    #[test]
    fn sizes() {
        assert_eq!(bytes(8 << 30), "8 ГБ");
        assert_eq!(bytes((7.6 * (1u64 << 30) as f64) as u64), "7,6 ГБ");
        assert_eq!(bytes(2_000_398_934_016), "1,8 ТБ");
        assert_eq!(uptime(0), "меньше минуты");
        assert_eq!(uptime(125), "2 ч 5 мин");
    }

    #[test]
    fn own_disk_is_not_listed() {
        let dir = std::env::temp_dir().join(format!("agos-shell-{}", std::process::id()));
        let put = |p: &str, s: &str| {
            let p = dir.join(p);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, s).unwrap();
        };
        put("block/sda/size", "8388608");
        put("block/sda/sda2/dev", "8:2\n");
        put("block/nvme0n1/size", "1000215216");
        put("block/nvme0n1/ro", "1");
        put("block/nvme0n1/device/model", "Samsung SSD 980  \n");
        put("block/sdb/size", "0");
        put("block/loop0/size", "10");
        let dev = root_dev("22 1 0:5 / /proc rw - proc proc rw\n1 1 8:2 / / rw - ext4 /dev/sda2 rw");
        let got = other_disks(&dir, &dev);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(got, [Disk { name: "Samsung SSD 980".into(), bytes: 512110190592, read_only: true }]);
    }

    #[test]
    fn says_what_the_system_runs_from() {
        let dir = std::env::temp_dir().join(format!("agos-shell-disk-{}", std::process::id()));
        let usb = dir.join("devices/pci0000:00/usb1/1-2");
        let part = usb.join("1-2:1.0/host0/block/sda/sda2");
        let inner = dir.join("devices/pci0000:00/nvme/nvme0n1/nvme0n1p2");
        for p in [&part, &inner, &dir.join("dev/block")] {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(usb.join("bcdDevice"), "0100").unwrap();
        std::os::unix::fs::symlink(&part, dir.join("dev/block/8:2")).unwrap();
        std::os::unix::fs::symlink(&inner, dir.join("dev/block/259:2")).unwrap();
        let mut said = Vec::new();
        for (speed, version) in [("480", "2.00"), ("480", "2.10"), ("5000", "3.20")] {
            fs::write(usb.join("speed"), speed).unwrap();
            fs::write(usb.join("version"), format!(" {version}\n")).unwrap();
            said.push(system_disk(&dir, "8:2"));
        }
        let (inner, none) = (system_disk(&dir, "259:2"), system_disk(&dir, "1:1"));
        fs::remove_dir_all(&dir).unwrap();
        assert!(said[0].ends_with("(медленно)") && said[1].ends_with("будет быстрее") && said[2].ends_with("USB 3"), "{said:?}");
        assert_eq!((inner.as_str(), none.as_str()), ("Внутренний диск", ""));
    }

    #[test]
    fn says_who_draws_the_screen() {
        let dir = std::env::temp_dir().join(format!("agos-shell-gpu-{}", std::process::id()));
        let (proc, sys) = (dir.join("proc"), dir.join("sys"));
        fs::create_dir_all(proc.join("7/fd")).unwrap();
        fs::write(proc.join("7/comm"), "labwc\n").unwrap();
        std::os::unix::fs::symlink("/dev/dri/card0", proc.join("7/fd/3")).unwrap();
        fs::create_dir_all(sys.join("class/drm/renderD128/device")).unwrap();
        fs::write(sys.join("class/drm/renderD128/device/vendor"), "0x8086\n").unwrap();
        let before = painter(&proc, &sys);
        std::os::unix::fs::symlink("/dev/dri/renderD128", proc.join("7/fd/4")).unwrap();
        let after = painter(&proc, &sys);
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!((before.as_str(), after.as_str()), ("Процессор", "Видеокарта Intel"));
    }
}
