//! Dates and clock times for the history, without a calendar library.

/// Seconds to add to UTC to get this PC's clock as it was at `time`, so a
/// record from before a clock change still reads right.
pub fn offset_at(time: u64) -> i64 {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows::Win32::System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        };
        // Windows counts 100 ns steps from 1601.
        const FROM_1601: u64 = 11_644_473_600;
        let steps = (time + FROM_1601) * 10_000_000;
        let file = FILETIME {
            dwLowDateTime: steps as u32,
            dwHighDateTime: (steps >> 32) as u32,
        };
        let (mut utc, mut local) = (SYSTEMTIME::default(), SYSTEMTIME::default());
        let mut back = FILETIME::default();
        // SAFETY: valid inputs and outputs.
        let done = unsafe {
            FileTimeToSystemTime(&file, &mut utc).is_ok()
                && SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok()
                && SystemTimeToFileTime(&local, &mut back).is_ok()
        };
        if done {
            let local = (u64::from(back.dwHighDateTime) << 32) | u64::from(back.dwLowDateTime);
            return (local as i64 - steps as i64) / 10_000_000;
        }
        local_offset()
    }
    #[cfg(not(windows))]
    {
        let _ = time;
        0
    }
}

/// Seconds to add to UTC to get this PC's clock today.
pub fn local_offset() -> i64 {
    #[cfg(windows)]
    {
        use windows::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
        let mut zone = TIME_ZONE_INFORMATION::default();
        // SAFETY: a valid output.
        let kind = unsafe { GetTimeZoneInformation(&mut zone) };
        let extra = match kind {
            2 => zone.DaylightBias,
            _ => zone.StandardBias,
        };
        -i64::from(zone.Bias + extra) * 60
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Year, month and day of a count of days since 1970.
fn civil(days: i64) -> (i64, u32, u32) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_from_march + 2) / 5 + 1) as u32;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const DAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];

fn local(time: u64, offset: i64) -> (i64, i64) {
    let seconds = i64::try_from(time).unwrap_or(0) + offset;
    (seconds.div_euclid(86_400), seconds.rem_euclid(86_400))
}

/// The day's number on this PC's clock, and the hour in it.
pub fn day_and_hour(time: u64, offset: i64) -> (i64, u32) {
    let (day, second) = local(time, offset);
    (day, (second / 3600) as u32)
}

/// "Tue 29 Dec".
pub fn day_name(day: i64) -> String {
    let (_, month, date) = civil(day);
    let weekday = DAYS[day.rem_euclid(7) as usize];
    format!("{weekday} {date} {}", MONTHS[month as usize - 1])
}

/// "14:05".
pub fn clock(time: u64, offset: i64) -> String {
    let (_, second) = local(time, offset);
    format!("{:02}:{:02}", second / 3600, second / 60 % 60)
}

/// "Tue 29 Dec 14:05".
pub fn stamp(time: u64, offset: i64) -> String {
    let (day, _) = local(time, offset);
    format!("{} {}", day_name(day), clock(time, offset))
}

/// "2026-12-29 14:05:09", for files.
pub fn iso(time: u64, offset: i64) -> String {
    let (day, second) = local(time, offset);
    let (year, month, date) = civil(day);
    format!(
        "{year:04}-{month:02}-{date:02} {:02}:{:02}:{:02}",
        second / 3600,
        second / 60 % 60,
        second % 60
    )
}

/// The count of days since 1970 of a date.
fn days_of(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// "2026-12-29" or "2026-12-29 14:05" on this PC's clock. A day with no time
/// is its start, or its end when `end` is set.
pub fn parse(text: &str, offset: i64, end: bool) -> Option<u64> {
    let mut parts = text.split_whitespace();
    let mut date = parts.next()?.split('-');
    let year: i64 = date.next()?.parse().ok()?;
    let month: i64 = date.next()?.parse().ok()?;
    let day: i64 = date.next()?.parse().ok()?;
    if date.next().is_some()
        || !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
    {
        return None;
    }
    let seconds = match parts.next() {
        None if end => 86_400,
        None => 0,
        Some(clock) => {
            let (hours, minutes) = clock.split_once(':')?;
            let hours: i64 = hours.parse().ok()?;
            let minutes: i64 = minutes.parse().ok()?;
            if !(0..24).contains(&hours) || !(0..60).contains(&minutes) {
                return None;
            }
            hours * 3600 + minutes * 60
        }
    };
    if parts.next().is_some() {
        return None;
    }
    u64::try_from(days_of(year, month, day) * 86_400 + seconds - offset).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_dates() {
        // 2026-12-29 11:17:46 UTC, a Tuesday.
        let time = 1_798_543_066;
        assert_eq!(iso(time, 0), "2026-12-29 11:17:46");
        assert_eq!(stamp(time, 7 * 3600), "Tue 29 Dec 18:17");
        assert_eq!(day_and_hour(time, 7 * 3600).1, 18);
        assert_eq!(iso(0, 0), "1970-01-01 00:00:00");
        assert_eq!(day_name(0), "Thu 1 Jan");
        // A leap day.
        assert_eq!(iso(1_709_164_800, 0), "2024-02-29 00:00:00");
    }

    #[test]
    fn typed_dates_read_back() {
        let at = parse("2026-12-29 14:05", 25_200, false).unwrap();
        assert_eq!(iso(at, 25_200), "2026-12-29 14:05:00");
        let end = parse("2028-02-29", 0, true).unwrap();
        assert_eq!(iso(end - 1, 0), "2028-02-29 23:59:59");
        assert_eq!(parse("29/12/2026", 0, false), None);
    }
}
