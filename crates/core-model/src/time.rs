//! Instants in UTC and their civil (calendar) form at a fixed offset.
//!
//! The calendar is the proleptic Gregorian calendar. Day numbering follows the usual
//! "days from civil" arithmetic on 400-year eras.

const MICROS_PER_SECOND: i64 = 1_000_000;
const SECONDS_PER_DAY: i64 = 86_400;

/// Offsets larger than this are refused (no real time zone reaches it).
pub const MAX_OFFSET_SECONDS: i32 = 24 * 3600;

/// Microseconds since the Unix epoch, always UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Instant(i64);

/// A date and time as shown on a wall clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Civil {
    /// 1 to 9999.
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Civil {
    /// True when every field is in range and the day exists in that month.
    pub fn is_valid(&self) -> bool {
        (1..=9999).contains(&self.year)
            && (1..=12).contains(&self.month)
            && self.day >= 1
            && self.day <= days_in_month(self.year, self.month)
            && self.hour < 24
            && self.minute < 60
            && self.second < 60
    }
}

fn days_in_month(year: u16, month: u8) -> u8 {
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// Days since 1970-01-01. The inputs are a valid date with a year from 1 to 9999.
#[allow(clippy::arithmetic_side_effects)] // bounded by the ranges above
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = if month <= 2 { year - 1 } else { year };
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month_from_march = (month + 9) % 12;
    let day_of_year = (153 * month_from_march + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

/// Inverse of [`days_from_civil`] for days within the supported years.
#[allow(clippy::arithmetic_side_effects)] // bounded by the caller
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day_of_era = days - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = if month_from_march < 10 {
        month_from_march + 3
    } else {
        month_from_march - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

impl Instant {
    pub const fn from_unix_micros(micros: i64) -> Self {
        Self(micros)
    }

    pub const fn unix_micros(self) -> i64 {
        self.0
    }

    pub fn from_unix_seconds(seconds: i64) -> Option<Self> {
        seconds.checked_mul(MICROS_PER_SECOND).map(Self)
    }

    /// Whole seconds since the epoch, rounded down.
    pub const fn unix_seconds(self) -> i64 {
        self.0.div_euclid(MICROS_PER_SECOND)
    }

    /// Microseconds past [`Self::unix_seconds`].
    #[allow(clippy::arithmetic_side_effects)] // the divisor is a positive constant
    pub const fn subsecond_micros(self) -> u32 {
        self.0.rem_euclid(MICROS_PER_SECOND) as u32
    }

    pub fn checked_add_seconds(self, seconds: i64) -> Option<Self> {
        seconds
            .checked_mul(MICROS_PER_SECOND)
            .and_then(|micros| self.0.checked_add(micros))
            .map(Self)
    }

    /// The instant shown as `civil` by a clock that runs `offset_seconds` ahead of UTC.
    /// `None` when the date does not exist or the offset is out of range.
    pub fn from_civil(civil: Civil, offset_seconds: i32) -> Option<Self> {
        if !civil.is_valid() || offset_seconds.unsigned_abs() > MAX_OFFSET_SECONDS.unsigned_abs() {
            return None;
        }
        let days = days_from_civil(
            i64::from(civil.year),
            i64::from(civil.month),
            i64::from(civil.day),
        );
        let of_day = i64::from(civil.hour)
            .checked_mul(3600)?
            .checked_add(i64::from(civil.minute).checked_mul(60)?)?
            .checked_add(i64::from(civil.second))?;
        let local = days.checked_mul(SECONDS_PER_DAY)?.checked_add(of_day)?;
        Self::from_unix_seconds(local.checked_sub(i64::from(offset_seconds))?)
    }

    /// The wall clock at `offset_seconds` ahead of UTC, without the fraction of a second.
    /// `None` outside the years 1 to 9999.
    pub fn to_civil(self, offset_seconds: i32) -> Option<Civil> {
        if offset_seconds.unsigned_abs() > MAX_OFFSET_SECONDS.unsigned_abs() {
            return None;
        }
        let local = self.unix_seconds().checked_add(i64::from(offset_seconds))?;
        let days = local.div_euclid(SECONDS_PER_DAY);
        // 0001-01-01 and 9999-12-31 as day numbers.
        if !(-719_162..=2_932_896).contains(&days) {
            return None;
        }
        let of_day = local.rem_euclid(SECONDS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        Some(Civil {
            year: u16::try_from(year).ok()?,
            month: u8::try_from(month).ok()?,
            day: u8::try_from(day).ok()?,
            hour: u8::try_from(of_day.checked_div(3600)?).ok()?,
            minute: u8::try_from(of_day.checked_div(60)?.checked_rem(60)?).ok()?,
            second: u8::try_from(of_day.checked_rem(60)?).ok()?,
        })
    }
}

#[cfg(test)]
#[allow(clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    fn civil(year: u16, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Civil {
        Civil {
            year,
            month,
            day,
            hour,
            minute,
            second,
        }
    }

    #[test]
    fn known_instants() {
        let epoch = civil(1970, 1, 1, 0, 0, 0);
        assert_eq!(Instant::from_civil(epoch, 0), Instant::from_unix_seconds(0));
        let y2k = civil(2000, 1, 1, 0, 0, 0);
        assert_eq!(
            Instant::from_civil(y2k, 0).unwrap().unix_seconds(),
            946_684_800
        );
        // Four hours behind UTC: the same wall clock happens later.
        assert_eq!(
            Instant::from_civil(epoch, -14_400).unwrap().unix_seconds(),
            14_400
        );
    }

    #[test]
    fn round_trips_across_the_whole_range() {
        let first = Instant::from_civil(civil(1, 1, 1, 0, 0, 0), 0).unwrap();
        let last = Instant::from_civil(civil(9999, 12, 31, 23, 59, 59), 0).unwrap();
        // A prime step near 40 days visits every month and time of day.
        let mut seconds = first.unix_seconds();
        let mut previous = None;
        while seconds <= last.unix_seconds() {
            let instant = Instant::from_unix_seconds(seconds).unwrap();
            let shown = instant.to_civil(0).unwrap();
            assert!(shown.is_valid());
            assert_eq!(Instant::from_civil(shown, 0), Some(instant));
            assert!(previous.is_none_or(|before| before < shown));
            previous = Some(shown);
            seconds += 3_456_007;
        }
    }

    #[test]
    fn leap_days() {
        assert!(Instant::from_civil(civil(2024, 2, 29, 12, 0, 0), 0).is_some());
        assert!(Instant::from_civil(civil(2000, 2, 29, 12, 0, 0), 0).is_some());
        assert!(Instant::from_civil(civil(1900, 2, 29, 12, 0, 0), 0).is_none());
        assert!(Instant::from_civil(civil(2025, 2, 29, 12, 0, 0), 0).is_none());
    }

    #[test]
    fn refuses_what_does_not_exist() {
        for wrong in [
            civil(0, 1, 1, 0, 0, 0),
            civil(2025, 13, 1, 0, 0, 0),
            civil(2025, 0, 1, 0, 0, 0),
            civil(2025, 4, 31, 0, 0, 0),
            civil(2025, 1, 1, 24, 0, 0),
            civil(2025, 1, 1, 0, 60, 0),
        ] {
            assert_eq!(Instant::from_civil(wrong, 0), None, "{wrong:?}");
        }
        assert_eq!(
            Instant::from_civil(civil(2025, 1, 1, 0, 0, 0), 100_000),
            None
        );
        assert_eq!(Instant::from_unix_micros(i64::MAX).to_civil(0), None);
        assert_eq!(Instant::from_unix_micros(i64::MIN).to_civil(0), None);
        assert_eq!(
            Instant::from_unix_micros(0).checked_add_seconds(i64::MAX),
            None
        );
    }

    #[test]
    fn instants_before_the_epoch_keep_their_order_and_fraction() {
        let instant = Instant::from_unix_micros(-1);
        assert_eq!(instant.unix_seconds(), -1);
        assert_eq!(instant.subsecond_micros(), 999_999);
        assert!(instant < Instant::from_unix_micros(0));
    }
}
