//! Ответ ИИ для чтения вслух: предложения по мере прихода, без разметки и ссылок, числа словами.

use crate::numbers::{Ending, Gender, by_digit, cardinal, form, fraction, ordinal};

/// Дальше длинный ответ удобнее дочитать глазами.
const LIMIT: usize = 1500;
const REST: &str = "Остальное на экране.";
/// Без единой точки читаем по запятым: иначе начала речи ждать слишком долго.
const LONG: usize = 220;

/// После этих сокращений точка предложение не заканчивает.
const ABBR: [&str; 22] = ["г", "гг", "в", "см", "т", "е", "д", "п", "др", "ул", "им", "стр", "рис", "руб", "тыс", "млн", "млрд", "мин", "сек", "ч", "напр", "обл"];

/// Собирает предложения из кусков, которыми отвечает модель.
#[derive(Default)]
pub struct Reader {
    rest: String,
    said: usize,
    code: bool,
    done: bool,
}

impl Reader {
    pub fn push(&mut self, piece: &str) -> Vec<String> {
        self.rest += piece;
        let mut out = Vec::new();
        while !self.done && let Some(end) = cut(&self.rest) {
            let part: String = self.rest.drain(..end).collect();
            self.take(&part, &mut out);
        }
        out
    }

    pub fn finish(&mut self) -> Vec<String> {
        let mut out = Vec::new();
        let part = std::mem::take(&mut self.rest);
        if !self.done {
            self.take(&part, &mut out);
        }
        self.done = true;
        out
    }

    fn take(&mut self, part: &str, out: &mut Vec<String>) {
        let line = part.trim();
        if line.starts_with("```") {
            self.code = !self.code;
            return;
        }
        // Список адресов служба ставит в самый конец (`agent/src/search.rs`).
        if line == "Источники:" {
            self.done = true;
            return;
        }
        // Какие сайты читает ИИ, видно на экране, вслух это лишнее.
        if self.code || line.starts_with("Читаю: ") {
            return;
        }
        let said = speakable(line);
        if !said.chars().any(char::is_alphanumeric) {
            return;
        }
        self.said += said.chars().count();
        out.push(said);
        if self.said >= LIMIT {
            self.done = true;
            out.push(REST.into());
        }
    }
}

/// Где кончается первое предложение. `None`: ещё не пришло целиком.
fn cut(text: &str) -> Option<usize> {
    let mut comma = None;
    let mut chars = text.char_indices().peekable();
    let mut count = 0;
    while let Some((i, c)) = chars.next() {
        count += 1;
        let end = i + c.len_utf8();
        if c == '\n' {
            return Some(end);
        }
        if matches!(c, '.' | '!' | '?' | '…') {
            let after = &text[end..];
            let next = after.trim_start_matches([' ', '\u{a0}', '»', '"', ')', '*']);
            // Знак внутри «3.5» или «agos.kz», или следующая буква ещё не пришла.
            if after.len() == next.len() || next.is_empty() || next.starts_with(char::is_lowercase) {
                continue;
            }
            let word = text[..i].rsplit(|c: char| !c.is_alphanumeric()).next().unwrap_or("");
            let list = !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit()) && text[..i].trim() == word;
            if c == '.' && (list || ABBR.contains(&word.to_lowercase().as_str())) {
                continue;
            }
            return Some(text.len() - next.len());
        }
        if matches!(c, ',' | ';' | ':') && text[end..].starts_with(' ') {
            comma = Some(end);
        }
        if count > LONG && comma.is_some() {
            return comma;
        }
    }
    None
}

