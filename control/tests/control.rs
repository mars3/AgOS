//! Три службы вместе через настоящие сокеты. Под одним пользователем: uid проверяется отдельно.

use agos_control::command::Shell;
use agos_control::journal::{self, Record, Store};
use agos_control::root::{self, Root};
use agos_control::service::{Answer, Ask, Card, Held, Reply, Say, Service, Show};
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
    let shell = Shell { bwrap: "/bin/false".into(), work: dir.clone(), ..Shell::default() };
    let tools = Tools { backlight: dir.join("light"), cards: dir.join("none"), amixer: dir.join("none"), notes: dir.join("Заметки"), search: dir.join("search"), apps: dir.join("apps"), shell, ..Tools::default() };
    let listen = |n: &str| UnixListener::bind(dir.join(n)).unwrap();
    let (j, t, a, h) = (listen("journal.sock"), listen("tools.sock"), listen("broker.sock"), listen("trust.sock"));
    let store = Store::open(&dir.join("journal")).unwrap();
    thread::spawn(move || journal::serve(&j, store, me, me));
    let (d, tools) = (listen("desk.sock"), Arc::new(tools));
    let screen = tools.clone();
    thread::spawn(move || screen.desk.serve(&d, me));
    let (p, own) = (listen("pilot.sock"), tools.clone());
    thread::spawn(move || own.pilot.serve(&p, me));
    thread::spawn(move || tools::serve(&t, &tools, me));
    let service = Service::new(dir.join("journal.sock"), dir.join("tools.sock"), dir.join("root.sock"), Duration::from_millis(patience));
    let (s1, s2) = (service.clone(), service.clone());
    thread::spawn(move || s1.serve_agent(&a, me));
    thread::spawn(move || s2.serve_trust(&h, me));
    Bench { dir, service }
}

fn ask(tool: &str, object: &str, text: &str) -> Ask {
    Ask { tool: tool.into(), object: object.into(), text: text.into(), reason: "сделай темнее".into(), ..Ask::default() }
}

/// То же от внешнего агента: у него вопрос остаётся и о мелком (ADR 0029).
fn outside(tool: &str, object: &str, text: &str) -> Ask {
    Ask { by: "DeepSeek".into(), ..ask(tool, object, text) }
}

struct Human {
    s: UnixStream,
    r: BufReader<UnixStream>,
}

