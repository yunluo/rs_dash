//! 轻量本地/UTC 时间工具（替代 chrono，仅需格式化与按天清理）。
//!
//! 通过 Win32 `GetLocalTime` / `GetSystemTime` 取时间；日期换算使用
//! Howard Hinnant 的 civil-from-days 算法，闰年/世纪边界与标准一致。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DateTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
    pub millis: u32,
}

/// [`DateTime::timestamp`] 输出的字节数（`YYYY-MM-DD HH:MM:SS` 全 ASCII），
/// 供日志头部按常量计算列宽/分段，无需先格式化成字符串再取长度。
pub const TIMESTAMP_BYTES: usize = 19;

impl DateTime {
    /// `YYYYMMDD`
    pub fn ymd(&self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }

    /// `YYYY-MM-DD HH:MM:SS`（消息日志时间戳）
    pub fn timestamp(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// `YYYY-MM-DD HH:MM:SS.mmm`（日志文件行前缀）
    pub fn log_timestamp(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            self.year, self.month, self.day, self.hour, self.minute, self.second, self.millis
        )
    }

    /// `YYYYMMDD_HHMMSS`（导出文件默认名）
    pub fn compact_stamp(&self) -> String {
        format!(
            "{:04}{:02}{:02}_{:02}{:02}{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }

    /// 自 1970-01-01 起的天数（用于按天清理比较）
    pub fn days_since_epoch(&self) -> i64 {
        days_from_civil(self.year, self.month, self.day)
    }
}

/// 公历日期 → 1970-01-01 起的天数（Howard Hinnant 算法）
pub fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as i64; // [0, 399]
    let mp = if m > 2 { m - 3 } else { m + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1; // [0, 365]
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
    era as i64 * 146097 + doe - 719468
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap(year) => 29,
        2 => 28,
        _ => 0,
    }
}

/// 解析 `YYYYMMDD` 为自 epoch 天数；格式或日期非法返回 None。
pub fn parse_ymd_days(stem: &str) -> Option<i64> {
    if stem.len() != 8 || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let year: i32 = stem[0..4].parse().ok()?;
    let month: u32 = stem[4..6].parse().ok()?;
    let day: u32 = stem[6..8].parse().ok()?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    Some(days_from_civil(year, month, day))
}

#[cfg(windows)]
fn from_systemtime(st: windows_sys::Win32::Foundation::SYSTEMTIME) -> DateTime {
    DateTime {
        year: st.wYear as i32,
        month: st.wMonth as u32,
        day: st.wDay as u32,
        hour: st.wHour as u32,
        minute: st.wMinute as u32,
        second: st.wSecond as u32,
        millis: st.wMilliseconds as u32,
    }
}

/// 当前本地时间。
#[cfg(windows)]
pub fn now_local() -> DateTime {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::GetLocalTime;
    // SAFETY: SYSTEMTIME 全为整数，零初始化有效。
    let mut st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: 指针指向调用栈上存活的局部变量；GetLocalTime 只写入该结构且不会失败。
    unsafe { GetLocalTime(&mut st) };
    from_systemtime(st)
}

#[cfg(test)]
mod tests {
    use super::{days_from_civil, parse_ymd_days, DateTime};

    #[test]
    fn days_from_civil_known_epochs() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(days_from_civil(2000, 1, 1), 10957);
        // 闰年 2 月 29 日：2024-02-28 +1 天 = 2024-02-29，+2 天 = 2024-03-01
        let feb28 = days_from_civil(2024, 2, 28);
        assert_eq!(days_from_civil(2024, 2, 29), feb28 + 1);
        assert_eq!(days_from_civil(2024, 3, 1), feb28 + 2);
        // 平年 2 月 28 日 +1 天 = 3 月 1 日
        let flat = days_from_civil(2023, 2, 28);
        assert_eq!(days_from_civil(2023, 3, 1), flat + 1);
        // 跨年
        assert_eq!(
            days_from_civil(2027, 1, 1),
            days_from_civil(2026, 12, 31) + 1
        );
    }

    #[test]
    fn parse_ymd_validates_format_and_leap() {
        assert_eq!(parse_ymd_days("19700101"), Some(0));
        assert_eq!(
            parse_ymd_days("20240229"),
            Some(days_from_civil(2024, 2, 29))
        );
        assert_eq!(parse_ymd_days("20230229"), None, "平年无 2 月 29 日");
        assert_eq!(parse_ymd_days("20261301"), None, "非法月份");
        assert_eq!(parse_ymd_days("20260100"), None, "非法日");
        assert_eq!(parse_ymd_days("2026010"), None);
        assert_eq!(parse_ymd_days("2026abcd"), None);
    }

    #[test]
    fn formats_datetime() {
        let dt = DateTime {
            year: 2026,
            month: 12,
            day: 18,
            hour: 9,
            minute: 5,
            second: 7,
            millis: 42,
        };
        assert_eq!(dt.ymd(), "20261218");
        assert_eq!(dt.timestamp(), "2026-12-18 09:05:07");
        assert_eq!(dt.log_timestamp(), "2026-12-18 09:05:07.042");
        assert_eq!(dt.compact_stamp(), "20261218_090507");
        assert_eq!(dt.days_since_epoch(), days_from_civil(2026, 12, 18));
    }
}
