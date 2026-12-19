//! The date and time of a spreadsheet cell: a UTC time, made from its
//! fields, moved by days and seconds, split into the date and the clock,
//! and written as date text. Also the reader of the date text of a pivot
//! cache name.
//!
//! The calendar is the proleptic Gregorian calendar. The arithmetic is
//! checked: a time whose seconds do not fit an `i64` is `None`.

const SECONDS_PER_DAY: i128 = 86_400;
/// Seconds from 0001-01-01 to 1970-01-01.
const UNIX_TO_INTERNAL: i128 = 62_135_596_800;
/// Days from 0000-03-01 to 1970-01-01.
const DAYS_0000_03_01_TO_UNIX: i128 = 719_468;
const DAYS_PER_400_YEARS: i128 = 146_097;

/// A time in UTC, to the nanosecond. Its seconds since January 1 of year
/// 1, and since 1970, each fit an `i64`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[cfg_attr(
    feature = "serde",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "camelCase", try_from = "DateTimeForm")
)]
pub struct DateTime {
    /// Seconds since January 1 of year 1.
    ext: i64,
    /// 0 to 999 999 999.
    nsec: i32,
}

/// The JSON form of a [`DateTime`] as read: the fields are checked against
/// the range of the type, so that a bad text cannot make a time that the
/// methods do not expect.
#[cfg(feature = "serde")]
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DateTimeForm {
    ext: i64,
    nsec: i32,
}

#[cfg(feature = "serde")]
impl TryFrom<DateTimeForm> for DateTime {
    type Error = String;

    fn try_from(form: DateTimeForm) -> Result<DateTime, String> {
        if !(0..1_000_000_000).contains(&form.nsec) {
            return Err(format!("nanosecond {} is out of range", form.nsec));
        }
        DateTime::from_ext(i128::from(form.ext), form.nsec)
            .ok_or_else(|| format!("seconds {} are out of range", form.ext))
    }
}

/// Moves the overflow of `lo` (in units of `base`) into `hi`, so that `lo`
/// is in `0..base`.
fn norm(hi: i128, lo: i128, base: i128) -> (i128, i128) {
    (hi + lo.div_euclid(base), lo.rem_euclid(base))
}

/// The days from 1970-01-01 to the first day of a month (1 to 12).
fn days_from_civil(year: i128, month: i128) -> i128 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    // The months from March.
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * DAYS_PER_400_YEARS + doe - DAYS_0000_03_01_TO_UNIX
}

/// The year, month (1 to 12) and day (1 to 31) of a day since 1970-01-01.
fn civil_from_days(days: i128) -> (i128, u32, u32) {
    let z = days + DAYS_0000_03_01_TO_UNIX;
    let era = z.div_euclid(DAYS_PER_400_YEARS);
    let doe = z - era * DAYS_PER_400_YEARS;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i128::from(month <= 2);
    (year, month, day)
}

impl DateTime {
    /// Serial 0 of the 1900 date system, 1899-12-30 (25 569 days before the
    /// Unix epoch). A constant, so that no lookup can fail.
    pub(crate) const EXCEL_1900: DateTime = DateTime {
        ext: UNIX_TO_INTERNAL as i64 - 25_569 * SECONDS_PER_DAY as i64,
        nsec: 0,
    };

    /// Serial 0 of the 1904 date system, 1904-01-01 (24 107 days before the
    /// Unix epoch).
    pub(crate) const EXCEL_1904: DateTime = DateTime {
        ext: UNIX_TO_INTERNAL as i64 - 24_107 * SECONDS_PER_DAY as i64,
        nsec: 0,
    };

    /// A time from seconds since January 1 of year 1, or `None` when it
    /// is out of the range of the type.
    fn from_ext(ext: i128, nsec: i32) -> Option<DateTime> {
        i64::try_from(ext - UNIX_TO_INTERNAL).ok()?;
        Some(DateTime {
            ext: i64::try_from(ext).ok()?,
            nsec,
        })
    }

