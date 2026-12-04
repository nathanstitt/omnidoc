//! The part of Go `time` that the spreadsheet readers use: a UTC time,
//! `time.Date`, `AddDate`, `Add`, the date and the clock, and `Format` for
//! the layouts of the spreadsheet date text.
//!
//! The arithmetic is the Go 1.27 arithmetic, with its wraparound: an
//! Excel serial far out of range gives the same (meaningless) date as Go.

const SECONDS_PER_DAY: i64 = 86_400;
const MARCH_THRU_DECEMBER: u32 = 306;
const ABSOLUTE_YEARS: u64 = 292_277_022_400;
const UNIX_TO_INTERNAL: i64 = 62_135_596_800;
const INTERNAL_TO_UNIX: i64 = -UNIX_TO_INTERNAL;
const ABSOLUTE_TO_UNIX: i64 = -9_223_372_028_741_760_000;
const UNIX_TO_ABSOLUTE: i64 = 9_223_372_028_741_760_000;

/// A Go `time.Time` in UTC with no monotonic reading.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Time {
    /// Seconds since January 1 of year 1.
    ext: i64,
    nsec: i32,
}

/// Go `norm`: moves the overflow of `lo` (in units of `base`) into `hi`.
fn norm(mut hi: i64, mut lo: i64, base: i64) -> (i64, i64) {
    if lo < 0 {
        let n = ((lo.wrapping_neg()).wrapping_sub(1) / base).wrapping_add(1);
        hi = hi.wrapping_sub(n);
        lo = lo.wrapping_add(n.wrapping_mul(base));
    }
    if lo >= base {
        let n = lo / base;
        hi = hi.wrapping_add(n);
        lo = lo.wrapping_sub(n.wrapping_mul(base));
    }
    (hi, lo)
}

/// Go `dateToAbsDays`.
fn date_to_abs_days(year: i64, month: u32, day: i64) -> u64 {
    let jan_feb = u32::from(month < 3);
    let amonth = month + 12 * jan_feb;
    let y = (year as u64)
        .wrapping_sub(u64::from(jan_feb))
        .wrapping_add(ABSOLUTE_YEARS);
    let ayday = (979 * amonth - 2919) >> 5;
    let century = y / 100;
    let cyear = (y % 100) as u32;
    let cday = 1461 * cyear / 4;
    let centurydays = 146_097u64.wrapping_mul(century) / 4;
    centurydays.wrapping_add((i64::from(cday + ayday)).wrapping_add(day).wrapping_sub(1) as u64)
}

impl Time {
    /// Go `time.Date(year, month, day, hour, min, sec, nsec, time.UTC)`.
    pub fn date(year: i64, month: i64, day: i64, hour: i64, min: i64, sec: i64, nsec: i64) -> Time {
        let (year, m) = norm(year, month.wrapping_sub(1), 12);
        let month = (m + 1) as u32;
        let (sec, nsec) = norm(sec, nsec, 1_000_000_000);
        let (min, sec) = norm(min, sec, 60);
        let (hour, min) = norm(hour, min, 60);
        let (day, hour) = norm(day, hour, 24);
        let clock = hour
            .wrapping_mul(3600)
            .wrapping_add(min.wrapping_mul(60))
            .wrapping_add(sec);
        let unix = (date_to_abs_days(year, month, day) as i64)
            .wrapping_mul(SECONDS_PER_DAY)
            .wrapping_add(clock)
            .wrapping_add(ABSOLUTE_TO_UNIX);
        Time {
            ext: unix.wrapping_add(UNIX_TO_INTERNAL),
            nsec: nsec as i32,
        }
    }

    /// Seconds since 1970-01-01 (Go `Unix`).
    pub fn unix(&self) -> i64 {
        self.ext.wrapping_add(INTERNAL_TO_UNIX)
    }

    fn abs_sec(&self) -> u64 {
        self.unix().wrapping_add(UNIX_TO_ABSOLUTE) as u64
    }

