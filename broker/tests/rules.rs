//! Правила прав. Первая часть перенесена из orbitd/tests/broker.rs прототипа 0.3, вторая — из концепции 1.1.
use agos_broker::{registry::{Need, TOOLS}, *};

#[derive(Default)]
struct Mem {
    log: Vec<Entry>,
    broken: bool,
}
impl Journal for Mem {
    fn append(&mut self, e: Entry) -> Result<u64, String> {
        if self.broken {
            return Err("диск полон".into());
        }
        self.log.push(e);
        Ok(self.log.len() as u64)
    }
}

type B = Broker<Mem>;
const K: &str = "remont";
const DIR: &str = "/home/user/Дела/Ремонт";
const FILE: &str = "/home/user/Дела/Ремонт/расходы.csv";
const NOW: u64 = 1_000;

fn broker() -> B {
    let mut b = Broker::new(Mem::default());
    b.open_case(K).unwrap();
    b
}
fn right(tools: &[&str], scope: Scope) -> Right {
    Right { case: K.into(), tools: tools.iter().map(|t| t.to_string()).collect(), scope, limit: None, expires: None }
}
fn folder(tools: &[&str]) -> Right {
    right(tools, Scope::Folder(DIR.into()))
}
fn budget(limit: u64) -> Right {
    Right { limit: Some(limit), ..right(&["files.create"], Scope::Object(FILE.into())) }
}
fn req(tool: &str, object: &str) -> Request {
    Request { case: Some(K.into()), tool: tool.into(), object: object.into(), ..Default::default() }
}
fn bare(tool: &str, object: &str) -> Request {
    Request { case: None, ..req(tool, object) }
}
fn agent(b: &mut B, r: Request) -> Decision {
    b.submit(Actor::Agent, r, Facts::default(), NOW).unwrap()
}
fn module(b: &mut B, r: Request) -> Decision {
    b.submit(Actor::Module, r, Facts::default(), NOW).unwrap()
}
fn sms(b: &mut B) -> Decision {
    b.submit(Actor::Agent, req("phone.sms", "+77010000000"), Facts { text: "Плитку привезут в пятницу".into(), touches_others: true, ..Default::default() }, NOW).unwrap()
}
fn pay(b: &mut B, amount: u64) -> Decision {
    b.submit(Actor::Agent, req("files.create", FILE), Facts { amount: Some(amount), ..Default::default() }, NOW).unwrap()
}
fn q(d: Decision) -> Question {
    match d {
        Decision::Ask(q) => *q,
        d => panic!("{d:?}"),
    }
}
fn allowed(d: Decision) -> u64 {
    match d {
        Decision::Allowed { journal_id, .. } => journal_id,
        d => panic!("{d:?}"),
    }
}
fn denied(d: Decision) -> bool {
    matches!(d, Decision::Denied { .. })
}
fn yes(b: &mut B, id: u64) -> Decision {
    b.resolve(id, true, Input::Touch, NOW).unwrap()
}
/// Человек подтвердил, инструмент выполнил и сообщил, как отменить.
fn done(b: &mut B, d: Decision) -> u64 {
    let id = q(d).id;
    let j = allowed(yes(b, id));
    b.report(j, true, Some(Inverse { tool: "files.delete".into(), object: FILE.into() })).unwrap();
    j
}
fn spent(b: &B) -> u64 {
    b.grants(K).next().unwrap().spent
}

// ---------- из прототипа 0.3 ----------

#[test]
fn undo_returns_money_to_the_right_and_works_once() {
    let mut b = broker();
    b.grant(budget(800_000)).unwrap();
    let d = pay(&mut b, 224_000);
    done(&mut b, d);
    let d = pay(&mut b, 80_000);
    let j = done(&mut b, d);
    assert_eq!(spent(&b), 304_000);
    let Decision::Allowed { journal_id, inverse } = b.undo(j).unwrap() else { panic!() };
    assert_eq!(inverse.unwrap().tool, "files.delete");
    assert!(b.undo(j).is_err(), "пока отмена идёт, второй быть не может");
    b.report(journal_id, true, None).unwrap();
    assert_eq!(spent(&b), 224_000);
    assert!(b.undo(j).is_err(), "дважды отменить нельзя");
    assert!(b.undo(journal_id).is_err(), "отмена сама не отменяется");
}

