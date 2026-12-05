//! 供应用使用的本地日历与时间戳。

use chrono::{DateTime, Duration, Local, NaiveDate};

/// 一次本地时钟读数，包含时区偏移。
pub struct LocalTime(DateTime<Local>);

impl LocalTime {
    /// 读取系统的本地时间。
    pub fn now() -> Self {
        Self(Local::now())
    }

    /// 格式化为带毫秒和时区偏移的时间戳。
    pub fn timestamp(&self) -> String {
        self.0.format("%Y-%m-%d %H:%M:%S%.3f %:z").to_string()
    }

    /// 返回本地日历日期，格式为 YYYYMMDD。
    pub fn date(&self) -> String {
        self.0.format("%Y%m%d").to_string()
    }

    /// 返回向前指定天数的本地日历日期。日期超出范围时返回空值。
    pub fn date_days_ago(&self, days: u32) -> Option<String> {
        self.0
            .naive_local()
            .date()
            .checked_sub_signed(Duration::days(i64::from(days)))
            .map(|date| date.format("%Y%m%d").to_string())
    }
}

/// 验证 YYYYMMDD 是否是日历日期。
pub fn valid_compact_date(date: &str) -> bool {
    date.len() == 8
        && date.bytes().all(|b| b.is_ascii_digit())
        && NaiveDate::parse_from_str(date, "%Y%m%d").is_ok()
}

#[cfg(test)]
mod tests {
    use super::LocalTime;

    #[test]
    fn date_days_ago_returns_none_outside_calendar_range() {
        let now = LocalTime::now();
        assert_eq!(now.date_days_ago(0), Some(now.date()));
        assert_eq!(now.date_days_ago(u32::MAX), None);
    }
}