    /// The year, month (1 to 12) and day (Go `Date`).
    pub fn ymd(&self) -> (i64, u32, u32) {
        let days = self.abs_sec() / SECONDS_PER_DAY as u64;
        let d = days.wrapping_mul(4).wrapping_add(3);
        let century = d / 146_097;
        let cd = (d % 146_097) as u32 | 3;
        let product = 2_939_745u64 * u64::from(cd);
        let cyear = (product >> 32) as u32;
        let ayday = (product as u32) / 2_939_745 / 4;
        let md = 2141u32.wrapping_mul(ayday).wrapping_add(197_913);
        let (amonth, day) = (md >> 16, 1 + (md & 0xFFFF) / 2141);
        let jan_feb = u32::from(ayday >= MARCH_THRU_DECEMBER);
        let year = (century.wrapping_mul(100).wrapping_sub(ABSOLUTE_YEARS) as i64)
            .wrapping_add(i64::from(cyear))
            .wrapping_add(i64::from(jan_feb));
        (year, amonth - jan_feb * 12, day)
    }

    /// The hour, minute and second (Go `Clock`).
    pub fn hms(&self) -> (u32, u32, u32) {
        let sec = (self.abs_sec() % SECONDS_PER_DAY as u64) as u32;
        (sec / 3600, sec % 3600 / 60, sec % 60)
    }

    /// Go `AddDate(0, 0, days)`.
    pub fn add_days(&self, days: i64) -> Time {
        let (y, m, d) = self.ymd();
        let (h, mi, s) = self.hms();
        Time::date(
            y,
            i64::from(m),
            i64::from(d).wrapping_add(days),
            i64::from(h),
            i64::from(mi),
            i64::from(s),
            i64::from(self.nsec),
        )
    }

    /// Go `Add(time.Duration(secs) * time.Second)`: the product wraps, and
    /// the sum stops at the limits of the time.
    pub fn add_seconds(&self, secs: i64) -> Time {
        self.add(secs.wrapping_mul(1_000_000_000))
    }

    /// Go `Add(d)` of a duration in nanoseconds.
    pub fn add(&self, d: i64) -> Time {
        let mut dsec = d / 1_000_000_000;
        let mut nsec = self.nsec + (d % 1_000_000_000) as i32;
        if nsec >= 1_000_000_000 {
            dsec += 1;
            nsec -= 1_000_000_000;
        } else if nsec < 0 {
            dsec -= 1;
            nsec += 1_000_000_000;
        }
        let sum = self.ext.wrapping_add(dsec);
        let ext = if (sum > self.ext) == (dsec > 0) {
            sum
        } else if dsec > 0 {
            i64::MAX
        } else {
            -i64::MAX
        };
        Time { ext, nsec }
    }

    /// The nanoseconds in the second (Go `Nanosecond`).
    pub fn nanosecond(&self) -> u32 {
        self.nsec as u32
    }

    /// Go `Sub`: `self - u` in nanoseconds; the limits of a duration when
    /// it does not fit.
    pub fn sub(&self, u: &Time) -> i64 {
        let d = self
            .ext
            .wrapping_sub(u.ext)
            .wrapping_mul(1_000_000_000)
            .wrapping_add(i64::from(self.nsec - u.nsec));
        if u.add(d) == *self {
            d
        } else if (self.ext, self.nsec) < (u.ext, u.nsec) {
            i64::MIN
        } else {
            i64::MAX
        }
    }

    /// Go `Format("2006-01-02")`.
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

    /// Go `Format("15:04:05")`.
    pub fn format_time(&self) -> String {
        let (h, mi, s) = self.hms();
        format!("{h:02}:{mi:02}:{s:02}")
    }

    /// Go `Format("2006-01-02 15:04")`.
    pub fn format_date_minute(&self) -> String {
        let (h, mi, _) = self.hms();
        format!("{} {h:02}:{mi:02}", self.format_date())
    }
}

/// Go `appendInt`: a sign, then the digits padded with zeros to `width`.
fn append_int(out: &mut String, x: i64, width: usize) {
    if x < 0 {
        out.push('-');
    }
    let u = x.unsigned_abs();
    out.push_str(&format!("{u:0width$}"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excel_epoch() {
        let t = Time::date(1899, 12, 30, 0, 0, 0, 0);
        assert_eq!(t.unix(), -2_209_161_600);
        assert_eq!(t.add_days(45_000).format_date(), "2023-03-15");
        assert_eq!(
            t.add_days(1).add_seconds(3661).format_date_minute(),
            "1899-12-31 01:01"
        );
        assert_eq!(
            Time::date(1, 1, 1, 0, 0, 0, 0).add_days(-400).format_date(),
            "-0001-11-28"
        );
    }
}