#[test]
fn sms_always_asks_and_fires_once() {
    let mut b = broker();
    b.grant(right(&["phone.sms"], Scope::Object("+77010000000".into()))).unwrap();
    let a = q(sms(&mut b));
    // Опасное голосом не подтверждается: постороннее «да» не должно ничего отправить (ADR 0055).
    assert_eq!((a.level, a.why, a.touch_only), (2, Why::Change, true));
    assert_eq!(a.facts.text, "Плитку привезут в пятницу");
    assert_eq!(b.resolve(a.id, true, Input::Voice, NOW), Err(Error::NeedsTouch));
    allowed(yes(&mut b, a.id));
    assert_eq!(b.resolve(a.id, true, Input::Touch, NOW), Err(Error::NoQuestion));
    let a = q(sms(&mut b));
    assert!(denied(b.resolve(a.id, false, Input::Voice, NOW).unwrap()));
    assert_eq!(b.questions().count(), 0);
}

#[test]
fn missing_right_is_denied_for_module_and_asked_for_agent() {
    let mut b = broker();
    assert!(denied(module(&mut b, req("files.create", FILE))));
    let a = q(agent(&mut b, req("files.create", FILE)));
    assert_eq!((a.why, a.touch_only), (Why::NewRight, true));
    allowed(yes(&mut b, a.id));
    assert_eq!(b.grants(K).count(), 0, "разовое согласие не создаёт постоянного права");
    assert_eq!(q(agent(&mut b, req("files.create", FILE))).why, Why::NewRight);
}

#[test]
fn person_grants_exactly_what_was_shown() {
    let mut b = broker();
    let r = folder(&["files.create"]);
    let a = q(b.request_right(Actor::Agent, r.clone(), "Вести расходы".into()).unwrap());
    assert_eq!((a.level, a.touch_only, a.right.as_ref()), (3, true, Some(&r)));
    assert_eq!(b.grants(K).count(), 0);
    assert_eq!(b.resolve(a.id, true, Input::Voice, NOW), Err(Error::NeedsTouch));
    yes(&mut b, a.id);
    assert_eq!(b.grants(K).map(|g| g.right.clone()).collect::<Vec<_>>(), [r]);
}

#[test]
fn close_revokes_everything() {
    let mut b = broker();
    b.grant(folder(&["files.create"])).unwrap();
    b.grant(right(&["calendar.move"], Scope::Object("event:1".into()))).unwrap();
    let d = agent(&mut b, req("files.create", FILE));
    let j = done(&mut b, d);
    let a = q(sms(&mut b));
    assert_eq!(b.close_case(K).unwrap(), 2);
    assert_eq!(b.journal.log.iter().filter(|e| e.tool == "permissions.revoke").count(), 2, "отзыв виден в журнале");
    assert_eq!(b.resolve(a.id, true, Input::Touch, NOW), Err(Error::NoQuestion), "запоздалое «да» не работает");
    assert!(denied(sms(&mut b)));
    assert!(b.undo(j).is_err() && b.grant(folder(&["files.create"])).is_err() && b.close_case(K).is_err());
    b.open_case(K).unwrap();
    assert_eq!(b.grants(K).count(), 0, "права не возвращаются");
}

#[test]
fn stop_blocks_everything_and_cancels_questions() {
    let mut b = broker();
    b.grant(folder(&["files.create", "files.read"])).unwrap();
    let d = agent(&mut b, req("files.create", FILE));
    let j = done(&mut b, d);
    let a = q(sms(&mut b));
    b.set_stopped(true).unwrap();
    assert_eq!(b.resolve(a.id, true, Input::Touch, NOW), Err(Error::NoQuestion));
    assert!(denied(agent(&mut b, bare("system.info", ""))));
    assert!(denied(module(&mut b, req("files.read", FILE))));
    assert!(denied(b.request_right(Actor::Agent, folder(&["files.read"]), String::new()).unwrap()));
    allowed(b.undo(j).unwrap()); // человек отменяет и при остановленном ИИ
    b.set_stopped(false).unwrap();
    allowed(agent(&mut b, bare("system.info", "")));
}

#[test]
fn undo_does_not_overwrite_later_change() {
    let mut b = broker();
    b.grant(folder(&["files.create"])).unwrap();
    let d = agent(&mut b, req("files.create", FILE));
    let j1 = done(&mut b, d);
    let d = agent(&mut b, req("files.create", FILE));
    let j2 = done(&mut b, d);
    assert!(b.undo(j1).is_err());
    for j in [j2, j1] {
        let u = allowed(b.undo(j).unwrap());
        b.report(u, true, None).unwrap();
    }
}

#[test]
fn revoking_a_right_cancels_waiting_actions() {
    let mut b = broker();
    let g = b.grant(folder(&["files.create"])).unwrap();
    let a = q(agent(&mut b, req("files.create", FILE)));
    b.revoke(g).unwrap();
    assert_eq!(b.resolve(a.id, true, Input::Touch, NOW), Err(Error::NoQuestion));
}

