//! Для `tests/learn_probe`: превращает выдуманные пары, обычные просьбы и экзамен в запросы, какими их делает служба.
//! На входе строки `[просьба, ответ, проверочная]`, на выходе строки для `serve.py`.

use agos_agent::lessons;
use agos_control::apps;
use serde_json::json;

fn main() {
    let apps = apps::load();
    for (i, line) in std::io::stdin().lines().enumerate() {
        let (ask, answer, check): (String, String, bool) = serde_json::from_str(&line.unwrap()).unwrap();
        let book = lessons::read(&lessons::own(i as u64 + 1, &ask, &answer, &apps).unwrap());
        let kind = if check { "check" } else { "teach" };
        println!("{}", json!({"kind": kind, "body": lessons::prompt(&book.lessons[0]).unwrap(), "answer": answer}));
    }
    for q in lessons::usual() {
        println!("{}", json!({"kind": "usual", "body": lessons::plain(&q)}));
    }
    for q in lessons::questions() {
        println!("{}", json!({"kind": "exam", "body": lessons::plain(&q.ask), "want": q.want, "never": q.never, "call": q.call}));
    }
}
