//! Счёт без модели (ADR 0046): «сколько будет 17 умножить на 23» отвечает код, сразу и без ошибок.
//! Разбор выражения перенесён из калькулятора Gleam OS (MIT), см. THIRD_PARTY_NOTICES.md.
//!
//! Первая ступень маршрутизатора: `answer` либо отвечает, либо молчит, и тогда просьба идёт дальше.
//! Молчит при любом лишнем слове: лучше отдать модели, чем посчитать не то.

/// Длиннее это уже не пример.
const MAX: usize = 160;
const DEPTH: u8 = 64;

const ASKS: &[&str] = &["сколько будет", "сколько это будет", "сколько получится", "чему равно", "посчитай", "подсчитай", "вычисли", "сколько", "what is", "what's", "calculate"];

/// Слова вместо знаков. Длинные раньше коротких.
const WORDS: &[(&str, &str)] = &[
    ("умножить на", "*"),
    ("умножь на", "*"),
    ("помножить на", "*"),
    ("разделить на", "/"),
    ("поделить на", "/"),
    ("делить на", "/"),
    ("в степени", "^"),
    ("в квадрате", "^2"),
    ("в кубе", "^3"),
    ("процентов от", "%"),
    ("процента от", "%"),
    ("процент от", "%"),
    ("% от", "%"),
    ("% of", "%"),
    ("percent of", "%"),
    ("плюс", "+"),
    ("минус", "-"),
    ("multiplied by", "*"),
    ("divided by", "/"),
    ("plus", "+"),
    ("minus", "-"),
    ("times", "*"),
    ("×", "*"),
    ("·", "*"),
    ("÷", "/"),
    ("−", "-"),
    (" x ", "*"),
    (" х ", "*"),
    (" на ", "?"),
];

/// Ответ человеку или `None`, если это не пример.
pub fn answer(said: &str) -> Option<String> {
    if said.chars().count() > MAX {
        return None;
    }
    let lower = said.to_lowercase().replace('ё', "е");
    let mut s = lower.trim().trim_end_matches([' ', '?', '.', '!', '=']).trim();
    let asked = ASKS.iter().find_map(|a| s.strip_prefix(a).filter(|r| r.starts_with([' ', ':'])));
    let forced = asked.is_some() || s.starts_with('=') || lower.trim_end().ends_with('=');
    s = asked.unwrap_or(s).trim_start_matches([' ', ':', '=']);
    // «2026-12-29», «8-777-123», «1/2»: без просьбы посчитать это дата, номер или дробь.
    if !forced && !s.contains([' ', '+', '*', '^', '%', '(']) && s.chars().all(|c| c.is_ascii_digit() || "-/.,".contains(c)) {
        return None;
    }
    let mut text = format!(" {s} ");
    // «на» без глагола знаком не считается: «поделить на» уже заменено, остальное отдаёт пример модели.
    for (word, sign) in WORDS {
        text = text.replace(word, sign);
    }
    let chars: Vec<char> = comma(&text)?.chars().filter(|c| !c.is_whitespace()).collect();
    if !text.contains(['+', '-', '*', '/', '^', '%']) || spaced_numbers(&text) {
        return None;
    }
    let mut p = Parser { s: &chars, at: 0, depth: 0, zero: false };
    let value = p.expr();
    if p.zero {
        return Some("На ноль делить нельзя".into());
    }
    let value = value.filter(|_| p.at == chars.len())?;
    Some(format!("Получается {}", written(value)?))
}

/// Десятичная запятая: только между цифрами, иначе это перечисление.
fn comma(s: &str) -> Option<String> {
    let c: Vec<char> = s.chars().collect();
    let digit = |i: Option<usize>| i.and_then(|i| c.get(i)).is_some_and(char::is_ascii_digit);
    c.iter().enumerate().map(|(i, &x)| match x {
        ',' if digit(i.checked_sub(1)) && digit(Some(i + 1)) => Some('.'),
        ',' => None,
        x => Some(x),
    }).collect()
}

/// «10 20»: два числа подряд без знака не склеиваются в «1020».
fn spaced_numbers(s: &str) -> bool {
    let words: Vec<&str> = s.split_whitespace().collect();
    words.windows(2).any(|w| w[0].ends_with(|c: char| c.is_ascii_digit()) && w[1].starts_with(|c: char| c.is_ascii_digit() || c == '.'))
}