#[test]
fn other_cases_are_out_of_reach() {
    let mut b = broker();
    b.open_case("otpusk").unwrap();
    b.grant(folder(&["files.create"])).unwrap();
    let foreign = |tool: &str, object: &str| Request { case: Some("otpusk".into()), ..req(tool, object) };
    assert_eq!(q(agent(&mut b, foreign("files.create", FILE))).why, Why::NewRight);
    assert!(denied(module(&mut b, foreign("files.create", FILE))));
    assert!(denied(agent(&mut b, foreign("case.close", K))));
    assert!(denied(agent(&mut b, foreign("module.update", "remont/budget"))));
    let d = agent(&mut b, req("files.create", FILE));
    let j = done(&mut b, d);
    assert!(denied(agent(&mut b, foreign("journal.undo", &j.to_string()))));
}

#[test]
fn bad_requests_never_reach_the_person() {
    let mut b = broker();
    b.grant(folder(&["files.create", "files.read"])).unwrap();
    for o in ["", "расходы.csv", "/etc/passwd", "/var/agos/journal", "/home/user/Дела/Ремонт/../../.ssh/id", "/home/user//x", "/home/user/a\nРазрешить", "/home/user/\u{202e}vsc"] {
        assert!(denied(agent(&mut b, req("files.create", o))), "{o:?}");
        assert!(denied(agent(&mut b, req("files.read", o))), "{o:?}");
    }
    let no_text = Facts { text: "  ".into(), ..Default::default() };
    assert!(denied(b.submit(Actor::Agent, req("phone.sms", "+7701"), no_text, NOW).unwrap()));
    let extra = Request { object_to: Some("/home/user/b".into()), ..req("files.create", FILE) };
    assert!(denied(agent(&mut b, extra)));
    assert!(denied(agent(&mut b, req("files.move", FILE))));
    assert_eq!(b.questions().count(), 0);
}

#[test]
fn module_cannot_change_rights() {
    let mut b = broker();
    assert!(denied(b.request_right(Actor::Module, folder(&["files.create"]), String::new()).unwrap()));
    assert!(denied(agent(&mut b, req("permissions.grant", DIR))));
    assert_eq!(b.grants(K).count() + b.questions().count(), 0);
}

// ---------- из концепции 1.1 ----------

#[test]
fn registry_decides_the_level() {
    assert_eq!(TOOLS.len(), 99);
    for t in TOOLS {
        assert_eq!(TOOLS.iter().filter(|x| x.name == t.name).count(), 1, "{}", t.name);
    }
    let mut b = broker();
    allowed(agent(&mut b, bare("calendar.list", "")));
    let a = q(agent(&mut b, bare("audio.volume", "")));
    assert_eq!((a.level, a.touch_only), (1, false));
    allowed(b.resolve(a.id, true, Input::Voice, NOW).unwrap());
    let a = q(agent(&mut b, bare("system.update.install", "2027.01.1")));
    assert_eq!(a.level, 3);
    assert_eq!(b.resolve(a.id, true, Input::Voice, NOW), Err(Error::NeedsTouch));
    allowed(yes(&mut b, a.id));
    assert!(denied(agent(&mut b, bare("security.disable_journal", ""))));
    assert!(denied(agent(&mut b, bare("shell.exec", "rm"))), "неизвестный инструмент запрещён");
}

#[test]
fn even_a_granted_right_asks_before_a_change() {
    let mut b = broker();
    b.grant(folder(&["files.create", "files.read"])).unwrap();
    allowed(agent(&mut b, req("files.read", FILE)));
    let a = q(agent(&mut b, req("files.create", FILE)));
    assert_eq!((a.level, a.why, a.touch_only), (1, Why::Change, false));
}

#[test]
fn reading_outside_the_folder_asks() {
    let mut b = broker();
    b.grant(folder(&["files.read"])).unwrap();
    for o in ["/home/user/Дела/Ремонт-2/x", "/home/user/Дела"] {
        assert_eq!(q(agent(&mut b, req("files.read", o))).why, Why::NewRight, "{o}");
    }
    assert!(denied(agent(&mut b, bare("files.read", FILE))), "без дела прав нет");
}

#[test]
fn move_needs_a_right_on_both_sides() {
    let mut b = broker();
    b.grant(folder(&["files.move"])).unwrap();
    let to = |p: &str| Request { object_to: Some(p.into()), ..req("files.move", FILE) };
    assert_eq!(q(agent(&mut b, to("/home/user/Дела/Ремонт/архив.csv"))).why, Why::Change);
    assert_eq!(q(agent(&mut b, to("/home/user/Общее/x.csv"))).why, Why::NewRight);
}