    /// The time of the fields in UTC. A field out of its range moves into
    /// the next field (month 13 is January of the next year, second -1 is
    /// the last second of the minute before). `None` when the time is out
    /// of the range of the type.
    pub fn new(
        year: i64,
        month: i64,
        day: i64,
        hour: i64,
        min: i64,
        sec: i64,
        nsec: i64,
    ) -> Option<DateTime> {
        let (year, m) = norm(year.into(), i128::from(month) - 1, 12);
        let (sec, nsec) = norm(sec.into(), nsec.into(), 1_000_000_000);
        let (min, sec) = norm(min.into(), sec, 60);
        let (hour, min) = norm(hour.into(), min, 60);
        let (day, hour) = norm(day.into(), hour, 24);
        let days = days_from_civil(year, m + 1) + day - 1;
        let unix = days * SECONDS_PER_DAY + hour * 3600 + min * 60 + sec;
        // `nsec` is in 0..1e9 after `norm`.
        DateTime::from_ext(unix + UNIX_TO_INTERNAL, nsec as i32)
    }

    /// Seconds since 1970-01-01.
    pub fn unix(&self) -> i64 {
        // `from_ext` checked that this fits.
        (i128::from(self.ext) - UNIX_TO_INTERNAL) as i64
    }

    /// The days since 1970-01-01, and the second in the day.
    fn day_and_second(&self) -> (i128, i128) {
        let unix = i128::from(self.unix());
        (
            unix.div_euclid(SECONDS_PER_DAY),
            unix.rem_euclid(SECONDS_PER_DAY),
        )
    }

    /// The year, month (1 to 12) and day.
    pub fn ymd(&self) -> (i64, u32, u32) {
        let (year, month, day) = civil_from_days(self.day_and_second().0);
        // The year of an `i64` of seconds fits an `i64`.
        (year as i64, month, day)
    }

    /// The hour, minute and second.
    pub fn hms(&self) -> (u32, u32, u32) {
        let sec = self.day_and_second().1 as u32;
        (sec / 3600, sec % 3600 / 60, sec % 60)
    }

    /// The time `days` days of 86 400 seconds later, or `None` when it is
    /// out of range.
    pub fn add_days(&self, days: i64) -> Option<DateTime> {
        self.add_seconds(days.checked_mul(86_400)?)
    }

    /// The time `secs` seconds later, or `None` when it is out of range.
    pub fn add_seconds(&self, secs: i64) -> Option<DateTime> {
        DateTime::from_ext(i128::from(self.ext) + i128::from(secs), self.nsec)
    }

    /// The nanoseconds in the second.
    pub fn nanosecond(&self) -> u32 {
        self.nsec as u32
    }

    /// `self - u` in nanoseconds (exact for each pair of times).
    pub fn sub(&self, u: &DateTime) -> i128 {
        (i128::from(self.ext) - i128::from(u.ext)) * 1_000_000_000 + i128::from(self.nsec - u.nsec)
    }

    /// The date as `YYYY-MM-DD` (a negative year has a `-` and four
    /// digits at least).
    pub fn format_date(&self) -> String {
        let (y, m, d) = self.ymd();
        let mut out = String::new();
        append_int(&mut out, y, 4);
        out.push('-');
        append_int(&mut out, i64::from(m), 2);
        out.push('-');
        append_int(&mut out, i64::from(d), 2);
        out
    }

    /// The clock as `HH:MM:SS`.
    pub fn format_time(&self) -> String {
        let (h, mi, s) = self.hms();
        format!("{h:02}:{mi:02}:{s:02}")
    }

    /// The date and the clock as `YYYY-MM-DD HH:MM`.
    pub fn format_date_minute(&self) -> String {
        let (h, mi, _) = self.hms();
        format!("{} {h:02}:{mi:02}", self.format_date())
    }
}

/// A sign, then the digits padded with zeros to `width`.
fn append_int(out: &mut String, x: i64, width: usize) {
    if x < 0 {
        out.push('-');
    }
    let u = x.unsigned_abs();
    out.push_str(&format!("{u:0width$}"));
}