/// Чистит одно предложение.
pub fn speakable(text: &str) -> String {
    let text = text.trim_start_matches(['-', '*', '•', '#', '>', ' ']).replace("Wi‑Fi", "Wi-Fi");
    let text = unlink(&text);
    let mut words = String::new();
    for word in text.split_whitespace() {
        let bare = word.trim_start_matches(['(', '«', '"', '<', '[']);
        if bare.starts_with("http://") || bare.starts_with("https://") || bare.starts_with("www.") {
            // Точка в конце адреса заканчивает предложение.
            if word.ends_with(['.', ',']) {
                words.truncate(words.trim_end().len());
                words.push('.');
            }
            continue;
        }
        if !words.is_empty() {
            words.push(' ');
        }
        words += &expand(word);
    }
    let words = count(&words);
    let mut out = String::new();
    for c in words.chars() {
        let c = match c {
            _ if c.is_alphanumeric() => c,
            '.' | ',' | '!' | '?' | ':' | ';' | '-' | '«' | '»' | '(' | ')' | '\'' | '\u{301}' | '&' | '+' => c,
            '…' => '.',
            '–' | '—' => '—',
            '=' => {
                out += " равно ";
                continue;
            }
            _ => ' ',
        };
        if c != ' ' || !out.ends_with(' ') {
            out.push(c);
        }
    }
    out.trim().to_string()
}

/// `[название](адрес)` читается как «название».
fn unlink(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("](") {
        let Some((_, tail)) = after.split_once(')') else { break };
        out += before;
        rest = tail;
    }
    out + rest
}

/// Сокращения и слова, которые espeak-ng произносит неверно.
fn expand(word: &str) -> String {
    let tail = word.trim_start_matches(['(', '«', '"']);
    let head = &word[..word.len() - tail.len()];
    let bare = tail.trim_end_matches([',', ':', ';', ')', '»', '"', '!', '?']);
    let end = &tail[bare.len()..];
    let new = match bare.to_lowercase().as_str() {
        "т.е." => "то есть",
        "т.д." => "так далее",
        "т.п." => "тому подобное",
        "т.к." => "так как",
        "см." => "смотрите",
        "др." => "другие",
        "напр." => "например",
        "wi-fi" | "wifi" => "вай-фай",
        "agos" => "агос",
        "№" => "номер",
        w if w.starts_with("браузер") => return word.replacen("зер", "зэр", 1),
        _ => return word.into(),
    };
    format!("{head}{new}{end}")
}

const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];

/// Знак, род, «один», «два», «пять», «полтора».
type Unit = (&'static str, Gender, &'static str, &'static str, &'static str);
/// Длинные знаки раньше коротких: «км/ч» не «км».
const UNITS: [Unit; 27] = [
    ("км/ч", Gender::He, "километр в час", "километра в час", "километров в час"),
    ("м/с", Gender::He, "метр в секунду", "метра в секунду", "метров в секунду"),
    ("км²", Gender::He, "квадратный километр", "квадратных километра", "квадратных километров"),
    ("м²", Gender::He, "квадратный метр", "квадратных метра", "квадратных метров"),
    ("°C", Gender::He, "градус", "градуса", "градусов"),
    ("°С", Gender::He, "градус", "градуса", "градусов"),
    ("°", Gender::He, "градус", "градуса", "градусов"),
    ("%", Gender::He, "процент", "процента", "процентов"),
    ("₸", Gender::He, "тенге", "тенге", "тенге"),
    ("₽", Gender::He, "рубль", "рубля", "рублей"),
    ("руб.", Gender::He, "рубль", "рубля", "рублей"),
    ("$", Gender::He, "доллар", "доллара", "долларов"),
    ("€", Gender::He, "евро", "евро", "евро"),
    ("тыс.", Gender::She, "тысяча", "тысячи", "тысяч"),
    ("млн", Gender::He, "миллион", "миллиона", "миллионов"),
    ("млрд", Gender::He, "миллиард", "миллиарда", "миллиардов"),
    ("ГБ", Gender::He, "гигабайт", "гигабайта", "гигабайт"),
    ("МБ", Gender::He, "мегабайт", "мегабайта", "мегабайт"),
    ("ТБ", Gender::He, "терабайт", "терабайта", "терабайт"),
    ("км", Gender::He, "километр", "километра", "километров"),
    ("см", Gender::He, "сантиметр", "сантиметра", "сантиметров"),
    ("мм", Gender::He, "миллиметр", "миллиметра", "миллиметров"),
    ("кг", Gender::He, "килограмм", "килограмма", "килограммов"),
    ("мл", Gender::He, "миллилитр", "миллилитра", "миллилитров"),
    ("мин", Gender::She, "минута", "минуты", "минут"),
    ("м", Gender::He, "метр", "метра", "метров"),
    ("л", Gender::He, "литр", "литра", "литров"),
];