#[test]
fn guests_raise_the_level() {
    let mut b = broker();
    b.grant(right(&["calendar.move"], Scope::Object("event:1".into()))).unwrap();
    let others = Facts { touches_others: true, ..Default::default() };
    assert_eq!(q(b.submit(Actor::Agent, req("calendar.move", "event:1"), others, NOW).unwrap()).level, 2);
    assert_eq!(q(agent(&mut b, req("calendar.move", "event:1"))).level, 1);
}

#[test]
fn money_over_the_limit_asks_again() {
    let mut b = broker();
    b.grant(budget(800_000)).unwrap();
    let (a, c) = (q(pay(&mut b, 500_000)), q(pay(&mut b, 500_000)));
    assert_eq!((a.why, c.why), (Why::Change, Why::Change));
    let j = allowed(yes(&mut b, a.id));
    assert!(denied(yes(&mut b, c.id)), "второе «да» дали, не зная о перерасходе");
    let over = q(pay(&mut b, 500_000));
    assert_eq!((over.why, over.touch_only), (Why::OverLimit, true));
    b.report(j, false, None).unwrap();
    assert_eq!(spent(&b), 0, "неудача возвращает сумму");
    assert_eq!(q(pay(&mut b, u64::MAX)).why, Why::OverLimit);
}

#[test]
fn right_without_a_limit_does_not_cover_money() {
    let mut b = broker();
    b.grant(folder(&["files.create"])).unwrap();
    assert_eq!(q(pay(&mut b, 1)).why, Why::OverLimit);
}

#[test]
fn right_expires() {
    let mut b = broker();
    b.grant(Right { expires: Some(NOW + 10), ..folder(&["files.create"]) }).unwrap();
    let a = q(agent(&mut b, req("files.create", FILE)));
    assert_eq!(a.why, Why::Change);
    assert!(denied(b.resolve(a.id, true, Input::Touch, NOW + 10).unwrap()));
}

#[test]
fn right_is_never_a_category() {
    let mut b = broker();
    for s in [Scope::Folder("/".into()), Scope::Folder("/home/user".into()), Scope::Folder("/var/agos".into()), Scope::Object(String::new())] {
        assert!(b.grant(right(&["files.read"], s.clone())).is_err(), "{s:?}");
    }
    assert!(b.grant(right(&["phone.sms"], Scope::Folder(DIR.into()))).is_err());
    assert!(b.grant(right(&[], Scope::Object("x".into()))).is_err());
    assert!(b.grant(right(&["permissions.grant"], Scope::Object("x".into()))).is_err());
}

#[test]
fn scene_only_narrows() {
    let mut b = broker();
    b.save_scene("День", &[]).unwrap();
    b.save_scene("Вечер", &["phone.sms", "cloud.send"]).unwrap();
    b.grant(right(&["phone.sms"], Scope::Object("+77010000000".into()))).unwrap();
    let a = q(sms(&mut b));
    allowed(agent(&mut b, bare("scene.switch", "Вечер")));
    assert_eq!(b.scene(), "Вечер");
    assert!(denied(yes(&mut b, a.id)), "сцена сменилась, пока вопрос ждал");
    assert!(denied(sms(&mut b)));
    // Вернуться к сцене без запретов ИИ сам не может.
    let a = q(agent(&mut b, bare("scene.switch", "День")));
    assert_eq!((a.level, b.scene()), (1, "Вечер"));
    yes(&mut b, a.id);
    assert_eq!(b.scene(), "День");
    q(sms(&mut b));
}

#[test]
fn agent_opens_and_closes_cases_with_a_yes() {
    let mut b = broker();
    let a = q(agent(&mut b, bare("case.create", "aktau")));
    assert!(denied(agent(&mut b, Request { case: Some("aktau".into()), ..req("notes.create", "") })));
    yes(&mut b, a.id);
    assert!(denied(agent(&mut b, bare("case.create", "aktau"))));
    b.grant(folder(&["files.create"])).unwrap();
    let a = q(agent(&mut b, req("case.close", K)));
    yes(&mut b, a.id);
    assert_eq!(b.grants(K).count(), 0);
    assert!(denied(agent(&mut b, req("files.create", FILE))));
}

