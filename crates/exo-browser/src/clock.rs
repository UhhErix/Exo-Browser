//! Local dates and times for the history list and a blank tab's clock, without a time zone
//! database: Windows says how far local time is from UTC right now, whether its clock reads 12
//! or 24 hours, and whether its dates put the day or the month first.

const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];

/// Two zones can agree on the time now and disagree earlier today. Include
/// the Windows zone identity and rules when caching local visit times.
#[derive(PartialEq, Eq)]
pub struct TimeZone {
    key: [u16; 128],
    fixed: bool,
    biases: [i32; 3],
    standard: [u16; 8],
    daylight: [u16; 8],
}

pub fn time_zone() -> Option<TimeZone> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::SYSTEMTIME;
        use windows_sys::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation, TIME_ZONE_ID_INVALID};
        // SAFETY: Windows fills this plain structure, including its fixed-size UTF-16 key.
        let mut zone: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: the output buffer has the required size and alignment.
        if unsafe { GetDynamicTimeZoneInformation(&mut zone) } == TIME_ZONE_ID_INVALID { return None }
        let rule = |t: SYSTEMTIME| [t.wYear, t.wMonth, t.wDayOfWeek, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds];
        Some(TimeZone {
            key: zone.TimeZoneKeyName, fixed: zone.DynamicDaylightTimeDisabled != 0,
            biases: [zone.Bias, zone.StandardBias, zone.DaylightBias],
            standard: rule(zone.StandardDate), daylight: rule(zone.DaylightDate),
        })
    }
    #[cfg(not(windows))]
    { None }
}

/// Seconds to add to UTC for local time.
pub fn local_offset() -> i64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        // SAFETY: the struct is plain data the call fills in.
        let mut tz: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
        // SAFETY: tz is a valid, writable TIME_ZONE_INFORMATION.
        let kind = unsafe { GetTimeZoneInformation(&mut tz) };
        let bias = tz.Bias + if kind == 2 { tz.DaylightBias } else if kind == 1 { tz.StandardBias } else { 0 };
        -(bias as i64) * 60
    }
    #[cfg(not(windows))]
    { 0 }
}

/// Seconds to add to UTC for local time at `unix` (daylight saving as it was then).
pub fn offset_at(unix: i64) -> i64 {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime};
        const EPOCH: i64 = 11_644_473_600;
        let Some(ticks) = unix.checked_add(EPOCH).filter(|t| *t >= 0).and_then(|t| t.checked_mul(10_000_000))
            else { return local_offset() };
        let ft = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
        // SAFETY: plain data the calls fill in; null asks for the current time zone's rules.
        let local = unsafe {
            let (mut utc, mut local): (SYSTEMTIME, SYSTEMTIME) = (std::mem::zeroed(), std::mem::zeroed());
            let mut lft: FILETIME = std::mem::zeroed();
            if FileTimeToSystemTime(&ft, &mut utc) == 0 || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut local) == 0
                || SystemTimeToFileTime(&local, &mut lft) == 0 { return local_offset() }
            ((i64::from(lft.dwHighDateTime) << 32) | i64::from(lft.dwLowDateTime)) / 10_000_000 - EPOCH
        };
        local - unix
    }
    #[cfg(not(windows))]
    { let _ = unix; 0 }
}

/// Seconds since 1970 in local time at `unix`.
pub fn local_at(unix: i64) -> i64 { unix.saturating_add(offset_at(unix)) }

/// Year, month (1-12) and day of a count of days since 1970-01-01 (Howard Hinnant's algorithm).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// "Today", "Yesterday" or "December 14" ("14 December" where days come first, with the year when
/// it isn't this one), and "14:05" (or "2:05 PM").
/// Convert "now" once for the whole list, so every row uses the same day.
pub fn day_and_time(unix: i64, now_local: i64) -> (String, String) {
    day_and_time_local(local_at(unix), now_local)
}

/// "14:05", or "2:05 PM" on a 12-hour clock.
pub fn time_of_day(local: i64) -> String { time_on(local, twelve_hour(), true) }

