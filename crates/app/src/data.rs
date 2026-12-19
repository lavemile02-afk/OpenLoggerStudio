//! Mock-up data: a synthetic series, or a CSV already decoded and exported.

use std::f64::consts::TAU;

/// One channel on a time axis, in seconds since the Unix epoch.
pub struct Series {
    pub label: String,
    pub times: Vec<f64>,
    pub values: Vec<f64>,
}

/// A deterministic series with daily and yearly cycles, noise and a few spikes.
pub fn synthetic(points: usize) -> Series {
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut times = Vec::with_capacity(points);
    let mut values = Vec::with_capacity(points);
    for index in 0..points {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let noise = (state % 1000) as f64 / 1000.0 - 0.5;
        let seconds = index as f64 * 60.0;
        let spike = if index % 97_003 == 5 { 8.0 } else { 0.0 };
        times.push(1_700_000_000.0 + seconds);
        values.push(
            8.0 + 10.0 * (TAU * seconds / 31_536_000.0).sin()
                + 3.0 * (TAU * seconds / 86_400.0).sin()
                + noise
                + spike,
        );
    }
    Series {
        label: format!("Synthetic, {points} points"),
        times,
        values,
    }
}

/// Reads the second column of values (after the date) of an exported CSV:
/// a title line, a header line, then `index,MM/DD/YY hh:mm:ss AM,value,...`.
/// Rows without a value (events) are skipped. Times are taken as written.
pub fn from_csv(text: &str) -> Option<Series> {
    let mut lines = text.trim_start_matches('\u{feff}').lines().skip(1);
    let header = lines.next()?;
    let label = header.split("\",\"").nth(2)?.trim_matches('"').to_owned();
    let mut times = Vec::new();
    let mut values = Vec::new();
    for line in lines {
        let mut fields = line.split(',').skip(1);
        let (Some(date), Some(value)) = (fields.next(), fields.next()) else {
            continue;
        };
        if let (Some(time), Ok(value)) = (parse_date(date), value.parse::<f64>()) {
            times.push(time);
            values.push(value);
        }
    }
    (!times.is_empty()).then_some(Series {
        label,
        times,
        values,
    })
}

fn parse_date(text: &str) -> Option<f64> {
    let mut parts = text.split([' ', '/', ':']);
    let mut number = || parts.next()?.parse::<i64>().ok();
    let (month, day, year) = (number()?, number()?, number()? + 2000);
    let (hour, minute, second) = (number()?, number()?, number()?);
    let afternoon = text.ends_with("PM");
    let hour = hour % 12 + if afternoon { 12 } else { 0 };
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Days since 1970-01-01 in the Gregorian calendar, years starting in March.
    let year = if month <= 2 { year - 1 } else { year };
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    let days = year.div_euclid(400) * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year
        - 719_468;
    Some((days * 86_400 + hour * 3600 + minute * 60 + second) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_map_to_epoch_seconds() {
        assert_eq!(parse_date("01/01/00 12:00:00 AM"), Some(946_684_800.0));
        assert_eq!(parse_date("03/01/24 12:00:01 PM"), Some(1_709_294_401.0));
        assert_eq!(parse_date("nonsense"), None);
    }

    #[test]
    fn csv_rows_without_value_are_skipped() {
        let csv = "\u{feff}\"Title\"\r\n\"#\",\"Date\",\"Pressure\"\r\n\
                   1,01/01/00 12:00:00 AM,101.5,\r\n2,01/01/00 01:00:00 AM,,Logged\r\n";
        let series = from_csv(csv).unwrap();
        assert_eq!(series.label, "Pressure");
        assert_eq!(series.values, vec![101.5]);
    }

    #[test]
    fn synthetic_series_has_the_requested_length() {
        assert_eq!(synthetic(1000).values.len(), 1000);
    }
}