#[test]
fn agent_undo_asks_and_failure_can_be_retried() {
    let mut b = broker();
    b.grant(folder(&["files.create"])).unwrap();
    let d = agent(&mut b, req("files.create", FILE));
    let j = done(&mut b, d);
    let a = q(agent(&mut b, bare("journal.undo", &j.to_string())));
    let Decision::Allowed { journal_id, inverse: Some(_) } = yes(&mut b, a.id) else { panic!() };
    b.report(journal_id, false, None).unwrap();
    allowed(b.undo(j).unwrap());
    assert!(denied(agent(&mut b, bare("journal.undo", "999"))));
}

#[test]
fn without_a_journal_nothing_is_allowed() {
    let mut b = broker();
    let g = b.grant(folder(&["files.create"])).unwrap();
    let a = q(agent(&mut b, req("files.create", FILE)));
    b.journal.broken = true;
    assert!(b.submit(Actor::Agent, bare("system.info", ""), Facts::default(), NOW).is_err());
    assert!(b.resolve(a.id, true, Input::Touch, NOW).is_err());
    assert!(b.grant(folder(&["files.read"])).is_err() && b.open_case("x").is_err());
    // Запреты действуют и без журнала.
    assert!(b.revoke(g).is_err() && b.set_stopped(true).is_err());
    b.journal.broken = false;
    assert_eq!(b.grants(K).count(), 0);
    assert!(denied(agent(&mut b, bare("system.info", ""))));
}

#[test]
fn journal_has_every_decision_and_no_secrets() {
    let mut b = broker();
    let secret = "пароль 12345";
    let r = Request { reason: secret.into(), ..req("phone.sms", "+7701") };
    let a = q(b.submit(Actor::Agent, r, Facts { text: secret.into(), ..Default::default() }, NOW).unwrap());
    yes(&mut b, a.id);
    agent(&mut b, bare("security.disable_journal", ""));
    let v: Vec<_> = b.journal.log.iter().map(|e| e.verdict).collect();
    assert_eq!(v, [Verdict::Allowed, Verdict::Waiting, Verdict::Allowed, Verdict::Denied]);
    assert_eq!(b.journal.log[2].confirmed_by, Some(Input::Touch));
    assert!(!format!("{:?}", b.journal.log).contains("12345"));
}

// ---------- служба M4 ----------

fn change(b: &mut B, tool: &str, object: &str, back: &str) -> u64 {
    let id = q(agent(b, bare(tool, object))).id;
    let Decision::Allowed { journal_id, .. } = b.resolve(id, true, Input::Touch, NOW).unwrap() else { panic!() };
    b.report(journal_id, true, Some(Inverse { tool: tool.into(), object: back.into() })).unwrap();
    journal_id
}

#[test]
fn withdrawn_question_cannot_be_answered() {
    let mut b = broker();
    let id = q(agent(&mut b, bare("audio.volume", "60"))).id;
    b.withdraw(id, "Человек не ответил").unwrap();
    assert_eq!(b.resolve(id, true, Input::Touch, NOW), Err(Error::NoQuestion));
    let last = b.journal.log.last().unwrap();
    assert_eq!((last.verdict, last.note.as_str()), (Verdict::Denied, "Человек не ответил"));
}

#[test]
fn settings_are_undone_in_order() {
    let mut b = broker();
    let first = change(&mut b, "audio.volume", "60", "40");
    let second = change(&mut b, "audio.volume", "80", "60");
    let bright = change(&mut b, "display.brightness", "30", "70");
    assert!(b.undo(first).is_err());
    assert_eq!(b.last_undoable(), Some(bright));
    for (id, back) in [(second, "60"), (first, "40")] {
        let Decision::Allowed { journal_id, inverse } = b.undo(id).unwrap() else { panic!() };
        assert_eq!(inverse.unwrap().object, back);
        b.report(journal_id, true, None).unwrap();
    }
    assert_eq!(b.last_undoable(), Some(bright));
}

