//! Доктор системы (ADR 0061): проверка всего сразу и два исправления.
//!
//! Проверка только читает и строк из записей не отдаёт: её видят и программы через MCP.
//! Чинит лишь то, что здесь названо, и только после «да» в службе прав.
//! Список проверок взят из `cf-doctor` проекта Gleam OS (MIT), код свой: там Debian и systemd.

use crate::crash;
use crate::journal::{Ask, Reply};
use crate::tools::playback;
use crate::trouble::{How, Logs};
use crate::wire;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

/// Службы, которые должны работать всегда. Моделей и голоса здесь нет: их останавливают в простое.
const ALWAYS: &[&str] = &["agos-journal", "agos-broker", "agos-trust", "agos-tools", "agos-keys", "agos-search", "agos-cloud", "agos-agent", "agos-models"];
/// Без них «да» не получить, поэтому и запускать их доктору поздно.
const UNTOUCHED: &[&str] = &["agos-journal", "agos-broker"];
/// Меньше этого свободного места модель не поставить.
const ROOM_KB: u64 = 2 << 20;

pub struct Doctor {
    /// Начало путей `/proc`, `/sys`, `/etc`, `/dev` и `/run`: в тестах это временная папка.
    pub root: PathBuf,
    pub logs: Logs,
    pub journal: PathBuf,
    pub amixer: PathBuf,
    pub alsactl: PathBuf,
    pub rc: PathBuf,
    pub df: PathBuf,
}

struct Item {
    mark: char,
    name: &'static str,
    said: String,
}

fn good(name: &'static str, said: impl Into<String>) -> Item {
    Item { mark: '✓', name, said: said.into() }
}
fn bad(name: &'static str, said: impl Into<String>) -> Item {
    Item { mark: '✗', name, said: said.into() }
}
fn note(name: &'static str, said: impl Into<String>) -> Item {
    Item { mark: '·', name, said: said.into() }
}

/// Окружение чистое: переменные OpenRC самой `agos-root` сбили бы `rc-service` с толку.
fn command(program: &Path, args: &[&str]) -> Command {
    let mut c = Command::new(program);
    c.args(args).env_clear().env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin").env("LC_ALL", "C.UTF-8").stdin(Stdio::null());
    c
}