impl Human {
    fn card(&mut self) -> Card {
        loop {
            if let Show::Card(Some(c)) = wire::receive(&mut self.r).unwrap() {
                return c;
            }
        }
    }
    fn say(&self, id: u64, yes: bool) {
        wire::send(&self.s, &Say::Answer(Answer { id, yes })).unwrap();
    }
    /// Следующее изменение списка действующих прав.
    fn held(&mut self) -> Vec<Held> {
        loop {
            if let Show::Held { held } = wire::receive(&mut self.r).unwrap() {
                return held;
            }
        }
    }
    fn revoke(&self, revoke: u64) {
        wire::send(&self.s, &Say::Revoke { revoke }).unwrap();
    }
    fn lock(&self, locked: bool) {
        wire::send(&self.s, &Say::Lock { locked }).unwrap();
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
    screen(b, "desk.sock")
}

fn screen(b: &Bench, socket: &str) -> Arc<std::sync::Mutex<Vec<String>>> {
    let done = Arc::new(std::sync::Mutex::new(vec![]));
    let (s, log) = (UnixStream::connect(b.dir.join(socket)).unwrap(), done.clone());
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
fn plain_buttons_press_at_once_and_serious_ones_wait_for_yes() {
    let b = bench("press", 5000);
    let done = desk(&b);
    let mut h = b.human();
    assert!(matches!(b.agent(ask("window.follow", "новости", "")).join().unwrap(), Reply::Done { .. }));
    assert_eq!(done.lock().unwrap().split_off(0), ["press\tagos-browser#2"]);
    assert!(matches!(b.agent(ask("window.follow", "найти", "")).join().unwrap(), Reply::Done { .. }));
    assert_eq!(done.lock().unwrap().split_off(0), ["press\tagos-browser#1"]);
    // Важное слово, согласие или одни значки: решает человек, даже если просили только перейти.
    for name in ["Удалить письмо", "Оплатить", "Да", "✓"] {
        let work = b.agent(ask("window.follow", name, ""));
        let card = h.card();
        assert_eq!(card.what, "Нажать важную кнопку");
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

/// Решение Марса, ADR 0029: мелкое свой ИИ делает сам, но журнал и отмена остаются.
#[test]
fn small_things_are_done_at_once_and_stay_in_the_journal() {
    let b = bench("small", 5000);
    assert_eq!(b.agent(ask("display.brightness", "-40", "")).join().unwrap(), Reply::Done { said: "Яркость теперь 30 %".into(), undoable: true });
    assert!(matches!(b.agent(ask("notes.create", "", "купить молоко")).join().unwrap(), Reply::Done { undoable: true, .. }));
    for _ in 0..2 {
        assert!(matches!(b.agent(ask("journal.undo", "", "")).join().unwrap(), Reply::Done { .. }));
    }
    assert_eq!(b.light(), "70");
    let r = b.records();
    assert_eq!(r.iter().filter(|r| r.decision.as_deref() == Some("allowed") && r.confirmed_by.is_none()).count(), 4);
    assert!(r.iter().all(|r| r.decision.as_deref() != Some("waiting")), "лишний вопрос");
    assert!(!b.journal().contains("молоко"));
}

#[test]
fn nothing_changes_before_yes_and_undo_brings_it_back() {
    let b = bench("yes", 5000);
    let mut h = b.human();
    let work = b.agent(outside("display.brightness", "-40", ""));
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

    let work = b.agent(outside("journal.undo", "", ""));
    let card = h.card();
    assert_eq!(card.details, "Убрать это изменение. Яркость экрана: сейчас 70 %, станет 30 %");
    h.say(card.id, true);
    assert_eq!(work.join().unwrap(), Reply::Done { said: "Яркость теперь 70 %".into(), undoable: false });
    assert_eq!(b.light(), "70");
    assert_eq!(b.agent(outside("journal.undo", "", "")).join().unwrap(), Reply::Denied("Отменять нечего".into()));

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
    let work = b.agent(outside("display.brightness", "10", ""));
    let id = h.card().id;
    h.say(id, false);
    assert_eq!(work.join().unwrap(), Reply::Denied("Человек отказал".into()));

    let work = b.agent(outside("display.brightness", "10", ""));
    let late = h.card().id;
    assert_eq!(work.join().unwrap(), Reply::Denied("Человек не ответил".into()));
    h.say(late, true);

    let s = UnixStream::connect(b.dir.join("broker.sock")).unwrap();
    wire::send(&s, &outside("display.brightness", "10", "")).unwrap();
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
    let a = Ask { reason: "запиши пароль hunter2".into(), ..outside("notes.create", "hunter2", "Пароль: hunter2") };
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
    let work = b.agent(outside("display.brightness", "10", ""));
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
    let work = b.agent(outside("display.brightness", "10", ""));
    let id = h.card().id;
    let seen = RefCell::new(0);
    let second = b.service.handle(&outside("display.brightness", "20", ""), |_| { *seen.borrow_mut() += 1; Ok(()) }, || false);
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

#[test]
fn outside_agent_is_named_and_gets_only_its_list() {
    let b = bench("outside", 5000);
    let mut h = b.human();
    let from = |tool: &str, object: &str| Ask { by: "DeepSeek".into(), ..ask(tool, object, "") };
    // Кому ушёл вопрос, видно в журнале. Экран человека об этом не спрашивает: отправил он сам.
    assert!(matches!(b.agent(from("cloud.send", "deepseek/deepseek-chat")).join().unwrap(), Reply::Done { .. }));
    let work = b.agent(from("display.brightness", "50"));
    let card = h.card();
    assert_eq!(card.by, "DeepSeek");
    h.say(card.id, true);
    assert!(matches!(work.join().unwrap(), Reply::Done { .. }));
    for tool in ["journal.read", "files.list", "scene.switch", "app.open", "system.reboot"] {
        assert!(matches!(b.agent(from(tool, "x")).join().unwrap(), Reply::Denied(_)), "{tool}");
    }
    assert!(matches!(b.agent(from("cloud.send", "a\nb")).join().unwrap(), Reply::Denied(_)));
    // Команду человек видит целиком, в журнал идёт только имя программы.
    let work = b.agent(Ask { text: "ls -la тайна".into(), ..from("cli.run", "") });
    let card = h.card();
    assert_eq!((card.text.as_str(), card.reversible), ("ls -la тайна", false));
    h.say(card.id, true);
    assert!(matches!(work.join().unwrap(), Reply::Done { .. }));
    assert!(b.records().iter().any(|r| r.tool == "cli.run" && r.object == "ls") && !format!("{:?}", b.records()).contains("тайна"));
    assert!(matches!(b.agent(ask("cli.run", "", "ls")).join().unwrap(), Reply::Denied(_)), "своему ИИ команды не даны");
    let r = b.records();
    assert_eq!((r[0].tool.as_str(), r[0].object.as_str(), r[0].note.as_str(), r[0].actor.as_str()), ("cloud.send", "deepseek/deepseek-chat", "DeepSeek", "human"));
    assert_eq!(r.iter().find(|r| r.result.is_some()).unwrap().note, "DeepSeek");
}

/// Марс разрешил подключённым агентам мелкое и команды насовсем (ADR 0030).
#[test]
fn trusted_agent_does_small_things_alone() {
    let b = bench("trusted", 300);
    let from = |tool: &str, object: &str, text: &str| Ask { by: "DeepSeek".into(), trusted: true, ..ask(tool, object, text) };
    let _h = b.human();
    for a in [from("display.brightness", "50", ""), from("cli.run", "", "ls"), from("journal.undo", "", "")] {
        assert!(matches!(b.agent(a.clone()).join().unwrap(), Reply::Done { .. }), "{a:?}");
    }
    let r = b.records();
    assert!(r.iter().filter(|r| r.decision.is_some()).all(|r| r.confirmed_by.is_none() && r.note == "DeepSeek" || r.actor != "agos-tools"));
    assert!(r.iter().any(|r| r.tool == "cli.run" && r.result.as_deref() == Some("ok") && r.note == "DeepSeek"), "в журнале видно, кто это сделал");
    // Чужой сервер спрашивает и у доверенного, а список дел прежний.
    assert!(matches!(b.agent(from("app.open", "x", "")).join().unwrap(), Reply::Denied(_)));
    // Без имени пометка ничего не даёт: своему ИИ команды по-прежнему не даны.
    assert!(matches!(b.agent(Ask { trusted: true, ..ask("cli.run", "", "ls") }).join().unwrap(), Reply::Denied(_)));
}

/// Своему ИИ доступно всё (ADR 0038): файлы и запертые команды сразу, система после одного «да» на просьбу.
#[test]
fn own_agent_reaches_everything_with_one_yes_for_a_task() {
    let b = bench("root", 5000);
    let home = b.dir.join("home");
    fs::create_dir_all(home.join("ИИ")).unwrap();
    let l = UnixListener::bind(b.dir.join("root.sock")).unwrap();
    let hands = Root { home: home.clone(), program: "/bin/echo".into(), ..Root::default() };
    thread::spawn(move || root::serve(hands, &l, peer::me().uid));
    let of = |task: u64, tool: &str, object: &str, text: &str| Ask { task, ..ask(tool, object, text) };
    let mut h = b.human();
    let Reply::Done { said, undoable: true } = b.agent(of(1, "disk.write", "дела.txt", "секрет")).join().unwrap() else { panic!() };
    assert_eq!(said, "Создан файл ~/ИИ/дела.txt");
    assert!(matches!(b.agent(of(1, "disk.read", "дела.txt", "")).join().unwrap(), Reply::Done { said, .. } if said.contains("секрет")));
    let first = b.agent(of(1, "program.install", "mpv", ""));
    let card = h.card();
    assert!(card.details.contains("остальные системные шаги этой просьбы"));
    // Пока человек думает и пока дело идёт, ничего лишнего не случилось.
    h.say(card.id, true);
    assert!(matches!(first.join().unwrap(), Reply::Done { said, .. } if said == "add mpv"));
    assert!(matches!(b.agent(of(1, "disk.trash", "дела.txt", "")).join().unwrap(), Reply::Done { undoable: true, .. }));
    assert!(!home.join("ИИ/дела.txt").exists());
    // Отменить корзину: тот же путь, что у всех дел.
    let undo = b.agent(of(1, "journal.undo", "", ""));
    let card = h.card();
    h.say(card.id, true);
    assert!(matches!(undo.join().unwrap(), Reply::Done { .. }));
    assert!(home.join("ИИ/дела.txt").exists());
    // Следующая просьба спрашивает заново, и «нет» ничего не меняет.
    // Команда от root спрашивает один раз после запуска, дальше идёт сразу (ADR 0066).
    let root = b.agent(of(2, "system.run", "", "echo ядро"));
    let card = h.card();
    assert_eq!((card.text.as_str(), card.reversible), ("echo ядро", false));
    assert!(card.details.contains("до выключения"));
    h.say(card.id, true);
    assert!(matches!(root.join().unwrap(), Reply::Done { said, .. } if said == "ядро\n"));
    assert!(matches!(b.agent(of(3, "system.run", "", "echo снова")).join().unwrap(), Reply::Done { said, .. } if said == "снова\n"));
    let next = b.agent(of(4, "program.remove", "mpv", ""));
    let card = h.card();
    h.say(card.id, false);
    assert!(matches!(next.join().unwrap(), Reply::Denied(_)));
    // Внешнему агенту из рук даны команда от root и установка, та с вопросом.
    assert!(matches!(b.agent(outside("system.run", "", "echo чужой")).join().unwrap(), Reply::Done { said, .. } if said == "чужой\n"));
    for tool in ["disk.read", "disk.write", "shell.run"] {
        assert!(matches!(b.agent(outside(tool, "дела.txt", "x")).join().unwrap(), Reply::Denied(_)), "{tool}");
    }
    let work = b.agent(outside("program.install", "mpv", ""));
    let card = h.card();
    assert_eq!((card.by.as_str(), card.details.as_str()), ("DeepSeek", "Установить: mpv"));
    h.say(card.id, true);
    assert!(matches!(work.join().unwrap(), Reply::Done { .. }));
    // В журнале видно, какие программы запускались, но не слова и не команды.
    let journal = b.journal();
    assert!(journal.contains("\"object\":\"echo\"") && journal.contains("Разрешено вместе со всем делом"));
    assert!(!journal.contains("секрет") && !journal.contains("ядро"), "{journal}");
}

/// Долгая команда не мешает остальному и останавливается, когда человек закрыл ответ.
#[test]
fn long_work_does_not_hold_the_rest() {
    let b = bench("long", 5000);
    let l = UnixListener::bind(b.dir.join("root.sock")).unwrap();
    fs::create_dir_all(b.dir.join("home/ИИ")).unwrap();
    let hands = Root { home: b.dir.join("home"), ..Root::default() };
    thread::spawn(move || root::serve(hands, &l, peer::me().uid));
    let mut h = b.human();
    let s = UnixStream::connect(b.dir.join("broker.sock")).unwrap();
    wire::send(&s, &ask("system.run", "", "touch начало; sleep 3; touch конец")).unwrap();
    let card = h.card();
    h.say(card.id, true);
    thread::sleep(Duration::from_millis(500));
    assert!(matches!(b.agent(ask("display.brightness", "30", "")).join().unwrap(), Reply::Done { .. }));
    drop(s);
    thread::sleep(Duration::from_secs(4));
    assert!(b.dir.join("home/ИИ/начало").exists() && !b.dir.join("home/ИИ/конец").exists());
}

/// Доктор через настоящие службы: проверка без вопроса и для программы через MCP, починка после «да» (ADR 0061).
#[test]
fn doctor_checks_at_once_and_mends_after_yes() {
    let b = bench("doctor", 5000);
    let system = b.dir.join("system");
    let put = |path: &str, text: &str| {
        let p = system.join(path);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(&p, text).unwrap();
        fs::set_permissions(p, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    };
    put("proc/asound/cards", " 0 [PCH]: HDA-Intel\n");
    put("usr/bin/amixer", "#!/bin/sh\nd=${0%/*}; case \"$*\" in *sset*) : > $d/on ;; esac; [ -e $d/on ] && echo 'Playback 40 [50%] [on]' || echo 'Playback 0 [0%] [off]'\n");
    let l = UnixListener::bind(b.dir.join("root.sock")).unwrap();
    let hands = Root { home: b.dir.join("home"), system: system.clone(), ..Root::default() };
    thread::spawn(move || root::serve(hands, &l, peer::me().uid));
    let mut h = b.human();
    let Reply::Done { said, undoable: false } = b.agent(outside("system.doctor.check", "", "")).join().unwrap() else { panic!() };
    assert!(said.contains("✗ Звук: выключен"), "{said}");
    let no = b.agent(outside("system.doctor.sound", "", ""));
    let card = h.card();
    assert_eq!((card.what.as_str(), card.by.as_str()), ("Включить звук", "DeepSeek"));
    assert!(card.details.contains("50 %"), "{}", card.details);
    h.say(card.id, false);
    assert!(matches!(no.join().unwrap(), Reply::Denied(_)));
    assert!(!system.join("usr/bin/on").exists(), "после отказа ничего не меняется");
    let yes = b.agent(ask("system.doctor.sound", "", ""));
    let card = h.card();
    h.say(card.id, true);
    assert!(matches!(yes.join().unwrap(), Reply::Done { said, .. } if said == "Звук включён"));
    // Чинить нечего: человека не спрашивают.
    assert!(matches!(b.agent(ask("system.doctor.sound", "", "")).join().unwrap(), Reply::Denied(why) if why.contains("нечего")));
    assert!(matches!(b.agent(ask("system.doctor.services", "", "")).join().unwrap(), Reply::Denied(why) if why.contains("работают")));
    assert!(b.journal().contains("system.doctor.sound"));
}

/// Пункт 11 разбора Omarchy через настоящие сокеты: вопрос, заданный до блокировки, не нажимается.
#[test]
fn lock_withdraws_the_question_and_old_yes_does_nothing() {
    let b = bench("lock", 5000);
    let mut h = b.human();
    let work = b.agent(outside("display.brightness", "10", ""));
    let old = h.card().id;
    h.lock(true);
    assert_eq!(work.join().unwrap(), Reply::Denied("Вопрос снят: экран заблокировали или право отозвали. Спросите ещё раз".into()));
    assert_eq!(wire::receive::<Show>(&mut h.r).unwrap(), Show::Card(None));
    // Пока экран заблокирован, новые вопросы не задаются.
    assert_eq!(b.agent(outside("display.brightness", "10", "")).join().unwrap(), Reply::Denied("Экран заблокирован. Спросите после разблокировки".into()));
    h.lock(false);
    h.say(old, true);
    thread::sleep(Duration::from_millis(300));
    assert_eq!(b.light(), "70");
    let work = b.agent(outside("display.brightness", "10", ""));
    let fresh = h.card().id;
    assert_ne!(fresh, old);
    h.say(fresh, true);
    assert!(matches!(work.join().unwrap(), Reply::Done { .. }));
}

/// Пункт 12: «одно да» видно на экране доверия, отзывается касанием и кончается вместе с просьбой.
#[test]
fn standing_right_is_shown_revoked_by_touch_and_ends_with_the_task() {
    let b = bench("held", 5000);
    fs::create_dir_all(b.dir.join("home/ИИ")).unwrap();
    let l = UnixListener::bind(b.dir.join("root.sock")).unwrap();
    let hands = Root { home: b.dir.join("home"), program: "/bin/echo".into(), ..Root::default() };
    thread::spawn(move || root::serve(hands, &l, peer::me().uid));
    let of = |task: u64, tool: &str, object: &str| Ask { task, ..ask(tool, object, "") };
    let mut h = b.human();
    let first = b.agent(of(1, "program.install", "mpv"));
    let id = h.card().id;
    h.say(id, true);
    let held = h.held();
    assert_eq!(held.iter().map(|g| (g.id, g.what.as_str())).collect::<Vec<_>>(), [(0, "Системные шаги без вопросов, пока идёт эта просьба")]);
    assert!(matches!(first.join().unwrap(), Reply::Done { .. }));
    h.revoke(0);
    assert!(h.held().is_empty());
    // После отзыва тот же шаг той же просьбы снова спрашивает.
    let again = b.agent(of(1, "program.install", "mpv"));
    let id = h.card().id;
    h.say(id, true);
    assert_eq!(h.held().len(), 1);
    assert!(matches!(again.join().unwrap(), Reply::Done { .. }));
    // Чужой номер задачи ничего не снимает, свой снимает.
    b.agent(of(2, "task.done", "")).join().unwrap();
    b.agent(of(1, "task.done", "")).join().unwrap();
    assert!(h.held().is_empty());
    // Внешнему агенту это не дано.
    assert!(matches!(b.agent(Ask { task: 1, ..outside("task.done", "", "") }).join().unwrap(), Reply::Denied(_)));
}

#[test]
fn the_agents_own_desktop_never_reaches_the_screen_of_the_person() {
    let b = bench("pilot", 5000);
    let (theirs, own) = (desk(&b), screen(&b, "pilot.sock"));
    let mut h = b.human();
    assert!(matches!(b.agent(ask("desk.open", "example.org/a?q=secret", "")).join().unwrap(), Reply::Done { .. }));
    assert!(matches!(b.agent(ask("desk.follow", "новости", "")).join().unwrap(), Reply::Done { .. }));
    assert!(matches!(b.agent(ask("desk.type", "Тема", "привет")).join().unwrap(), Reply::Done { .. }));
    assert_eq!(own.lock().unwrap().split_off(0), ["open\tagos-browser\thttps://example.org/a?q=secret", "press\tagos-browser#2", "write\tagos-browser#3\tпривет"]);
    // Важная кнопка ждёт «да» и на своём столе агента.
    let pressing = b.agent(ask("desk.follow", "удалить письмо", ""));
    let card = h.card();
    assert!(card.details.contains("на столе агента"), "{}", card.details);
    h.say(card.id, false);
    assert!(matches!(pressing.join().unwrap(), Reply::Denied(_)));
    assert!(own.lock().unwrap().is_empty() && theirs.lock().unwrap().is_empty());
    // В журнал идёт имя сайта, а не адрес со словами.
    assert!(!b.journal().contains("secret"));
}