/// Заменяет числа словами.
fn count(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let (before, from) = rest.split_at(at);
        // Знак валюты перед числом читается после него.
        let money = before.chars().next_back().filter(|c| "$€₸₽".contains(*c));
        let mut before = money.map_or(before, |c| &before[..before.len() - c.len_utf8()]);
        let mut minus = false;
        if let Some(b) = before.strip_suffix(['-', '−', '–']) {
            if b.ends_with([' ', '(']) || (b.is_empty() && out.is_empty()) {
                (before, minus) = (b, true);
            }
        }
        // «5–7 января»: тире между числами не читается.
        if ["-", "–", "—"].contains(&before) && !out.is_empty() {
            before = " ";
        }
        out += before;
        if out.ends_with(char::is_alphanumeric) {
            out.push(' ');
        }
        if minus {
            out += "минус ";
        }
        let (said, after) = number(from, money);
        out += &said;
        if after.starts_with(char::is_alphanumeric) {
            out.push(' ');
        }
        rest = after;
    }
    out + rest
}

fn digits(s: &str) -> usize {
    s.bytes().take_while(u8::is_ascii_digit).count()
}

/// Читает число в начале строки вместе с тем, что к нему относится. Отдаёт слова и остаток.
fn number(s: &str, money: Option<char>) -> (String, &str) {
    let mut len = digits(s);
    let mut value = s[..len].to_string();
    // «10 000»: группы по три цифры через пробел.
    if len <= 3 && !value.starts_with('0') {
        while let Some(c) = s[len..].chars().next().filter(|c| [' ', '\u{a0}', '\u{202f}'].contains(c)) {
            let group = &s[len + c.len_utf8()..];
            if digits(group) != 3 {
                break;
            }
            value += &group[..3];
            len += c.len_utf8() + 3;
        }
    }
    let after = &s[len..];
    // «07:30»
    if let Some(m) = after.strip_prefix(':') && len <= 2 && digits(m) == 2 && value.parse::<u8>().is_ok_and(|h| h < 24) && m.as_bytes()[0] < b'6' {
        let hour = cardinal(value.parse().unwrap_or(0), Gender::He);
        let minute = if m.starts_with('0') { by_digit(&m[..2]) } else { cardinal(m[..2].parse().unwrap_or(0), Gender::He) };
        return (format!("{hour} {minute}"), &m[2..]);
    }
    // «0.6.1»: версия или адрес, а не дробь.
    if after.starts_with('.') && digits(&after[1..]) > 0 {
        let n = 1 + digits(&after[1..]);
        if after[n..].starts_with('.') && digits(&after[n + 1..]) > 0 {
            let mut parts = vec![plain(&value)];
            let mut left = after;
            while left.starts_with('.') && digits(&left[1..]) > 0 {
                let n = 1 + digits(&left[1..]);
                parts.push(plain(&left[1..n]));
                left = &left[n..];
            }
            return (parts.join(" точка "), left);
        }
    }
    let Some(n) = value.parse::<u64>().ok().filter(|n| *n < 1_000_000_000_000 && (value.len() == 1 || !value.starts_with('0'))) else {
        return (by_digit(&value), after);
    };
    // «512,4»
    if let Some(part) = after.strip_prefix([',', '.']) && let Some(part) = Some(&part[..digits(part)]).filter(|p| !p.is_empty()) && let Some(tail) = fraction(part) {
        let after = &after[1 + part.len()..];
        let whole = if n == 0 { "ноль целых ".into() } else { format!("{} и ", cardinal(n, Gender::He)) };
        let (unit, after) = unit(after, money);
        let unit = unit.map_or(String::new(), |u| format!(" {}", u.3));
        return (format!("{whole}{tail}{unit}"), after);
    }
    let next = after.trim_start_matches([' ', '\u{a0}']);
    let word: &str = next.split(|c: char| !c.is_alphabetic()).next().unwrap_or("");
    if next.len() < after.len() {
        if (1..=31).contains(&n) && MONTHS.contains(&word.to_lowercase().as_str()) && let Some(day) = ordinal(n, Ending::Of) {
            return (day, after);
        }
        if (1000..3000).contains(&n) {
            let (ending, year, cut) = match word {
                "год" => (Ending::First, "год", word.len()),
                "году" => (Ending::In, "году", word.len()),
                "года" => (Ending::Of, "года", word.len()),
                "г" => (Ending::Of, "года", if next.starts_with("г.") && next.len() > "г.".len() { "г.".len() } else { "г".len() }),
                _ => (Ending::First, "", 0),
            };
            if cut > 0 && let Some(said) = ordinal(n, ending) {
                return (format!("{said} {year}"), &next[cut..]);
            }
        }
    }
    if let (Some(u), after) = unit(after, money) {
        return (format!("{} {}", cardinal(n, u.1), form(n, u.2, u.3, u.4)), after);
    }
    // «21 минута», «2 заметки», «1 окно»: род виден по окончанию.
    let gender = match (n % 10, word.chars().next_back()) {
        (2, Some('ы' | 'и')) if n % 100 != 12 => Gender::She,
        (1, Some('а' | 'я')) => Gender::She,
        (1, Some('о' | 'е')) if word != "тенге" && word != "евро" => Gender::It,
        _ => Gender::He,
    };
    (cardinal(n, gender), after)
}

