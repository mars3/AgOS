//! Время без библиотек. Часы AgOS идут по местному времени ПК, пояса система пока не знает.

use std::time::{SystemTime, UNIX_EPOCH};

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// Год, месяц, день, час, минута, секунда.
pub fn parts(secs: u64) -> [u64; 6] {
    let (days, s) = (secs / 86400 + 719_468, secs % 86400);
    let era = days / 146_097;
    let doe = days % 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    [yoe + era * 400 + u64::from(month <= 2), month, doy - (153 * mp + 2) / 5 + 1, s / 3600, s / 60 % 60, s % 60]
}

pub fn iso(secs: u64) -> String {
    let [y, mo, d, h, m, s] = parts(secs);
    format!("{y:04}-{mo:02}-{d:02}T{h:02}:{m:02}:{s:02}")
}

/// Обратно к `iso`. Несуществующие числа вроде 31 февраля не принимаются.
pub fn from_iso(s: &str) -> Option<u64> {
    let n: Vec<u64> = s.split(['-', 'T', ':']).map(|p| p.parse().ok()).collect::<Option<_>>()?;
    let [y, mo, d, h, m, sec] = n[..] else { return None };
    if !(1970..3000).contains(&y) || !(1..=12).contains(&mo) || h > 23 || m > 59 || sec > 59 {
        return None;
    }
    let y = y - u64::from(mo <= 2);
    let doy = (153 * (if mo > 2 { mo - 3 } else { mo + 9 }) + 2) / 5 + d.checked_sub(1)?;
    let days = (y / 400 * 146_097 + y % 400 * 365 + y % 400 / 4 - y % 400 / 100 + doy).checked_sub(719_468)?;
    let secs = days * 86400 + h * 3600 + m * 60 + sec;
    (iso(secs) == s).then_some(secs)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        assert_eq!(iso(0), "1970-01-01T00:00:00");
        assert_eq!(iso(951_782_400), "2000-02-29T00:00:00");
        assert_eq!(iso(1_798_125_339), "2026-12-24T15:15:39");
        for t in [0, 951_782_400, 1_798_125_339, 1_740_787_199] {
            assert_eq!(from_iso(&iso(t)), Some(t));
        }
        for bad in ["2026-02-31T07:00:00", "2026-13-01T07:00:00", "2026-12-24T24:00:00", "2026-12-24", "2026-12-00T07:00:00"] {
            assert_eq!(from_iso(bad), None, "{bad}");
        }
    }
}