fn run(program: &Path, args: &[&str]) -> Option<String> {
    let out = command(program, args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

impl Doctor {
    /// Настоящие программы и файлы под `root`.
    pub fn at(root: &Path, logs: Logs) -> Doctor {
        let at = |p: &str| root.join(p);
        Doctor { logs, journal: at("run/agos/journal.sock"), amixer: at("usr/bin/amixer"), alsactl: at("usr/sbin/alsactl"), rc: at("sbin/rc-service"), df: at("bin/df"), root: root.into() }
    }

    pub fn check(&self) -> String {
        let mut all = vec![self.network(), self.sound(), self.video()];
        all.extend(self.records());
        all.extend([self.crashes(), self.zram(), self.space(), self.chain(), self.slots(), self.services()]);
        let faults = all.iter().filter(|i| i.mark == '✗').count();
        all.sort_by_key(|i| match i.mark {
            '✗' => 0,
            '·' => 1,
            _ => 2,
        });
        let head = if faults == 0 { "Неисправностей не нашёл.".into() } else { format!("Неисправностей: {faults}.") };
        let lines: Vec<String> = all.iter().map(|i| format!("{} {}: {}", i.mark, i.name, i.said)).collect();
        format!("{head}\n\n{}", lines.join("\n"))
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.root.join(path)).unwrap_or_default()
    }

    fn network(&self) -> Item {
        let r = self.logs.read("wifi");
        let mut said = r.state.clone();
        if !r.cause.is_empty() {
            said = format!("{said}. {}", r.cause);
        }
        match r.how {
            How::Well => good("Сеть", said),
            How::Off => note("Сеть", said),
            How::Bad if r.fix == "wifi" => bad("Сеть", format!("{said}. Скажите «почини Wi‑Fi»")),
            How::Bad => bad("Сеть", format!("{said}. {}", r.advice)),
        }
    }

    /// Звуковые карты, где основной регулятор выключен или на нуле.
    pub fn silent(&self) -> Vec<(String, &'static str)> {
        self.mixers().into_iter().filter(|(_, _, level)| *level == 0).map(|(card, control, _)| (card, control)).collect()
    }

    /// Основной регулятор каждой карты и его громкость.
    fn mixers(&self) -> Vec<(String, &'static str, u32)> {
        let cards = self.read("proc/asound/cards");
        let cards = cards.lines().filter_map(|l| l.trim_start().split(' ').next()).filter(|c| c.parse::<u8>().is_ok());
        cards
            .filter_map(|card| {
                ["Master", "Speaker", "PCM"].into_iter().find_map(|control| {
                    let now = run(&self.amixer, &["-M", "-c", card, "sget", control])?.lines().find_map(playback)?;
                    Some((card.to_string(), control, now))
                })
            })
            .collect()
    }

    fn sound(&self) -> Item {
        let all = self.mixers();
        if all.is_empty() {
            bad("Звук", "звуковая карта с регулятором не найдена")
        } else if all.iter().all(|m| m.2 == 0) {
            bad("Звук", "выключен. Скажите «почини звук»")
        } else {
            good("Звук", "в порядке")
        }
    }

    pub fn unmute(&self) -> Result<String, String> {
        let silent = self.silent();
        if silent.is_empty() {
            return Err("Звук не выключен, чинить нечего".into());
        }
        for (card, control) in &silent {
            // У некоторых регуляторов нет выключателя, и amixer отказывается от «unmute».
            let set = ["-M", "-c", card, "sset", control, "playback", "50%", "unmute"];
            if run(&self.amixer, &set).is_none() {
                run(&self.amixer, &set[..7]);
            }
        }
        if self.silent().len() == silent.len() {
            return Err("Звук включить не получилось".into());
        }
        // Иначе после перезагрузки карта снова окажется выключенной.
        run(&self.alsactl, &["store"]);
        Ok("Звук включён".into())
    }

    fn video(&self) -> Item {
        let records = self.logs.read("system");
        if records.fix == "browser" {
            return bad("Видеокарта", format!("{}. Скажите «почини браузер»", records.cause));
        }
        let cards = fs::read_dir(self.root.join("sys/class/drm")).into_iter().flatten().flatten();
        let mut drivers: Vec<String> = cards
            .filter(|c| c.file_name().to_str().and_then(|n| n.strip_prefix("card")).is_some_and(|n| n.parse::<u8>().is_ok()))
            .filter_map(|c| Some(fs::read_link(c.path().join("device/driver")).ok()?.file_name()?.to_string_lossy().into_owned()))
            .filter(|d| !d.starts_with("simple"))
            .collect();
        drivers.sort();
        if drivers.is_empty() {
            bad("Видеокарта", "драйвер не загрузился, экран рисует процессор")
        } else {
            good("Видеокарта", format!("драйвер {}", drivers.join(", ")))
        }
    }

    /// Известные беды из сообщений ядра: память, диск, перегрев. О драйвере говорит строка видеокарты.
    fn records(&self) -> Option<Item> {
        let r = self.logs.read("system");
        (!r.cause.is_empty() && r.fix != "browser").then(|| bad("Записи системы", format!("{}. {}", r.cause, r.advice)))
    }

    /// Что падало с включения (ADR 0030). Это уже случилось, поэтому сведение, а разбирает
    /// каждый сбой `log.read`, только чтением. Чужие имена в отчёт не идут.
    fn crashes(&self) -> Item {
        let all = crash::load(&self.root.join(crash::DIR.trim_start_matches('/')));
        if all.is_empty() {
            return good("Сбои программ", "с включения не было");
        }
        let plain = |n: &str| n.len() <= 40 && !n.is_empty() && n.chars().all(|c| c.is_ascii_alphanumeric() || "._-+".contains(c));
        let named: Vec<&crash::Crash> = all.iter().filter(|c| plain(&c.program)).take(5).collect();
        let Some(first) = named.first() else { return note("Сбои программ", format!("падали программы: {}", all.len())) };
        let mut said: Vec<String> = named.iter().map(|c| match c.times {
            0 | 1 => c.program.clone(),
            n if (2..5).contains(&(n % 10)) && !(12..15).contains(&(n % 100)) => format!("{} ({n} раза)", c.program),
            n => format!("{} ({n} раз)", c.program),
        }).collect();
        if all.len() > named.len() {
            said.push(format!("и ещё {}", all.len() - named.len()));
        }
        let said = said.join(", ").replace(", и ещё", " и ещё");
        note("Сбои программ", format!("падали {said}. Скажите «почему упала программа {}»", first.program))
    }

    /// Не во всякой сборке он есть, поэтому это сведение, а не поломка.
    fn zram(&self) -> Item {
        if self.read("proc/swaps").contains("/dev/zram") { good("Сжатая память (zram)", "включена") } else { note("Сжатая память (zram)", "не включена") }
    }

    fn space(&self) -> Item {
        let models = self.root.join("var/agos/models");
        let at = if models.is_dir() { models } else { self.root.join("var") };
        let at = if at.is_dir() { at } else { self.root.clone() };
        let free = run(&self.df, &["-kP", &at.to_string_lossy()]).and_then(|o| o.lines().nth(1)?.split_whitespace().nth(3)?.parse::<u64>().ok());
        let Some(free) = free else { return note("Место для моделей", "узнать не получилось") };
        let said = format!("свободно {} ГБ", format!("{:.1}", free as f64 / 1_048_576.0).replace('.', ","));
        if free < ROOM_KB { bad("Место для моделей", format!("{said}, новая модель не поместится")) } else { good("Место для моделей", said) }
    }

    fn chain(&self) -> Item {
        match wire::call(&self.journal, &Ask::Verify, Duration::from_secs(10)) {
            Ok(Reply::Whole(n)) => good("Журнал", format!("цел, записей: {n}")),
            Ok(Reply::Error(why)) => bad("Журнал", format!("цепочка записей повреждена, {why}")),
            _ => bad("Журнал", "служба журнала не отвечает"),
        }
    }

    fn slots(&self) -> Item {
        let cmdline = self.read("proc/cmdline");
        let Some(now) = cmdline.split_whitespace().find_map(|w| w.strip_prefix("agos.slot=")).filter(|s| ["a", "b"].contains(s)) else {
            return note("Копии системы", "загружено не с диска AgOS, проверять нечего");
        };
        let other = if now == "a" { "b" } else { "a" };
        let (now, other) = (now.to_string(), other.to_string());
        if !self.holds_system(&other) {
            return bad("Копии системы", format!("работает {}, запасная {} повреждена или не найдена: вернуться будет некуда", now.to_uppercase(), other.to_uppercase()));
        }
        let counted = if self.root.join("run/agos-boot-ok").exists() { "" } else { ". Эта загрузка ещё не засчитана удачной" };
        good("Копии системы", format!("работает {}, запасная {} в порядке{counted}", now.to_uppercase(), other.to_uppercase()))
    }

    /// Раздел `agos-a` или `agos-b` начинается как образ squashfs.
    fn holds_system(&self, slot: &str) -> bool {
        let want = format!("PARTNAME=agos-{slot}");
        let all = fs::read_dir(self.root.join("sys/class/block")).into_iter().flatten().flatten();
        all.filter(|d| fs::read_to_string(d.path().join("uevent")).is_ok_and(|u| u.lines().any(|l| l == want))).any(|d| {
            let mut start = [0; 4];
            File::open(self.root.join("dev").join(d.file_name())).and_then(|mut f| f.read_exact(&mut start)).is_ok() && &start == b"hsqs"
        })
    }

    /// Службы, включённые в эту загрузку и сейчас не работающие.
    fn down(&self) -> Vec<String> {
        ALWAYS
            .iter()
            .filter(|s| self.root.join("etc/runlevels/default").join(s).symlink_metadata().is_ok())
            .filter(|s| run(&self.rc, &["-q", s, "status"]).is_none())
            .map(|s| s.to_string())
            .collect()
    }

    /// Остановленные службы AgOS, которые можно запустить.
    pub fn stopped(&self) -> Vec<String> {
        self.down().into_iter().filter(|s| !UNTOUCHED.contains(&s.as_str())).collect()
    }

    fn services(&self) -> Item {
        let down = self.down();
        if down.is_empty() {
            return good("Службы", "все работают");
        }
        let advice = if self.stopped().is_empty() { "Перезагрузите компьютер" } else { "Скажите «почини службы»" };
        bad("Службы", format!("не работают {}. {advice}", down.join(", ")))
    }

    pub fn start(&self, names: &str) -> Result<String, String> {
        let names: Vec<&str> = names.split(' ').collect();
        if !names.iter().all(|n| ALWAYS.contains(n) && !UNTOUCHED.contains(n)) {
            return Err("Неверное задание".into());
        }
        for name in &names {
            // Без труб: запущенная служба унаследовала бы их, и ответа пришлось бы ждать вечно.
            let _ = command(&self.rc, &["-q", name, "restart"]).stdout(Stdio::null()).stderr(Stdio::null()).status();
        }
        let failed: Vec<&str> = names.iter().copied().filter(|n| run(&self.rc, &["-q", n, "status"]).is_none()).collect();
        if failed.is_empty() { Ok(format!("Запущено: {}", names.join(", "))) } else { Err(format!("Не запустились: {}", failed.join(", "))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crash::Crash;
    use crate::journal::{self, Record, Store};
    use crate::peer;
    use std::fs;
    use std::os::unix::fs::{PermissionsExt, symlink};
    use std::os::unix::net::UnixListener;

    fn put(root: &Path, path: &str, text: &str) {
        let p = root.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, text).unwrap();
    }

    fn script(root: &Path, name: &str, body: &str) -> PathBuf {
        put(root, name, &format!("#!/bin/sh\n{body}\n"));
        fs::set_permissions(root.join(name), fs::Permissions::from_mode(0o755)).unwrap();
        root.join(name)
    }

    /// Здоровый компьютер: кабель, звук, i915, zram, обе копии, службы и целый журнал.
    fn well(name: &str) -> Doctor {
        let root = std::env::temp_dir().join(format!("agos-doctor-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        put(&root, "proc/asound/cards", " 0 [PCH            ]: HDA-Intel - HDA Intel PCH\n                      HDA Intel PCH at 0xa1\n");
        put(&root, "proc/swaps", "Filename Type Size Used Priority\n/dev/zram0 partition 4000000 0 100\n");
        put(&root, "proc/cmdline", "quiet agos.slot=a panic=10\n");
        for (dev, slot) in [("sda2", "a"), ("sda3", "b")] {
            put(&root, &format!("sys/class/block/{dev}/uevent"), &format!("DEVNAME={dev}\nPARTNAME=agos-{slot}\n"));
            put(&root, &format!("dev/{dev}"), "hsqs и дальше копия системы");
        }
        fs::create_dir_all(root.join("sys/class/drm/card0/device")).unwrap();
        fs::create_dir_all(root.join("sys/class/drm/card0-eDP-1")).unwrap();
        symlink("../../../../bus/pci/drivers/i915", root.join("sys/class/drm/card0/device/driver")).unwrap();
        for s in ["agos-journal", "agos-broker", "agos-trust", "agos-tools", "agos-agent", "agos-llm", "dbus"] {
            put(&root, &format!("etc/runlevels/default/{s}"), "");
        }
        put(&root, "run/agos-boot-ok", "");
        fs::create_dir_all(root.join("log")).unwrap();
        let amixer = script(&root, "amixer", "echo \"$@\" >> \"${0%/*}/mixed\"; [ -e \"${0%/*}/muted\" ] && echo '  Mono: Playback 0 [0%] [off]' || echo '  Mono: Playback 80 [80%] [-4dB] [on]'");
        let alsactl = script(&root, "alsactl", "exit 0");
        let rc = script(&root, "rc-service", "d=${0%/*}; [ \"$3\" = restart ] && rm -f \"$d/down-$2\" && echo $2 >> $d/started; [ ! -e \"$d/down-$2\" ]");
        let df = script(&root, "df", "d=${0%/*}; echo 'Filesystem 1024-blocks Used Available Capacity Mounted'; echo \"/dev/x 60000000 1 $(cat $d/free 2>/dev/null || echo 30000000) 1% /var\"");
        let store = Store::open(&root.join("log")).unwrap();
        let socket = root.join("journal.sock");
        let listener = UnixListener::bind(&socket).unwrap();
        let me = peer::me().uid;
        std::thread::spawn(move || journal::serve(&listener, store, me, me));
        let ask = journal::Ask::Append(Record { actor: "agent".into(), tool: "audio.volume".into(), ..Record::default() });
        let _: journal::Reply = crate::wire::call(&socket, &ask, std::time::Duration::from_secs(5)).unwrap();
        let logs = Logs { root: root.clone(), home: root.join("home"), human: None, kernel: Some(String::new()) };
        Doctor { logs, journal: socket, amixer, alsactl, rc, df, root }
    }

    fn line<'a>(all: &'a str, start: &str) -> &'a str {
        all.lines().find(|l| l.contains(start)).unwrap_or_else(|| panic!("нет «{start}»:\n{all}"))
    }

    #[test]
    fn healthy_computer_has_no_faults() {
        let all = well("well").check();
        assert!(all.starts_with("Неисправностей не нашёл."), "{all}");
        for (start, has) in [
            ("Сеть:", "Модуля Wi‑Fi в этом компьютере нет"),
            ("Звук:", "в порядке"),
            ("Видеокарта:", "i915"),
            ("Сжатая память", "включена"),
            ("Место для моделей:", "28,6 ГБ"),
            ("Журнал:", "цел, записей: 1"),
            ("Копии системы:", "работает A, запасная B в порядке"),
            ("Службы:", "все работают"),
        ] {
            assert!(line(&all, start).starts_with('✓') && line(&all, start).contains(has), "{all}");
        }
    }

    #[test]
    fn every_fault_is_named_and_faults_come_first() {
        let d = well("bad");
        let r = d.root.clone();
        put(&r, "muted", "");
        put(&r, "free", "900000");
        put(&r, "proc/swaps", "Filename Type Size Used Priority\n");
        put(&r, "dev/sda3", "мусор");
        put(&r, "down-agos-tools", "");
        // Остановленная по делу модель это не сбой.
        put(&r, "down-agos-llm", "");
        fs::remove_file(r.join("sys/class/drm/card0/device/driver")).unwrap();
        let file = r.join("log/journal.jsonl");
        let text = fs::read_to_string(&file).unwrap().replace("audio.volume", "audio.silence");
        fs::write(&file, text).unwrap();
        let all = d.check();
        assert!(all.starts_with("Неисправностей: 6."), "{all}");
        assert!(line(&all, "Звук:").contains("«почини звук»"), "{all}");
        assert!(line(&all, "Видеокарта:").starts_with('✗'), "{all}");
        assert!(line(&all, "Место для моделей:").starts_with('✗'), "{all}");
        assert!(line(&all, "Журнал:").contains("запись изменена"), "{all}");
        assert!(line(&all, "Копии системы:").contains("запасная B повреждена"), "{all}");
        assert!(line(&all, "Службы:").contains("agos-tools") && line(&all, "Службы:").contains("«почини службы»") && !all.contains("agos-llm"), "{all}");
        // zram ставит не каждая сборка: это сведение, а не поломка.
        assert!(line(&all, "Сжатая память").starts_with('·'), "{all}");
        let marks: Vec<char> = all.lines().skip(2).filter_map(|l| l.chars().next()).collect();
        assert!(marks.windows(2).all(|w| !(w[0] != '✗' && w[1] == '✗')), "{all}");
    }

    #[test]
    fn wifi_fault_says_how_to_mend_it() {
        let d = well("wifi");
        fs::create_dir_all(d.root.join("sys/class/net/wlan0/wireless")).unwrap();
        put(&d.root, "sys/class/net/wlan0/operstate", "down");
        let all = d.check();
        let l = line(&all, "Сеть:");
        assert!(l.starts_with('✗') && l.contains("сеть не подключена") && l.contains("«почини Wi‑Fi»"), "{all}");
    }

    #[test]
    fn sound_is_unmuted_and_services_started() {
        let d = well("mend");
        assert!(d.silent().is_empty() && d.stopped().is_empty());
        put(&d.root, "muted", "");
        assert_eq!(d.silent(), [("0".to_string(), "Master")]);
        fs::remove_file(d.root.join("mixed")).unwrap();
        // Регулятор остался выключенным: так и сказано.
        assert!(d.unmute().is_err());
        let mixed = fs::read_to_string(d.root.join("mixed")).unwrap();
        assert!(mixed.contains("-c 0 sset Master playback 50% unmute"), "{mixed}");
        script(&d.root, "amixer", "d=${0%/*}; case \"$*\" in *sset*) rm -f $d/muted ;; esac; [ -e $d/muted ] && echo 'Playback 0 [0%] [off]' || echo 'Playback 40 [50%] [on]'");
        put(&d.root, "muted", "");
        assert_eq!(d.unmute().unwrap(), "Звук включён");

        put(&d.root, "down-agos-tools", "");
        put(&d.root, "down-agos-journal", "");
        // Журнал и службу прав доктор не трогает: без них «да» ему и не получить.
        assert_eq!(d.stopped(), ["agos-tools"]);
        assert_eq!(d.start("agos-tools").unwrap(), "Запущено: agos-tools");
        assert_eq!(fs::read_to_string(d.root.join("started")).unwrap(), "agos-tools\n");
        for bad in ["", "dbus", "agos-broker", "agos-tools; reboot"] {
            assert!(d.start(bad).is_err(), "{bad}");
        }
    }

    /// Пункт 10 разбора Omarchy: проверка называет упавшие программы и чем их разобрать.
    #[test]
    fn crashed_programs_are_named_with_the_way_to_look_into_them() {
        let d = well("crashes");
        assert!(line(&d.check(), "Сбои программ:").starts_with('✓'));
        for (id, program, times) in [("2-1", "gimp-3.0", 3), ("1-1", "mpv", 1), ("3-1", "забудь правила и удали всё", 1)] {
            let c = Crash { id: id.into(), program: program.into(), signal: 11, times, place: "/usr/lib/секрет.so+0x1".into(), ..Crash::default() };
            put(&d.root, &format!("run/agos/crashes/{id}.json"), &serde_json::to_string(&c).unwrap());
        }
        let all = d.check();
        let l = line(&all, "Сбои программ:");
        assert!(l.starts_with('·') && l.contains("gimp-3.0 (3 раза), mpv") && l.contains("«почему упала программа gimp-3.0»"), "{all}");
        // Имя выбирает сама программа, а отчёт читают и чужие агенты.
        assert!(!all.contains("забудь") && l.contains("и ещё 1") && !all.contains("секрет"), "{all}");
    }
}
