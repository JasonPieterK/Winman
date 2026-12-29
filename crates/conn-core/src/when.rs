//! Dates and clock times for the history, without a calendar library.

/// Seconds to add to UTC to get this PC's clock. Today's value is used for
/// every record, so records from before a clock change read an hour off.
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
}
