//! Русские числа словами. espeak-ng внутри Piper читает «512,4» как «512 и 4», а «10 000» как «десять ноль ноль ноль».

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gender {
    He,
    She,
    It,
}

const ONES: [&str; 20] = [
    "", "один", "два", "три", "четыре", "пять", "шесть", "семь", "восемь", "девять", "десять", "одиннадцать", "двенадцать", "тринадцать", "четырнадцать", "пятнадцать", "шестнадцать", "семнадцать", "восемнадцать", "девятнадцать",
];
const TENS: [&str; 10] = ["", "", "двадцать", "тридцать", "сорок", "пятьдесят", "шестьдесят", "семьдесят", "восемьдесят", "девяносто"];
const HUNDREDS: [&str; 10] = ["", "сто", "двести", "триста", "четыреста", "пятьсот", "шестьсот", "семьсот", "восемьсот", "девятьсот"];
/// Основы порядковых: «двадцат» + «ого».
const ORDINAL: [&str; 20] = [
    "", "перв", "втор", "трет", "четверт", "пят", "шест", "седьм", "восьм", "девят", "десят", "одиннадцат", "двенадцат", "тринадцат", "четырнадцат", "пятнадцат", "шестнадцат", "семнадцат", "восемнадцат", "девятнадцат",
];
const ORDINAL_TENS: [&str; 10] = ["", "", "двадцат", "тридцат", "сороков", "пятидесят", "шестидесят", "семидесят", "восьмидесят", "девяност"];

/// Форма слова при числе: «1 рубль, 2 рубля, 5 рублей».
pub fn form<'a>(n: u64, one: &'a str, few: &'a str, many: &'a str) -> &'a str {
    match (n % 100, n % 10) {
        (11..=14, _) => many,
        (_, 1) => one,
        (_, 2..=4) => few,
        _ => many,
    }
}

fn below_thousand(n: u64, gender: Gender, out: &mut Vec<&'static str>) {
    let (hundreds, rest) = (n as usize / 100, n as usize % 100);
    out.push(HUNDREDS[hundreds]);
    let ones = if rest < 20 {
        rest
    } else {
        out.push(TENS[rest / 10]);
        rest % 10
    };
    out.push(match (ones, gender) {
        (1, Gender::She) => "одна",
        (1, Gender::It) => "одно",
        (2, Gender::She) => "две",
        _ => ONES[ones],
    });
}

pub fn cardinal(n: u64, gender: Gender) -> String {
    if n == 0 {
        return "ноль".into();
    }
    let mut out = Vec::new();
    for (size, gender, one, few, many) in [
        (1_000_000_000, Gender::He, "миллиард", "миллиарда", "миллиардов"),
        (1_000_000, Gender::He, "миллион", "миллиона", "миллионов"),
        (1_000, Gender::She, "тысяча", "тысячи", "тысяч"),
    ] {
        let part = n / size % 1000;
        if part > 0 {
            // «Тысяча тенге», а не «одна тысяча тенге».
            if part > 1 || n / size > 1 {
                below_thousand(part, gender, &mut out);
            }
            out.push(form(part, one, few, many));
        }
    }
    below_thousand(n % 1000, gender, &mut out);
    join(&out)
}

/// «двадцать пят» + «ого». Для 1–2999, без круглых сотен и тысяч, кроме 1900 и 2000.
pub fn ordinal(n: u64, ending: Ending) -> Option<String> {
    let rest = n as usize % 100;
    let (whole, stem) = match (n, rest) {
        (2000, _) => (0, "двухтысячн"),
        (1900, _) => (1000, "девятисот"),
        (0 | 3000.., _) | (_, 0) => return None,
        (_, ..20) => (n - rest as u64, ORDINAL[rest]),
        _ if rest % 10 == 0 => (n - rest as u64, ORDINAL_TENS[rest / 10]),
        _ => (n - rest as u64 % 10, ORDINAL[rest % 10]),
    };
    let mut out = if whole > 0 { cardinal(whole, Gender::He) + " " } else { String::new() };
    out += stem;
    out += match (stem, ending) {
        ("трет", Ending::First) => "ий",
        ("трет", Ending::Of) => "ьего",
        ("трет", Ending::In) => "ьем",
        ("втор" | "шест" | "седьм" | "восьм" | "сороков", Ending::First) => "ой",
        (_, Ending::First) => "ый",
        (_, Ending::Of) => "ого",
        (_, Ending::In) => "ом",
    };
    Some(out)
}

#[derive(Clone, Copy, Debug)]
pub enum Ending {
    /// «шестой год»
    First,
    /// «шестого года»
    Of,
    /// «в шестом году»
    In,
}

/// Дробная часть: `04` это «четыре сотых».
pub fn fraction(digits: &str) -> Option<String> {
    let n: u64 = digits.parse().ok()?;
    let (one, many) = match digits.len() {
        1 => ("десятая", "десятых"),
        2 => ("сотая", "сотых"),
        3 => ("тысячная", "тысячных"),
        _ => return None,
    };
    Some(format!("{} {}", cardinal(n, Gender::She), form(n, one, many, many)))
}

pub fn by_digit(digits: &str) -> String {
    let words: Vec<&str> = digits.bytes().filter(u8::is_ascii_digit).map(|d| if d == b'0' { "ноль" } else { ONES[usize::from(d - b'0')] }).collect();
    join(&words)
}

fn join(words: &[&str]) -> String {
    words.iter().filter(|w| !w.is_empty()).copied().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cardinals() {
        for (n, g, want) in [
            (0, Gender::He, "ноль"),
            (21, Gender::She, "двадцать одна"),
            (112, Gender::He, "сто двенадцать"),
            (1000, Gender::He, "тысяча"),
            (2026, Gender::He, "две тысячи двадцать шесть"),
            (21_000, Gender::He, "двадцать одна тысяча"),
            (1_001_002, Gender::She, "миллион одна тысяча две"),
            (5_300_000_000, Gender::He, "пять миллиардов триста миллионов"),
        ] {
            assert_eq!(cardinal(n, g), want);
        }
    }

    #[test]
    fn ordinals() {
        for (n, e, want) in [
            (1, Ending::Of, "первого"),
            (3, Ending::Of, "третьего"),
            (25, Ending::Of, "двадцать пятого"),
            (30, Ending::Of, "тридцатого"),
            (2026, Ending::First, "две тысячи двадцать шестой"),
            (2027, Ending::In, "две тысячи двадцать седьмом"),
            (1940, Ending::First, "тысяча девятьсот сороковой"),
            (2000, Ending::Of, "двухтысячного"),
        ] {
            assert_eq!(ordinal(n, e).as_deref(), Some(want));
        }
        assert_eq!(ordinal(1700, Ending::First), None);
    }

    #[test]
    fn fractions() {
        assert_eq!(fraction("4").as_deref(), Some("четыре десятых"));
        assert_eq!(fraction("01").as_deref(), Some("одна сотая"));
        assert_eq!(fraction("1234"), None);
        assert_eq!(by_digit("007"), "ноль ноль семь");
    }
}