/// Решение Марса, ADR 0029: мелкое свой ИИ делает сам, системное только с разрешения.
#[test]
fn own_agent_does_small_things_alone() {
    let own = || Facts { own: true, text: "x".into(), ..Default::default() };
    let small = ["audio.volume", "display.brightness", "calendar.create", "notes.create", "reminders.create", "alarm.set", "alarm.cancel", "window.press", "window.edit", "app.close", "ui.look", "system.focus", "desk.open", "desk.press", "desk.close", "browser.open", "journal.undo", "disk.write", "disk.append", "disk.rename", "shell.run", "kernel.read", "site.add"];
    assert_eq!(TOOLS.iter().filter(|t| t.small).map(|t| t.name).collect::<Vec<_>>(), small);
    assert!(TOOLS.iter().all(|t| !t.small || t.level == 1 && t.need == Need::Nothing));
    let mut b = broker();
    for t in TOOLS.iter().filter(|t| t.level > 0 && t.need == Need::Nothing && !matches!(t.name, "journal.undo" | "case.create")) {
        let d = b.submit(Actor::Agent, bare(t.name, "x"), own(), NOW).unwrap();
        assert_eq!(matches!(d, Decision::Allowed { .. }), t.small, "{}", t.name);
        // Чужому вопрос задают и о мелком.
        q(agent_with(&mut b, t.name));
    }
    let others = Facts { touches_others: true, ..own() };
    assert_eq!(q(b.submit(Actor::Agent, bare("calendar.create", "x"), others, NOW).unwrap()).level, 2);
    let paid = Facts { amount: Some(1), ..own() };
    q(b.submit(Actor::Agent, bare("browser.open", "x"), paid, NOW).unwrap());
}

/// Решение Марса, ADR 0030: подключённый агент сам делает мелкое и команды в своей папке, больше ничего.
#[test]
fn trusted_agent_gets_small_things_and_commands() {
    let trusted = || Facts { trusted: true, text: "x".into(), ..Default::default() };
    let mut b = broker();
    for t in TOOLS.iter().filter(|t| t.level > 0 && t.need == Need::Nothing && !matches!(t.name, "journal.undo" | "case.create")) {
        let d = b.submit(Actor::Agent, bare(t.name, "x"), trusted(), NOW).unwrap();
        assert_eq!(matches!(d, Decision::Allowed { .. }), t.small || t.name == "cli.run", "{}", t.name);
    }
    q(b.submit(Actor::Agent, bare("cli.run", "x"), Facts { trusted: false, ..trusted() }, NOW).unwrap());
    q(b.submit(Actor::Agent, bare("cli.run", "x"), Facts { trusted: false, own: true, ..trusted() }, NOW).unwrap());
}

/// ADR 0052: правила и навыки агентов меняются только с отдельным «да» рукой.
#[test]
fn rules_are_asked_every_time() {
    let mut b = broker();
    let own = || Facts { own: true, task: 7, text: "x".into(), ..Default::default() };
    let mut send = |b: &mut B, tool: &str| b.submit(Actor::Agent, bare(tool, "x"), own(), NOW).unwrap();
    let a = q(send(&mut b, "program.install"));
    allowed(yes(&mut b, a.id));
    for t in ["disk.write_rules", "disk.trash_rules"] {
        let a = q(send(&mut b, t));
        assert_eq!((a.level, a.touch_only), (2, true), "{t}");
        assert_eq!(b.resolve(a.id, true, Input::Voice, NOW), Err(Error::NeedsTouch));
        allowed(yes(&mut b, a.id));
        // Это «да» было на один раз.
        q(send(&mut b, t));
    }
}

/// Решение Марса, ADR 0038: одно «да» на дело, следующее дело спрашивает заново.
#[test]
fn one_yes_covers_the_whole_task_and_nothing_else() {
    let whole = ["disk.write_hidden", "disk.trash", "shell.change", "system.run", "kernel.change", "kernel.build", "system.repair", "system.doctor.services", "program.install", "program.remove", "site.remove"];
    assert_eq!(TOOLS.iter().filter(|t| t.whole).map(|t| t.name).collect::<Vec<_>>(), whole);
    let mut b = broker();
    let of = |task| Facts { own: true, task, text: "x".into(), ..Default::default() };
    let mut send = |b: &mut B, tool: &str, f: Facts, now| b.submit(Actor::Agent, bare(tool, "x"), f, now).unwrap();
    let a = q(send(&mut b, "program.install", of(7), NOW));
    assert!(a.touch_only);
    allowed(yes(&mut b, a.id));
    for t in whole {
        allowed(send(&mut b, t, of(7), NOW + 60));
        // Другое дело, чужой агент, просьба без номера и просроченное «да» спрашивают.
        q(send(&mut b, t, of(8), NOW));
        q(send(&mut b, t, of(0), NOW));
        q(send(&mut b, t, Facts { own: false, trusted: true, ..of(7) }, NOW));
        q(send(&mut b, t, of(7), NOW + 4000));
    }
    // Оплата, отправка и обновление в это «да» не входят.
    for t in ["window.press_serious", "system.reboot", "system.update.install", "network.connect"] {
        q(send(&mut b, t, of(7), NOW));
    }
    // «Да» на громкость внешнему агенту или на обычное дело ничего не открывает.
    let mut b = broker();
    let a = q(send(&mut b, "network.connect", of(7), NOW));
    allowed(yes(&mut b, a.id));
    let a = q(send(&mut b, "program.install", of(7), NOW));
    // «Нет» тоже ничего не открывает.
    assert!(denied(b.resolve(a.id, false, Input::Touch, NOW).unwrap()));
    let a = q(send(&mut b, "program.install", of(7), NOW));
    allowed(yes(&mut b, a.id));
    b.set_stopped(true).unwrap();
    b.set_stopped(false).unwrap();
    q(send(&mut b, "program.install", of(7), NOW));
}

