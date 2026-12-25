//! Три службы вместе через настоящие сокеты. Под одним пользователем: uid проверяется отдельно.

use agos_control::journal::{self, Record, Store};
use agos_control::service::{Answer, Ask, Card, Reply, Service};
use agos_control::tools::{self, Tools};
use agos_control::{peer, wire};
use std::cell::RefCell;
use std::io::{BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use std::{fs, thread};

struct Bench {
    dir: PathBuf,
    service: Arc<Service>,
}

fn bench(name: &str, patience: u64) -> Bench {
    let dir = std::env::temp_dir().join(format!("agos-control-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    for d in ["Заметки", "journal", "light/panel"] {
        fs::create_dir_all(dir.join(d)).unwrap();
    }
    fs::write(dir.join("light/panel/brightness"), "70").unwrap();
    fs::write(dir.join("light/panel/max_brightness"), "100").unwrap();
    let me = peer::me().uid;
    let tools = Tools { backlight: dir.join("light"), cards: dir.join("none"), amixer: dir.join("none"), notes: dir.join("Заметки"), search: dir.join("search"), apps: dir.join("apps"), ..Tools::default() };
    let listen = |n: &str| UnixListener::bind(dir.join(n)).unwrap();
    let (j, t, a, h) = (listen("journal.sock"), listen("tools.sock"), listen("broker.sock"), listen("trust.sock"));
    let store = Store::open(&dir.join("journal")).unwrap();
    thread::spawn(move || journal::serve(&j, store, me, me));
    let (d, tools) = (listen("desk.sock"), Arc::new(tools));
    let screen = tools.clone();
    thread::spawn(move || screen.desk.serve(&d, me));
    thread::spawn(move || tools::serve(&t, &tools, me));
    let service = Service::new(dir.join("journal.sock"), dir.join("tools.sock"), Duration::from_millis(patience));
    let (s1, s2) = (service.clone(), service.clone());
    thread::spawn(move || s1.serve_agent(&a, me));
    thread::spawn(move || s2.serve_trust(&h, me));
    Bench { dir, service }
}

fn ask(tool: &str, object: &str, text: &str) -> Ask {
    Ask { tool: tool.into(), object: object.into(), text: text.into(), reason: "сделай темнее".into() }
}

struct Human {
    s: UnixStream,
    r: BufReader<UnixStream>,
}

impl Human {
    fn card(&mut self) -> Card {
        loop {
            if let Some(c) = wire::receive::<Option<Card>>(&mut self.r).unwrap() {
                return c;
            }
        }
    }
    fn say(&self, id: u64, yes: bool) {
        wire::send(&self.s, &Answer { id, yes }).unwrap();
    }
}

impl Bench {
    fn human(&self) -> Human {
        let s = UnixStream::connect(self.dir.join("trust.sock")).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        Human { r: BufReader::new(s.try_clone().unwrap()), s }
    }
    /// Просьба по сокету. Возвращает последний ответ.
    fn agent(&self, a: Ask) -> thread::JoinHandle<Reply> {
        let s = UnixStream::connect(self.dir.join("broker.sock")).unwrap();
        thread::spawn(move || {
            wire::send(&s, &a).unwrap();
            let mut r = BufReader::new(s);
            loop {
                match wire::receive(&mut r).unwrap() {
                    Reply::Waiting { .. } => {}
                    end => return end,
                }
            }
        })
    }
    fn light(&self) -> String {
        fs::read_to_string(self.dir.join("light/panel/brightness")).unwrap()
    }
    fn journal(&self) -> String {
        fs::read_to_string(self.dir.join("journal/journal.jsonl")).unwrap()
    }
    fn records(&self) -> Vec<Record> {
        let ask = journal::Ask::Tail(100);
        match wire::call(&self.dir.join("journal.sock"), &ask, Duration::from_secs(5)).unwrap() {
            journal::Reply::Entries(e) => e.into_iter().map(|e| e.record).collect(),
            r => panic!("{r:?}"),
        }
    }
}

/// Экран человека: на странице ссылка «Новости», ссылка «Удалить письмо» и кнопка «Найти».
fn desk(b: &Bench) -> Arc<std::sync::Mutex<Vec<String>>> {
    let done = Arc::new(std::sync::Mutex::new(vec![]));
    let (s, log) = (UnixStream::connect(b.dir.join("desk.sock")).unwrap(), done.clone());
    thread::spawn(move || {
        for line in std::io::BufRead::lines(BufReader::new(&s)) {
            let line = line.unwrap();
            let said = match line.split('\t').collect::<Vec<_>>()[..] {
                ["find", "найти"] => "agos-browser#1\tpress\tНайти",
                ["find", what] => &format!("agos-browser#2\tgo\t{what}"),
                ["field", _] => "agos-browser#3\tТема",
                ["active"] => "agos-browser",
                _ => {
                    log.lock().unwrap().push(line.clone());
                    "Тема"
                }
            };
            writeln!(&s, "ok\t{said}").unwrap();
        }
    });
    thread::sleep(Duration::from_millis(200));
    done
}

#[test]
fn links_open_at_once_and_buttons_wait_for_yes() {
    let b = bench("press", 5000);
    let done = desk(&b);
    let mut h = b.human();
    assert!(matches!(b.agent(ask("window.follow", "новости", "")).join().unwrap(), Reply::Done { .. }));
    assert_eq!(done.lock().unwrap().split_off(0), ["press\tagos-browser#2"]);
    // Просили перейти, а там кнопка или опасное слово: решает уже человек.
    for (said, name) in [("найти", "Найти"), ("Удалить письмо", "Удалить письмо")] {
        let work = b.agent(ask("window.follow", said, ""));
        let card = h.card();
        assert_eq!(card.what, "Нажать кнопку");
        assert!(card.details.contains(name), "{}", card.details);
        assert!(done.lock().unwrap().is_empty(), "нажато до ответа");
        h.say(card.id, false);
        assert!(matches!(work.join().unwrap(), Reply::Denied(_)));
        assert!(done.lock().unwrap().is_empty(), "нажато после отказа");
    }
    // Слова человека и названия с чужой страницы в журнал не попадают.
    b.agent(ask("window.type", "тема", "личное письмо")).join().unwrap();
    assert_eq!(done.lock().unwrap().split_off(0), ["write\tagos-browser#3\tличное письмо"]);
    let journal = b.journal();
    assert!(journal.contains("window.press") && !journal.contains("личное") && !journal.contains("Удалить"), "{journal}");
}

#[test]
fn nothing_changes_before_yes_and_undo_brings_it_back() {
    let b = bench("yes", 5000);
    let mut h = b.human();
    let work = b.agent(ask("display.brightness", "-40", ""));
    let card = h.card();
    assert_eq!((card.what.as_str(), card.details.as_str(), card.reason.as_str(), card.reversible), ("Изменить яркость", "Яркость экрана: сейчас 70 %, станет 30 %", "сделай темнее", true));
    assert_eq!(b.light(), "70");
    // Ответ на другой вопрос ничего не решает.
    h.say(card.id + 1, true);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(b.light(), "70");
    h.say(card.id, true);
    assert_eq!(work.join().unwrap(), Reply::Done { said: "Яркость теперь 30 %".into(), undoable: true });
    assert_eq!(b.light(), "30");

    let work = b.agent(ask("journal.undo", "", ""));
    let card = h.card();
    assert_eq!(card.details, "Убрать это изменение. Яркость экрана: сейчас 70 %, станет 30 %");
    h.say(card.id, true);
    assert_eq!(work.join().unwrap(), Reply::Done { said: "Яркость теперь 70 %".into(), undoable: false });
    assert_eq!(b.light(), "70");
    assert_eq!(b.agent(ask("journal.undo", "", "")).join().unwrap(), Reply::Denied("Отменять нечего".into()));

    let r = b.records();
    let (d, res): (Vec<_>, Vec<_>) = (r.iter().filter_map(|r| r.decision.as_deref()).collect(), r.iter().filter_map(|r| r.result.as_deref()).collect());
    assert_eq!((d, res), (vec!["waiting", "allowed", "waiting", "allowed", "denied"], vec!["ok", "ok"]));
    assert_eq!(r[1].confirmed_by.as_deref(), Some("human:touch"));
    assert_eq!(r[2].undo.as_ref().unwrap().object, "70");
    let Reply::Done { said, .. } = b.agent(ask("journal.read", "", "")).join().unwrap() else { panic!() };
    assert!(said.contains("Изменить яркость: сделано"), "{said}");
}

#[test]
fn no_and_silence_and_leaving_change_nothing() {
    let b = bench("no", 700);
    let mut h = b.human();
    let work = b.agent(ask("display.brightness", "10", ""));
    let id = h.card().id;
    h.say(id, false);
    assert_eq!(work.join().unwrap(), Reply::Denied("Человек отказал".into()));

    let work = b.agent(ask("display.brightness", "10", ""));
    let late = h.card().id;
    assert_eq!(work.join().unwrap(), Reply::Denied("Человек не ответил".into()));
    h.say(late, true);

    let s = UnixStream::connect(b.dir.join("broker.sock")).unwrap();
    wire::send(&s, &ask("display.brightness", "10", "")).unwrap();
    let left = h.card().id;
    drop(s);
    assert_eq!(wire::receive::<Option<Card>>(&mut h.r).unwrap(), None);
    h.say(left, true);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(b.light(), "70");
    assert_eq!(b.records().last().unwrap().note, "Просьбу отозвали");
}

#[test]
fn forbidden_things_do_not_reach_the_human() {
    let b = bench("forbidden", 5000);
    for tool in ["security.disable_journal", "permissions.grant", "shell.run", "phone.call", "system.reboot", "files.delete", "case.create", ""] {
        let a = b.agent(ask(tool, "/home/agos/x", "")).join().unwrap();
        assert!(matches!(a, Reply::Denied(_)), "{tool}: {a:?}");
    }
    let r = b.records();
    assert_eq!(r.len(), 8);
    assert!(r.iter().all(|r| r.decision.as_deref() == Some("denied")));
}

#[test]
fn secret_in_a_note_stays_out_of_the_journal() {
    let b = bench("secret", 5000);
    let mut h = b.human();
    let a = Ask { reason: "запиши пароль hunter2".into(), ..ask("notes.create", "hunter2", "Пароль: hunter2") };
    let work = b.agent(a);
    let card = h.card();
    assert_eq!(card.text, "Пароль: hunter2");
    h.say(card.id, true);
    assert!(matches!(work.join().unwrap(), Reply::Done { undoable: true, .. }));
    b.agent(Ask { tool: "hunter2".repeat(20), object: "hunter2".into(), ..Ask::default() }).join().unwrap();
    let j = b.journal();
    assert!(j.lines().count() == 4 && !j.contains("hunter2"), "{j}");
}

#[test]
fn without_a_journal_nothing_is_done() {
    let b = bench("nojournal", 5000);
    fs::remove_file(b.dir.join("journal.sock")).unwrap();
    let a = b.agent(ask("display.brightness", "10", "")).join().unwrap();
    assert!(matches!(&a, Reply::Denied(w) if w.contains("Журнал не отвечает")), "{a:?}");
    assert_eq!(b.light(), "70");
}

#[test]
fn journal_lost_while_the_question_was_open() {
    let b = bench("lost", 5000);
    let mut h = b.human();
    let work = b.agent(ask("display.brightness", "10", ""));
    let id = h.card().id;
    fs::remove_file(b.dir.join("journal.sock")).unwrap();
    h.say(id, true);
    assert!(matches!(work.join().unwrap(), Reply::Denied(_)));
    assert_eq!(b.light(), "70");
}

#[test]
fn one_question_at_a_time() {
    let b = bench("one", 5000);
    let mut h = b.human();
    let work = b.agent(ask("display.brightness", "10", ""));
    let id = h.card().id;
    let seen = RefCell::new(0);
    let second = b.service.handle(&ask("display.brightness", "20", ""), |_| { *seen.borrow_mut() += 1; Ok(()) }, || false);
    assert!(matches!(second, Reply::Denied(_)) && *seen.borrow() == 0);
    h.say(id, false);
    work.join().unwrap();
}

#[test]
fn rubbish_from_the_agent_does_not_stop_the_service() {
    let b = bench("rubbish", 5000);
    for line in ["\n", "{}{}\n", "{\"tool\":1}\n", "{\"tool\":\"system.info\",\"actor\":\"human\"}\n", "нет конца"] {
        UnixStream::connect(b.dir.join("broker.sock")).unwrap().write_all(line.as_bytes()).unwrap();
    }
    let Reply::Done { said, undoable: false } = b.agent(ask("system.info", "", "")).join().unwrap() else { panic!() };
    assert!(said.starts_with("Оперативная память:"), "{said}");
}