/// The English month names.
const LONG_MONTHS: [&str; 12] = [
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

/// A field of a date layout.
#[derive(Clone, Copy, PartialEq)]
enum DateField {
    /// `1`: the month with one or two digits.
    NumMonth,
    /// `01`: the month with two digits.
    ZeroMonth,
    /// `Jan`: the short month name.
    Month,
    /// `January`: the month name.
    LongMonth,
    /// `2`: the day with one or two digits.
    Day,
    /// `02`: the day with two digits.
    ZeroDay,
    /// `06`: the year with two digits.
    Year,
    /// `2006`: the year with four digits.
    LongYear,
}

/// The literal text before the next field of a date layout, the field, and
/// the rest of the layout; `None` at a layout field that is not a date
/// field (a clock, a zone, a week day).
fn next_date_chunk(layout: &str) -> Option<(&str, Option<DateField>, &str)> {
    let b = layout.as_bytes();
    for i in 0..b.len() {
        let rest = &layout[i..];
        let (field, len) = match b[i] {
            b'J' if rest.starts_with("January") => (DateField::LongMonth, 7),
            b'J' if rest.starts_with("Jan")
                && !b.get(i + 3).is_some_and(u8::is_ascii_lowercase) =>
            {
                (DateField::Month, 3)
            }
            b'0' if rest.starts_with("01") => (DateField::ZeroMonth, 2),
            b'0' if rest.starts_with("02") => (DateField::ZeroDay, 2),
            b'0' if rest.starts_with("06") => (DateField::Year, 2),
            b'0' if matches!(b.get(i + 1), Some(b'3'..=b'5')) => return None,
            b'1' if rest.starts_with("15") => return None,
            b'1' => (DateField::NumMonth, 1),
            b'2' if rest.starts_with("2006") => (DateField::LongYear, 4),
            b'2' => (DateField::Day, 1),
            b'M' | b'P' | b'p' | b'Z' | b'_' | b'-' | b'+' | b'.' | b',' | b'3' | b'4' | b'5' => {
                let special = match b[i] {
                    b'M' => rest.starts_with("Mon") || rest.starts_with("MST"),
                    b'P' | b'p' => rest.starts_with("PM") || rest.starts_with("pm"),
                    b'Z' => rest.starts_with("Z07"),
                    b'_' => rest.starts_with("_2"),
                    b'-' => rest.starts_with("-07"),
                    b'.' | b',' => {
                        matches!(b.get(i + 1), Some(b'0' | b'9')) && {
                            let ch = b[i + 1];
                            let mut j = i + 1;
                            while j < b.len() && b[j] == ch {
                                j += 1;
                            }
                            !b.get(j).is_some_and(u8::is_ascii_digit)
                        }
                    }
                    _ => true,
                };
                if special {
                    return None;
                }
                continue;
            }
            _ => continue,
        };
        return Some((&layout[..i], Some(field), &layout[i + len..]));
    }
    Some((layout, None, ""))
}

/// One or two leading digits (two when `fixed`), and the rest.
fn getnum(s: &[u8], fixed: bool) -> Option<(i64, &[u8])> {
    let digit = |k: usize| {
        s.get(k)
            .filter(|c| c.is_ascii_digit())
            .map(|c| i64::from(c - b'0'))
    };
    let d0 = digit(0)?;
    match digit(1) {
        Some(d1) => Some((d0 * 10 + d1, &s[2..])),
        None if fixed => None,
        None => Some((d0, &s[1..])),
    }
}

/// An optional sign and digits, all of `s`.
fn time_atoi(s: &[u8]) -> Option<i64> {
    let (neg, digits) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let mut x: i64 = 0;
    for &c in digits {
        x = x.checked_mul(10)?.checked_add(i64::from(c - b'0'))?;
    }
    Some(if neg { -x } else { x })
}

/// The month (1 to 12) of the name at the start of `val`, and the rest.
/// ASCII case is ignored.
fn lookup_month<'a>(names: &[&str], val: &'a [u8]) -> Option<(i64, &'a [u8])> {
    names.iter().enumerate().find_map(|(i, n)| {
        let n = n.as_bytes();
        (val.len() >= n.len() && val[..n.len()].eq_ignore_ascii_case(n))
            .then(|| (i as i64 + 1, &val[n.len()..]))
    })
}

