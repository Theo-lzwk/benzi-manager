use chrono::{Datelike, Local, NaiveDate, TimeZone};
use unicode_normalization::UnicodeNormalization;

fn number(text: &str) -> Option<u32> {
    (!text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn year(text: &str) -> Option<i32> {
    (text.len() == 4)
        .then(|| {
            number(text)
                .map(|value| value as i32)
                .filter(|value| *value > 0)
        })
        .flatten()
}

fn month_range(year: i32, month: u32) -> Option<(NaiveDate, NaiveDate)> {
    let start = NaiveDate::from_ymd_opt(year, month, 1)?;
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)?
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)?
    };
    Some((start, next.pred_opt()?))
}

fn explicit_range(name: &str) -> Option<(NaiveDate, NaiveDate)> {
    match name.as_bytes() {
        [_, _, _, _, b'.', _, _] => month_range(year(name.get(..4)?)?, number(name.get(5..)?)?),
        [_, _, _, _, _, _] | [_, _, _, _, _, _, b'x', b'x'] => {
            month_range(year(name.get(..4)?)?, number(name.get(4..6)?)?)
        }
        [_, _, _, _, _, _, _, _] => {
            let day = NaiveDate::from_ymd_opt(
                year(name.get(..4)?)?,
                number(name.get(4..6)?)?,
                number(name.get(6..)?)?,
            )?;
            Some((day, day))
        }
        _ => None,
    }
}

fn month_day(text: &str) -> Option<(u32, u32)> {
    let (month, day) = text.split_once('.')?;
    (month.len() == 2 && day.len() == 2).then_some(())?;
    Some((number(month)?, number(day)?))
}

fn short_range(name: &str) -> Option<((u32, u32), (u32, u32))> {
    let (start, end) = name.split_once('-')?;
    let (start_month, start_day) = month_day(start)?;
    let (end_month, end_day) = month_day(end).or_else(|| {
        (end.len() == 2)
            .then(|| Some((start_month, number(end)?)))
            .flatten()
    })?;
    Some(((start_month, start_day), (end_month, end_day)))
}

// 保留日期形状，避免无效日期被误认成编号开头的出版类型。
pub(super) fn looks_like_date(name: &str) -> bool {
    short_range(name).is_some()
        || name.split_once('.').is_some_and(|(year, month)| {
            year.len() == 4 && month.len() == 2 && number(year).is_some() && number(month).is_some()
        })
}

pub(super) fn range(
    path: &str,
    root_name: &str,
    scanned_at: i64,
) -> Option<(NaiveDate, NaiveDate)> {
    let mut names = path.rsplit('/');
    let name: String = names.next()?.nfkc().collect();
    if let Some(range) = explicit_range(&name) {
        return Some(range);
    }

    let ((start_month, start_day), (end_month, end_day)) = short_range(&name)?;
    let inferred = names.chain([root_name]).find_map(|name| {
        let name: String = name.nfkc().collect();
        year(&name).or_else(|| explicit_range(&name).map(|(start, _)| start.year()))
    });
    let year = inferred.or_else(|| {
        Local
            .timestamp_millis_opt(scanned_at)
            .single()
            .map(|d| d.year())
    })?;
    let start = NaiveDate::from_ymd_opt(year, start_month, start_day)?;
    let end_year = year + i32::from(end_month < start_month);
    let end = NaiveDate::from_ymd_opt(end_year, end_month, end_day)?;
    (start <= end).then_some((start, end))
}

pub(super) fn acquired_at(path: &str, root_name: &str, scanned_at: i64) -> Option<i64> {
    let (start, _) = range(path, root_name, scanned_at)?;
    Local
        .from_local_datetime(&start.and_hms_opt(0, 0, 0)?)
        .earliest()
        .map(|local| local.timestamp_millis())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ranges_and_converts_local_midnight() {
        let scan = Local
            .from_local_datetime(
                &NaiveDate::from_ymd_opt(2031, 6, 10)
                    .unwrap()
                    .and_hms_opt(12, 0, 0)
                    .unwrap(),
            )
            .single()
            .unwrap()
            .timestamp_millis();
        let cases = [
            ("202402", "合成根", (2024, 2, 1), (2024, 2, 29)),
            ("202502xx", "合成根", (2025, 2, 1), (2025, 2, 28)),
            ("20250412", "合成根", (2025, 4, 12), (2025, 4, 12)),
            ("2025.12", "合成根", (2025, 12, 1), (2025, 12, 31)),
            ("2024/子类/02.28-29", "合成根", (2024, 2, 28), (2024, 2, 29)),
            ("202411/12.30-01.02", "合成根", (2024, 12, 30), (2025, 1, 2)),
            ("10.02-06", "2028", (2028, 10, 2), (2028, 10, 6)),
            ("11.10-11.20", "合成根", (2031, 11, 10), (2031, 11, 20)),
        ];
        for (path, root, (sy, sm, sd), (ey, em, ed)) in cases {
            let start = NaiveDate::from_ymd_opt(sy, sm, sd).unwrap();
            let end = NaiveDate::from_ymd_opt(ey, em, ed).unwrap();
            assert_eq!(range(path, root, scan), Some((start, end)), "{path}");
            let midnight = start.and_hms_opt(0, 0, 0).unwrap();
            let expected = Local
                .from_local_datetime(&midnight)
                .earliest()
                .map(|date| date.timestamp_millis());
            assert_eq!(acquired_at(path, root, scan), expected, "{path}");
        }
    }
}