fn time_on(local: i64, twelve: bool, half: bool) -> String {
    let secs = local.rem_euclid(86_400);
    let (h, m) = (secs / 3600, secs % 3600 / 60);
    if !twelve { return format!("{h:02}:{m:02}") }
    let shown = format!("{}:{m:02}", (h + 11) % 12 + 1);
    if half { format!("{shown} {}", if h < 12 { "AM" } else { "PM" }) } else { shown }
}

/// Whether times read on a 12-hour clock: the user's short time format in Windows, read once.
/// 24-hour when it can't be read.
pub fn twelve_hour() -> bool {
    static TWELVE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *TWELVE.get_or_init(|| short_time_format().is_some_and(|f| reads_twelve_hour(&f)))
}

fn short_time_format() -> Option<String> {
    #[cfg(windows)]
    { locale_format(windows_sys::Win32::Globalization::LOCALE_SSHORTTIME) }
    #[cfg(not(windows))]
    { None }
}

/// Whether dates put the day before the month: the user's long date format in Windows, read
/// once. Month first when it can't be read.
pub fn day_first() -> bool {
    static FIRST: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *FIRST.get_or_init(|| long_date_format().is_some_and(|f| reads_day_first(&f)))
}

fn long_date_format() -> Option<String> {
    #[cfg(windows)]
    { locale_format(windows_sys::Win32::Globalization::LOCALE_SLONGDATE) }
    #[cfg(not(windows))]
    { None }
}

#[cfg(windows)]
fn locale_format(kind: u32) -> Option<String> {
    use windows_sys::Win32::Globalization::GetLocaleInfoEx;
    let mut buf = [0u16; 80];
    // SAFETY: a null name is the user's own locale; the buffer and its length agree.
    let n = unsafe { GetLocaleInfoEx(std::ptr::null(), kind, buf.as_mut_ptr(), buf.len() as i32) };
    (n > 1).then(|| String::from_utf16_lossy(&buf[..n as usize - 1]))
}

/// A Windows date format puts the day first when its `d` or `dd` (not the weekday's `ddd` or
/// `dddd`) comes before its `M` (text in quotes aside).
fn reads_day_first(format: &str) -> bool {
    let mut quoted = false;
    let mut chars = format.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\'' => quoted = !quoted,
            'M' if !quoted => return false,
            'd' if !quoted => {
                let mut run = 1;
                while chars.next_if_eq(&'d').is_some() { run += 1 }
                if run <= 2 { return true }
            }
            _ => {}
        }
    }
    false
}

/// "December 18" or "18 December", with the year when given.
pub fn month_day(month: u32, day: u32, year: Option<i64>) -> String { dated(month, day, year, day_first()) }

fn dated(month: u32, day: u32, year: Option<i64>, day_first: bool) -> String {
    let name = MONTHS[(month.clamp(1, 12) - 1) as usize];
    match (day_first, year) {
        (false, None) => format!("{name} {day}"),
        (false, Some(y)) => format!("{name} {day}, {y}"),
        (true, None) => format!("{day} {name}"),
        (true, Some(y)) => format!("{day} {name} {y}"),
    }
}

/// A Windows time format reads 12 hours when its hours are `h` and 24 when they are `H` (text in
/// quotes aside).
fn reads_twelve_hour(format: &str) -> bool {
    let mut quoted = false;
    for c in format.chars() {
        match c {
            '\'' => quoted = !quoted,
            'h' if !quoted => return true,
            'H' if !quoted => return false,
            _ => {}
        }
    }
    false
}

#[cfg(test)]
pub fn day_and_time_at(unix: i64, now: i64, offset: i64) -> (String, String) { day_and_time_local(unix + offset, now + offset) }