/// `value` after the literal text `prefix` of the layout; a space matches
/// one or more spaces.
fn skip<'a>(mut value: &'a [u8], mut prefix: &[u8]) -> Option<&'a [u8]> {
    let cutspace = |s: &'a [u8]| -> &'a [u8] {
        let n = s.iter().take_while(|&&c| c == b' ').count();
        &s[n..]
    };
    while let Some(&p) = prefix.first() {
        if p == b' ' {
            if value.first().is_some_and(|&c| c != b' ') {
                return None;
            }
            let n = prefix.iter().take_while(|&&c| c == b' ').count();
            prefix = &prefix[n..];
            value = cutspace(value);
            continue;
        }
        if value.first() != Some(&p) {
            return None;
        }
        prefix = &prefix[1..];
        value = &value[1..];
    }
    Some(value)
}

fn days_in(month: i64, year: i64) -> i64 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The year, month and day of `value` read with a layout of date fields
/// (`1`, `01`, `2`, `02`, `06`, `2006`, `Jan`, `January`, as in
/// "January 2, 2006"), or `None` when the text does not match the layout
/// or is not a date. A two-digit year below 69 is in the 2000s, else in
/// the 1900s; `01` and `02` need two digits, `1` and `2` take one or two;
/// month names are in any ASCII case; a space matches one or more spaces.
/// A layout with a clock, zone or week-day field matches no value.
pub(crate) fn parse_date(layout: &str, value: &str) -> Option<(i64, u32, u32)> {
    let mut layout = layout;
    let mut value = value.as_bytes();
    let (mut year, mut month, mut day) = (0i64, -1i64, -1i64);
    let mut month_range = false;
    loop {
        let (prefix, field, rest) = next_date_chunk(layout)?;
        value = skip(value, prefix.as_bytes())?;
        let Some(field) = field else {
            break;
        };
        layout = rest;
        match field {
            DateField::Year => {
                if value.len() < 2 {
                    return None;
                }
                let y = time_atoi(&value[..2])?;
                value = &value[2..];
                year = if y >= 69 { y + 1900 } else { y + 2000 };
            }
            DateField::LongYear => {
                if value.len() < 4 || !value[0].is_ascii_digit() {
                    return None;
                }
                year = time_atoi(&value[..4])?;
                value = &value[4..];
            }
            DateField::NumMonth | DateField::ZeroMonth => {
                let (m, v) = getnum(value, field == DateField::ZeroMonth)?;
                month = m;
                value = v;
                month_range |= !(1..=12).contains(&m);
            }
            DateField::Month | DateField::LongMonth => {
                let short: Vec<&str> = LONG_MONTHS.iter().map(|m| &m[..3]).collect();
                let names: &[&str] = if field == DateField::Month {
                    &short
                } else {
                    &LONG_MONTHS
                };
                let (m, v) = lookup_month(names, value)?;
                month = m;
                value = v;
            }
            DateField::Day | DateField::ZeroDay => {
                let (d, v) = getnum(value, field == DateField::ZeroDay)?;
                day = d;
                value = v;
            }
        }
    }
    if !value.is_empty() || month_range {
        return None;
    }
    if month < 0 {
        month = 1;
    }
    if day < 0 {
        day = 1;
    }
    if day < 1 || day > days_in(month, year) {
        return None;
    }
    Some((year, month as u32, day as u32))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_date_layouts() {
        assert_eq!(parse_date("1/2/06", "12/6/24"), Some((2024, 12, 6)));
        assert_eq!(parse_date("1/2/06", "12/6/68"), Some((2068, 12, 6)));
        assert_eq!(parse_date("1/2/06", "12/6/69"), Some((1969, 12, 6)));
        assert_eq!(parse_date("1/2/06", "+2/6/24"), None);
        assert_eq!(parse_date("01/02/06", "1/02/24"), None);
        assert_eq!(parse_date("1/2/06", "2/30/24"), None);
        assert_eq!(parse_date("1/2/06", "2/29/24"), Some((2024, 2, 29)));
        assert_eq!(parse_date("1/2/06", "13/6/24"), None);
        assert_eq!(parse_date("2006-01-02", "2024-12-06 "), None);
        assert_eq!(
            parse_date("January 2, 2006", "DECEMBER   6, 2024"),
            Some((2024, 12, 6))
        );
        assert_eq!(parse_date("Jan 2, 2006", "Dec 06,2024"), None);
        assert_eq!(parse_date("2-Jan-06", "6-Dec-24"), Some((2024, 12, 6)));
        assert_eq!(parse_date("2.1.2006", "6.12.2024"), Some((2024, 12, 6)));
    }

    // A layout with a field that is not a date field (a clock, a zone, a
    // week day) matches no value; it does not panic.
    #[test]
    fn non_date_layouts_match_nothing() {
        for layout in [
            "15:04",
            "03",
            "1/2/06 3",
            "Mon Jan 2",
            "MST",
            "PM",
            "Z07",
            "_2",
            "-07",
            "2.000",
        ] {
            assert_eq!(parse_date(layout, layout), None, "{layout}");
            assert_eq!(parse_date(layout, "1/2/06"), None, "{layout}");
        }
    }

    #[test]
    fn excel_epoch() {
        let t = DateTime::new(1899, 12, 30, 0, 0, 0, 0).unwrap();
        assert_eq!(t, DateTime::EXCEL_1900);
        assert_eq!(
            DateTime::new(1904, 1, 1, 0, 0, 0, 0).unwrap(),
            DateTime::EXCEL_1904
        );
        assert_eq!(t.unix(), -2_209_161_600);
        assert_eq!(t.add_days(45_000).unwrap().format_date(), "2023-03-15");
        let t1 = t.add_days(1).and_then(|t| t.add_seconds(3661)).unwrap();
        assert_eq!(t1.format_date_minute(), "1899-12-31 01:01");
        assert_eq!(t1.format_time(), "01:01:01");
        let t0 = DateTime::new(1, 1, 1, 0, 0, 0, 0).unwrap();
        assert_eq!(t0.add_days(-400).unwrap().format_date(), "-0001-11-28");
    }

    #[test]
    fn fields_out_of_range_move_on() {
        let d = |y, mo, d, h, mi, s| DateTime::new(y, mo, d, h, mi, s, 0).unwrap();
        assert_eq!(d(2024, 13, 1, 0, 0, 0), d(2025, 1, 1, 0, 0, 0));
        assert_eq!(d(2024, 0, 1, 0, 0, 0), d(2023, 12, 1, 0, 0, 0));
        assert_eq!(d(2024, 3, 0, 0, 0, 0), d(2024, 2, 29, 0, 0, 0));
        assert_eq!(d(2023, 3, 0, -1, 0, 0), d(2023, 2, 27, 23, 0, 0));
        assert_eq!(d(2000, 1, 1, 0, 0, -1).ymd(), (1999, 12, 31));
        assert_eq!(d(2000, 1, 1, 0, 0, -1).hms(), (23, 59, 59));
        assert_eq!(d(1600, 2, 29, 0, 0, 0).ymd(), (1600, 2, 29));
        assert_eq!(d(1970, 1, 1, 0, 0, 0).unix(), 0);
        let ns = DateTime::new(1970, 1, 1, 0, 0, 0, -1).unwrap();
        assert_eq!((ns.unix(), ns.nanosecond()), (-1, 999_999_999));
    }

    // A far date must not wrap to another date, and a far difference must
    // not stop at a limit.
    #[test]
    fn far_times_do_not_wrap() {
        assert_eq!(DateTime::new(i64::MAX, 1, 1, 0, 0, 0, 0), None);
        assert_eq!(DateTime::new(2000, 1, 1, 0, 0, i64::MAX, 0), None);
        assert_eq!(DateTime::new(2000, 1, i64::MIN, 0, 0, 0, 0), None);
        let t = DateTime::new(1899, 12, 30, 0, 0, 0, 0).unwrap();
        assert_eq!(t.add_days(i64::MAX), None);
        assert_eq!(t.add_seconds(i64::MAX), None);
        assert_eq!(t.add_seconds(i64::MIN), None);
        let far = DateTime::new(9999, 12, 31, 0, 0, 0, 0).unwrap();
        assert_eq!(far.sub(&t), 2_958_465 * 86_400 * 1_000_000_000);
        assert_eq!(t.sub(&far), -2_958_465 * 86_400 * 1_000_000_000);
        // The largest time has a year that `ymd` gives without overflow.
        let max = DateTime {
            ext: i64::MAX,
            nsec: 0,
        };
        assert_eq!(max.ymd().1, 12);
    }
}