fn plain(digits: &str) -> String {
    match digits.parse() {
        Ok(n) if digits.len() == 1 || !digits.starts_with('0') => cardinal(n, Gender::He),
        _ => by_digit(digits),
    }
}

/// Единица после числа. Валюта, стоявшая перед числом, важнее.
fn unit(after: &str, money: Option<char>) -> (Option<&'static Unit>, &str) {
    let find = |sign: &str| UNITS.iter().find(|u| u.0 == sign);
    if let Some(c) = money {
        return (find(c.encode_utf8(&mut [0; 4])), after);
    }
    let next = after.trim_start_matches([' ', '\u{a0}']);
    let found = UNITS.iter().find(|u| next.strip_prefix(u.0).is_some_and(|t| !u.0.ends_with(char::is_alphabetic) || !t.starts_with(char::is_alphabetic)));
    match found {
        // Точка сокращения может заканчивать и предложение.
        Some(u) if u.0.ends_with('.') && next.len() == u.0.len() => (Some(u), &next[u.0.len() - 1..]),
        Some(u) => (Some(u), &next[u.0.len()..]),
        None => (None, after),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(pieces: &[&str]) -> Vec<String> {
        let mut r = Reader::default();
        let mut out: Vec<String> = pieces.iter().flat_map(|p| r.push(p)).collect();
        out.extend(r.finish());
        out
    }

    #[test]
    fn numbers_are_words() {
        for (text, want) in [
            ("Сейчас 13:45, на улице -5°C.", "Сейчас тринадцать сорок пять, на улице минус пять градусов."),
            ("Поставил будильник на 07:05.", "Поставил будильник на семь ноль пять."),
            ("Курс 512,4 ₸ за $1.", "Курс пятьсот двенадцать и четыре десятых тенге за один доллар."),
            ("Громкость 30%.", "Громкость тридцать процентов."),
            ("Осталось 21 минута и 2 заметки.", "Осталось двадцать одна минута и две заметки."),
            ("Встреча 5–7 января в 9 утра.", "Встреча пять седьмого января в девять утра."),
            ("25 декабря 2026 г.", "двадцать пятого декабря две тысячи двадцать шестого года."),
            ("В 2027 году.", "В две тысячи двадцать седьмом году."),
            ("Это 10 000 тенге.", "Это десять тысяч тенге."),
            ("Занято 3.5 ГБ из 16 ГБ", "Занято три и пять десятых гигабайта из шестнадцать гигабайт"),
            ("Версия 0.6.1", "Версия ноль точка шесть точка один"),
            ("90 км/ч", "девяносто километров в час"),
            ("Дом 5, кв. 12.", "Дом пять, кв. двенадцать."),
            ("Звоните 87011234567890", "Звоните восемь семь ноль один один два три четыре пять шесть семь восемь девять ноль"),
            ("Файл M2 готов", "Файл M два готов"),
            ("0,5 л", "ноль целых пять десятых литра"),
            ("5 минут, 5 метров", "пять минут, пять метров"),
            ("2+2=4", "два+два равно четыре"),
        ] {
            assert_eq!(speakable(text), want, "{text}");
        }
    }

    #[test]
    fn markup_and_links_are_silent() {
        for (text, want) in [
            ("Это **важно**, `код`", "Это важно , код"),
            ("- Молоко 🥛", "Молоко"),
            ("Смотрите https://example.com/x.", "Смотрите."),
            ("Нашёл [три сайта](https://example.com/a-1) и [карту](x).", "Нашёл три сайта и карту."),
            ("Wi‑Fi подключён, т.е. работает", "вай-фай подключён, то есть работает"),
            ("Открыл браузер.", "Открыл браузэр."),
        ] {
            assert_eq!(speakable(text).replace(" ,", ","), want.replace(" ,", ","), "{text}");
        }
    }

    #[test]
    fn sentences_come_as_soon_as_they_are_ready() {
        let mut r = Reader::default();
        assert!(r.push("Готово. ").is_empty());
        assert_eq!(r.push("О"), ["Готово."]);
        assert_eq!(r.push("ткрыл 3.5 окна!\n"), ["Открыл три и пять десятых окна!"]);
        assert_eq!(read(&["Сейчас 25 декабря 2026 г. Среда."]).len(), 1);
        assert_eq!(read(&["1. Молоко\n2. Хлеб"]), ["один. Молоко", "два. Хлеб"]);
        assert_eq!(read(&["Да! Нет? Может…"]), ["Да!", "Нет?", "Может."]);
        assert!(read(&[" \n", "***", "\n🙂"]).is_empty());
    }

    #[test]
    fn sources_and_code_stay_on_screen() {
        assert_eq!(read(&["Курс растёт.\n\nИсточ", "ники:\nБанк\nhttps://bank.kz\n"]), ["Курс растёт."]);
        assert_eq!(read(&["Вот:\n```\nrm -rf\n```\nГотово"]), ["Вот:", "Готово"]);
    }

    #[test]
    fn long_answer_is_cut() {
        let long = read(&["Одно и то же предложение, которое повторяется. ".repeat(100).as_str()]);
        assert_eq!(long.last().unwrap(), REST);
        assert!(long.iter().map(|s| s.chars().count()).sum::<usize>() < LIMIT + LONG);
        // Без точек тоже говорит по частям.
        assert!(read(&["слово, ".repeat(60).as_str()]).len() > 1);
    }

    #[test]
    fn nothing_panics() {
        for t in ["", "-", "$", "°", "1", "1:", "1.", "1,", "1.2.", "00:99", "9 999", "1\u{a0}000", "–5", "№5", "99999999999999999999999", "a1b2", "1..2", "12:3", "5 г", "2026 г", "2026 г.", "«"] {
            read(&[t]);
            t.char_indices().for_each(|(i, _)| {
                read(&[&t[..i], &t[i..]]);
            });
        }
    }
}