#[test]
fn undo_is_small_only_after_a_small_thing() {
    let mut b = broker();
    let own = || Facts { own: true, ..Default::default() };
    let back = || Some(Inverse { tool: "audio.volume".into(), object: "50".into() });
    let small = allowed(b.submit(Actor::Agent, bare("audio.volume", "10"), own(), NOW).unwrap());
    b.report(small, true, back()).unwrap();
    let ask = q(agent(&mut b, bare("network.connect", "дом")));
    let big = allowed(yes(&mut b, ask.id));
    b.report(big, true, back()).unwrap();
    q(b.submit(Actor::Agent, bare("journal.undo", &big.to_string()), own(), NOW).unwrap());
    allowed(b.submit(Actor::Agent, bare("journal.undo", &small.to_string()), own(), NOW).unwrap());
}

#[test]
fn stop_button_also_stops_small_things() {
    let mut b = broker();
    b.set_stopped(true).unwrap();
    assert!(denied(b.submit(Actor::Agent, bare("audio.volume", "10"), Facts { own: true, ..Default::default() }, NOW).unwrap()));
}

fn agent_with(b: &mut B, tool: &str) -> Decision {
    b.submit(Actor::Agent, bare(tool, "x"), Facts { text: "x".into(), ..Default::default() }, NOW).unwrap()
}

#[test]
fn a_serious_label_raises_a_small_press() {
    let mut b = broker();
    let mine = |text: &str| Facts { own: true, text: text.into(), ..Default::default() };
    let mut press = |tool: &str, text: &str| b.submit(Actor::Agent, bare(tool, "7"), mine(text), NOW).unwrap();
    assert!(matches!(press("window.press", "Далее"), Decision::Allowed { .. }));
    for label in ["Удалить навсегда", "Konto löschen", "Сатып алу"] {
        assert_eq!(q(press("window.press", label)).level, 2, "{label}");
    }
    assert_eq!(q(press("window.follow", "Отправить")).level, 2);
    // Выше поднятое не опускается, а в других инструментах слова ничего не значат.
    assert_eq!(q(press("window.press_serious", "Далее")).level, 2);
    assert!(matches!(press("window.type", "удалить"), Decision::Allowed { .. }));
}

/// Доктор смотрит без вопроса, а чинит только с «да» (ADR 0061).
#[test]
fn doctor_looks_freely_and_mends_after_yes() {
    let mut b = broker();
    assert!(matches!(b.submit(Actor::Agent, bare("system.doctor.check", ""), Facts::default(), 0), Ok(Decision::Allowed { .. })));
    for (tool, level) in [("system.doctor.sound", 1), ("system.doctor.services", 2)] {
        let own = Facts { own: true, ..Facts::default() };
        let d = b.submit(Actor::Agent, bare(tool, ""), own, 0).unwrap();
        assert_eq!(q(d).level, level, "{tool}");
    }
}

/// Пункт 11 разбора Omarchy: блокировка отменяет запрос, и после разблокировки он не нажимается.
#[test]
fn lock_cancels_requests_and_refuses_new_ones_until_unlock() {
    let mut b = broker();
    let of = |task| Facts { own: true, task, text: "x".into(), ..Default::default() };
    let old = q(b.submit(Actor::Agent, bare("program.install", "x"), of(7), NOW).unwrap());
    b.set_locked(true).unwrap();
    assert!(b.questions().next().is_none());
    assert_eq!(b.journal.log.last().unwrap().note, "Экран заблокирован");
    // Пока заблокирован, новый вопрос не появляется, и постоянное право тоже.
    assert_eq!(b.submit(Actor::Agent, bare("program.install", "x"), of(8), NOW).unwrap(), Decision::Denied { reason: "Экран заблокирован. Спросите после разблокировки".into() });
    assert!(denied(b.request_right(Actor::Agent, folder(&["files.read"]), "читать".into()).unwrap()));
    b.set_locked(false).unwrap();
    assert_eq!(b.resolve(old.id, true, Input::Touch, NOW), Err(Error::NoQuestion));
    // Нужен свежий запрос.
    q(b.submit(Actor::Agent, bare("program.install", "x"), of(7), NOW).unwrap());
}

