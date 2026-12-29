//! Ступень железа, ADR 0045: читает то, что при загрузке записал `agos-hwprobe`.
//! Нет файла (сборка без него, проверка в контейнере): всё как раньше.

use std::fs;

pub const PATH: &str = "/run/agos/tier";
/// Без файла модель уходит из памяти после пяти минут без просьб.
const IDLE_S: u64 = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    /// Модели нет места в памяти.
    None,
    /// Только встроенная.
    Small,
    /// Можно и сильнее встроенной.
    Large,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hw {
    pub tier: Tier,
    /// Секунд без просьб до выгрузки модели. Ноль: не выгружать.
    pub idle_s: u64,
}

impl Hw {
    pub fn read() -> Hw {
        Hw::parse(&fs::read_to_string(PATH).unwrap_or_default())
    }

    fn parse(text: &str) -> Hw {
        let value = |name: &str| text.lines().find_map(|l| l.strip_prefix(name)?.strip_prefix('='));
        let tier = match value("tier") {
            Some("none") => Tier::None,
            Some("small") => Tier::Small,
            _ => Tier::Large,
        };
        Hw { tier, idle_s: value("idle").and_then(|v| v.parse().ok()).unwrap_or(IDLE_S) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_what_hwprobe_wrote() {
        assert_eq!(Hw::parse("tier=small\neffects=less\nidle=30\n"), Hw { tier: Tier::Small, idle_s: 30 });
        assert_eq!(Hw::parse("tier=none\n").tier, Tier::None);
        assert_eq!(Hw::parse(""), Hw { tier: Tier::Large, idle_s: 300 });
    }
}
