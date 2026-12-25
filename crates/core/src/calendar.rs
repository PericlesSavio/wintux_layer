//! Dates of the clock of Unix, for the C library, and dates as text.

/// The fields of `struct tm` for seconds since 1970: seconds, minutes, hours, day from 1, month from zero, years since
/// 1900, day of the week from Sunday, day of the year from zero, and no summer time. The start may be some hours before
/// 1970, as it is to the west of Greenwich.
#[must_use]
pub fn parts(seconds: i64) -> [u32; 9] {
    const DAY: u32 = 86400;
    /// The first day of 1969.
    const WEDNESDAY: u32 = 3;
    let is_leap = |year: u32| year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let since_1969 = u64::try_from(seconds + 365 * i64::from(DAY)).unwrap_or(0);
    let days = u32::try_from(since_1969 / u64::from(DAY)).unwrap_or(0);
    // It is less than a day.
    let time = u32::try_from(since_1969 % u64::from(DAY)).unwrap_or(0);
    let (mut year, mut day) = (1969, days);
    while day >= 365 + u32::from(is_leap(year)) {
        day -= 365 + u32::from(is_leap(year));
        year += 1;
    }
    let of_year = day;
    let mut month = 0;
    for size in [31, 28 + u32::from(is_leap(year)), 31, 30, 31, 30, 31, 31, 30, 31, 30] {
        if day < size {
            break;
        }
        day -= size;
        month += 1;
    }
    [time % 60, time / 60 % 60, time / 3600, day + 1, month, year - 1900, (days + WEDNESDAY) % 7, of_year, 0]
}

/// The seconds from 1601 to a date, or nothing when there is no such date. The day of the week is not looked at.
#[must_use]
pub fn seconds_since_1601([year, month, _, day, hour, minute, second]: Moment) -> Option<u64> {
    const SIZES: [u64; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    let [year, day, hour, minute, second] = [year, day, hour, minute, second].map(u64::from);
    let is_leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let index = usize::from(month).checked_sub(1)?;
    let size = SIZES.get(index)? + u64::from(is_leap && month == 2);
    if year < 1601 || day == 0 || day > size || hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let years = year - 1601;
    let before = SIZES.iter().take(index).sum::<u64>() + u64::from(is_leap && month > 2);
    let days = years * 365 + years / 4 - years / 100 + years / 400 + before + day - 1;
    Some(((days * 24 + hour) * 60 + minute) * 60 + second)
}

/// The fields of `SYSTEMTIME`: year, month from 1, day of the week from Sunday, day, hour, minute and second.
pub type Moment = [u16; 7];

/// Writes a date or a time as a model of Windows says, such as `dd/MM/yyyy` or `h:mm tt`. What is between single quotes
/// stays as it is. The names are in English.
#[must_use]
pub fn write(model: &str, [year, month, week_day, day, hour, minute, second]: Moment) -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let name = |names: &[&'static str], index: usize| names.get(index).copied().unwrap_or_default();
    let number = |value: u16, count: usize| if count == 1 { value.to_string() } else { format!("{value:02}") };
    let mut written = String::new();
    let mut rest = model;
    while let Some(first) = rest.chars().next() {
        if first == '\'' {
            let inside = &rest[1..];
            let end = inside.find('\'').unwrap_or(inside.len());
            written.push_str(&inside[..end]);
            rest = inside.get(end + 1..).unwrap_or_default();
            continue;
        }
        let count = rest.chars().take_while(|&letter| letter == first).count();
        rest = &rest[count * first.len_utf8()..];
        written.push_str(&match (first, count) {
            ('d', 1 | 2) => number(day, count),
            ('d', 3) => name(&DAYS, week_day.into()).chars().take(3).collect(),
            ('d', _) => name(&DAYS, week_day.into()).to_owned(),
            ('M', 1 | 2) => number(month, count),
            ('M', _) => {
                let name = name(&MONTHS, usize::from(month).wrapping_sub(1));
                name.chars().take(if count == 3 { 3 } else { name.len() }).collect()
            }
            ('y', 1 | 2) => number(year % 100, count),
            ('y', _) => year.to_string(),
            ('h', _) => number((hour + 11) % 12 + 1, count),
            ('H', _) => number(hour, count),
            ('m', _) => number(minute, count),
            ('s', _) => number(second, count),
            ('t', _) => (if hour < 12 { "AM" } else { "PM" }).chars().take(count).collect(),
            _ => first.to_string().repeat(count),
        });
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_written_as_the_model_says() {
        let moment = [2006, 3, 5, 9, 0, 7, 30];
        assert_eq!(write("dddd, d 'de' MMMM yyyy", moment), "Friday, 9 de March 2006");
        assert_eq!(write("ddd dd/MM/yy h:mm:ss tt H", moment), "Fri 09/03/06 12:07:30 AM 0");
        assert_eq!(write("MMM 'open", moment), "Mar open");
        assert_eq!(write("MMMM dddd", [0; 7]), " Sunday");
    }

    #[test]
    fn seconds_are_counted_from_1601() {
        assert_eq!(seconds_since_1601([1601, 1, 1, 1, 0, 0, 0]), Some(0));
        assert_eq!(seconds_since_1601([1970, 1, 4, 1, 0, 0, 0]), Some(11_644_473_600));
        // As `date -u -d "2000-03-01 12:34:56" +%s` says.
        assert_eq!(seconds_since_1601([2000, 3, 3, 1, 12, 34, 56]), Some(11_644_473_600 + 951_914_096));
        assert_eq!(seconds_since_1601([2000, 2, 2, 29, 0, 0, 0]), Some(11_644_473_600 + 951_782_400));
        for wrong in [[1900, 2, 0, 29, 0, 0, 0], [2000, 13, 0, 1, 0, 0, 0], [2000, 1, 0, 1, 24, 0, 0]] {
            assert_eq!(seconds_since_1601(wrong), None);
        }
    }

    #[test]
    fn dates_are_the_ones_of_the_calendar() {
        assert_eq!(parts(0), [0, 0, 0, 1, 0, 70, 4, 0, 0]);
        assert_eq!(parts(-3 * 3600), [0, 0, 21, 31, 11, 69, 3, 364, 0]);
        // The leap day of 2000 and the last second of that year; then the largest value.
        assert_eq!(parts(951_782_400), [0, 0, 0, 29, 1, 100, 2, 59, 0]);
        assert_eq!(parts(978_307_199), [59, 59, 23, 31, 11, 100, 0, 365, 0]);
        assert_eq!(parts(u32::MAX.into()), [15, 28, 6, 7, 1, 206, 0, 37, 0]);
    }
}