#[test]
fn lock_also_ends_the_one_yes() {
    let mut b = broker();
    let of = Facts { own: true, task: 7, text: "x".into(), ..Default::default() };
    let a = q(b.submit(Actor::Agent, bare("program.install", "x"), of.clone(), NOW).unwrap());
    allowed(yes(&mut b, a.id));
    b.set_locked(true).unwrap();
    b.set_locked(false).unwrap();
    q(b.submit(Actor::Agent, bare("program.install", "x"), of, NOW).unwrap());
}

/// Пункт 12: всё, что действует без нового вопроса, видно и отзывается.
#[test]
fn every_standing_right_is_listed_and_can_be_taken_back() {
    let mut b = broker();
    assert!(b.held(NOW).is_empty());
    b.grant(Right { expires: Some(NOW + 100), ..folder(&["files.read"]) }).unwrap();
    let of = Facts { own: true, task: 7, text: "x".into(), ..Default::default() };
    let a = q(b.submit(Actor::Agent, bare("program.install", "x"), of.clone(), NOW).unwrap());
    allowed(yes(&mut b, a.id));
    let all = b.held(NOW);
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all[0], (0, "Системные шаги без вопросов, пока идёт эта просьба".to_string()));
    assert!(all[1].1.contains(DIR) && all[1].1.contains(K), "{all:?}");
    // Вышедший срок не показывается.
    assert_eq!(b.held(NOW + 100).len(), 1);
    b.release(all[1].0).unwrap();
    b.release(0).unwrap();
    assert!(b.held(NOW).is_empty());
    q(b.submit(Actor::Agent, bare("program.install", "x"), of, NOW).unwrap());
    assert!(b.release(0).is_err());
}

#[test]
fn finished_task_takes_its_yes_along() {
    let mut b = broker();
    let of = Facts { own: true, task: 7, text: "x".into(), ..Default::default() };
    let a = q(b.submit(Actor::Agent, bare("program.install", "x"), of, NOW).unwrap());
    allowed(yes(&mut b, a.id));
    b.finish(8);
    assert_eq!(b.held(NOW).len(), 1);
    b.finish(7);
    assert!(b.held(NOW).is_empty());
}

/// Решение Марса, ADR 0066: один раз после запуска «да» клавишей, дальше команды от root без вопроса.
#[test]
fn sudo_is_asked_once_until_shutdown() {
    let mut b = broker();
    let of = |own| Facts { own, text: "x".into(), ..Default::default() };
    let run = |b: &mut B, own| b.submit(Actor::Agent, bare("system.run", "x"), of(own), NOW).unwrap();
    let a = q(run(&mut b, false));
    assert!(a.touch_only);
    assert!(denied(b.resolve(a.id, false, Input::Touch, NOW).unwrap()));
    let a = q(run(&mut b, false));
    assert_eq!(b.resolve(a.id, true, Input::Voice, NOW), Err(Error::NeedsTouch));
    allowed(yes(&mut b, a.id));
    allowed(run(&mut b, false));
    allowed(run(&mut b, true));
    b.set_locked(true).unwrap();
    assert!(denied(run(&mut b, true)));
    b.set_locked(false).unwrap();
    allowed(run(&mut b, true));
    // Отзыв и кнопка «стоп» закрывают снова.
    assert_eq!(b.held(NOW)[0].0, agos_broker::SUDO);
    b.release(agos_broker::SUDO).unwrap();
    let a = q(run(&mut b, true));
    allowed(yes(&mut b, a.id));
    b.set_stopped(true).unwrap();
    b.set_stopped(false).unwrap();
    q(run(&mut b, true));
}

/// ADR 0073: ядро подчиняется тому же «да», что и root, а подключённый ИИ без него не читает даже журнал.
#[test]
fn one_key_press_opens_the_kernel_like_root() {
    let mut b = broker();
    let outside = || Facts { text: "x".into(), ..Default::default() };
    let send = |b: &mut B, tool: &str| b.submit(Actor::Agent, bare(tool, "x"), outside(), NOW).unwrap();
    q(send(&mut b, "kernel.read"));
    let a = q(send(&mut b, "kernel.change"));
    assert!(a.touch_only);
    allowed(yes(&mut b, a.id));
    for tool in ["kernel.read", "kernel.change", "kernel.build", "system.run"] {
        allowed(send(&mut b, tool));
    }
    b.release(agos_broker::SUDO).unwrap();
    for tool in ["kernel.read", "kernel.change", "kernel.build", "system.run"] {
        q(send(&mut b, tool));
    }
}