/// As day_and_time, from local seconds since 1970 for the moment and for now.
fn day_and_time_local(local: i64, now_local: i64) -> (String, String) {
    let day = local.div_euclid(86_400);
    let today = now_local.div_euclid(86_400);
    let time = time_of_day(local);
    let label = match today - day {
        0 => "Today".to_string(),
        1 => "Yesterday".to_string(),
        _ => {
            let (y, m, d) = civil(day);
            let (ty, _, _) = civil(today);
            month_day(m, d, (y != ty).then_some(y))
        }
    };
    (label, time)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zone_change_can_preserve_the_current_offset() {
        let mut zone = TimeZone { key: [0; 128], fixed: false, biases: [420, 0, -60], standard: [0; 8], daylight: [0; 8] };
        let other = TimeZone { key: [1; 128], ..zone };
        assert!(zone != other);
        zone.key = other.key;
        assert!(zone == other);
        zone.fixed = true;
        assert!(zone != other);
    }

    #[test]
    fn invalid_import_times_cannot_wrap_or_overflow_local_dates() {
        for t in [i64::MIN, i64::MIN + 1, -11_644_473_601, i64::MAX / 10_000_000, i64::MAX] {
            let local = local_at(t);
            assert!(local.abs_diff(t) <= 86_400);
            assert_eq!(time_on(local, false, true).len(), 5);
            assert!((7..=8).contains(&time_on(local, true, true).len()));
            assert!(!day_and_time(t, 0).0.is_empty());
        }
        assert_eq!(time_on(-1, false, true), "23:59");
        assert_eq!(time_on(-1, true, true), "11:59 PM");
    }

    #[test]
    fn days_and_times() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_440), (2025, 12, 18));
        let now = 1_766_000_000; // 2025-12-17 19:33:20 UTC
        assert_eq!(day_and_time_at(now - 60, now, 0), ("Today".into(), time_of_day(19 * 3600 + 32 * 60)));
        assert_eq!(day_and_time_at(now - 86_400, now, 0).0, "Yesterday");
        assert_eq!(day_and_time_at(now - 3 * 86_400, now, 0).0, month_day(12, 14, None));
        assert_eq!(day_and_time_at(now - 400 * 86_400, now, 0).0, month_day(11, 12, Some(2024)));
        // Five hours ahead of UTC, the evening is already the next day.
        assert_eq!(day_and_time_at(now, now, 5 * 3600), ("Today".into(), time_of_day(33 * 60)));
    }

    #[test]
    fn times_read_on_the_clock_the_system_uses() {
        assert_eq!(time_on(0, true, true), "12:00 AM");
        assert_eq!(time_on(12 * 3600, true, true), "12:00 PM");
        assert_eq!(time_on(19 * 3600 + 32 * 60, true, true), "7:32 PM");
        assert_eq!(time_on(19 * 3600 + 32 * 60, true, false), "7:32");
        assert_eq!(time_on(19 * 3600 + 32 * 60, false, false), "19:32");
        assert_eq!(time_on(33 * 60, false, true), "00:33");
        assert!(reads_twelve_hour("h:mm tt") && reads_twelve_hour("hh:mm tt"));
        assert!(!reads_twelve_hour("HH:mm") && !reads_twelve_hour("H.mm"));
        assert!(!reads_twelve_hour("'h' HH:mm"));
        assert!(!reads_twelve_hour(""));
    }

    #[test]
    fn dates_read_in_the_order_the_system_uses() {
        assert_eq!(dated(12, 14, None, false), "December 14");
        assert_eq!(dated(11, 12, Some(2024), false), "November 12, 2024");
        assert_eq!(dated(12, 14, None, true), "14 December");
        assert_eq!(dated(11, 12, Some(2024), true), "12 November 2024");
        assert!(!reads_day_first("dddd, MMMM d, yyyy") && !reads_day_first("MMMM dd, yyyy"));
        assert!(reads_day_first("dddd, d MMMM yyyy") && reads_day_first("dd MMMM yyyy"));
        assert!(reads_day_first("dddd d. MMMM yyyy") && !reads_day_first("yyyy'年'M'月'd'日'"));
        assert!(!reads_day_first("'d' MMMM d") && !reads_day_first("dddd") && !reads_day_first(""));
    }
}