struct Parser<'a> {
    s: &'a [char],
    at: usize,
    depth: u8,
    zero: bool,
}

impl Parser<'_> {
    fn eat(&mut self, c: char) -> bool {
        let yes = self.s.get(self.at) == Some(&c);
        self.at += usize::from(yes);
        yes
    }

    fn expr(&mut self) -> Option<f64> {
        let mut v = self.term()?;
        loop {
            if self.eat('+') {
                v += self.term()?;
            } else if self.eat('-') {
                v -= self.term()?;
            } else {
                return v.is_finite().then_some(v);
            }
        }
    }

    fn term(&mut self) -> Option<f64> {
        let mut v = self.power()?;
        loop {
            if self.eat('*') {
                v *= self.power()?;
            } else if self.eat('/') {
                let by = self.power()?;
                if by == 0.0 {
                    self.zero = true;
                    return None;
                }
                v /= by;
            } else if self.eat('%') {
                // «15% от 200». У Gleam здесь остаток от деления, людям нужны проценты.
                v = v / 100.0 * self.power()?;
            } else {
                return v.is_finite().then_some(v);
            }
        }
    }

    fn power(&mut self) -> Option<f64> {
        let base = self.atom()?;
        if !self.eat('^') {
            return Some(base);
        }
        // Степень считается справа налево.
        self.depth += 1;
        if self.depth > DEPTH {
            return None;
        }
        let v = base.powf(self.power()?);
        self.depth -= 1;
        v.is_finite().then_some(v)
    }

    fn atom(&mut self) -> Option<f64> {
        self.depth += 1;
        if self.depth > DEPTH {
            return None;
        }
        let v = if self.eat('+') {
            self.atom()?
        } else if self.eat('-') {
            -self.atom()?
        } else if self.eat('(') {
            let v = self.expr()?;
            if !self.eat(')') {
                return None;
            }
            v
        } else {
            let from = self.at;
            while self.s.get(self.at).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
                self.at += 1;
            }
            self.s[from..self.at].iter().collect::<String>().parse().ok()?
        };
        self.depth -= 1;
        v.is_finite().then_some(v)
    }
}

/// До шести знаков после запятой, без лишних нулей. Слишком большое число точно не записать.
fn written(v: f64) -> Option<String> {
    if v.abs() >= 1e15 || (v != 0.0 && v.abs() < 5e-7) {
        return None;
    }
    let text = format!("{v:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    Some(if text == "-0" { "0".into() } else { text.replace('.', ",") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts() {
        for (said, want) in [
            ("2+2", "4"),
            ("Сколько будет 17 умножить на 23?", "391"),
            ("посчитай: (1200 + 300) / 4", "375"),
            ("сколько будет 2,5 плюс 2,5", "5"),
            ("15% от 200", "30"),
            ("сколько будет 7 процентов от 1500", "105"),
            ("2 в степени 10", "1024"),
            ("12 в квадрате =", "144"),
            ("100 разделить на 3", "33,333333"),
            ("5 х 6", "30"),
            ("what is 9 times 9", "81"),
            ("=-5+2", "-3"),
            ("2^3^2", "512"),
            ("посчитай 10-3", "7"),
            ("10 - 3", "7"),
        ] {
            assert_eq!(answer(said), Some(format!("Получается {want}")), "{said}");
        }
        assert_eq!(answer("5 разделить на 0").as_deref(), Some("На ноль делить нельзя"));
    }

    #[test]
    fn everything_else_goes_further() {
        for said in [
            "", "Привет", "5", "сколько будет 5", "сколько времени", "2026-12-29", "8-777-123-45-67", "1/2", "10 20 + 1",
            "поставь будильник на 7", "сколько будет 2+2 яблока", "громкость 30%", "2+", "(2+2", "1, 2 + 3", "5 на 6",
            "сколько будет 9^9^9", "rm -rf /", "Раздели 10 яблок на 2",
        ] {
            assert_eq!(answer(said), None, "{said}");
        }
        let deep = format!("{}1+1{}", "(".repeat(70), ")".repeat(70));
        assert_eq!(answer(&deep), None);
    }
}
