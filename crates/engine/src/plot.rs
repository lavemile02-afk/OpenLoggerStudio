//! The data of a chart: only what a window of the given width can show is handed out.

use crate::Document;
use crate::downsample::min_max;

/// The first series of a document, ready for drawing.
#[derive(Debug, Default)]
pub struct Plot {
    /// Seconds since the Unix epoch shifted to the time zone of the file, ascending.
    times: Vec<f64>,
    /// One per channel, as long as `times`; `NaN` where there is no value.
    columns: Vec<Vec<f64>>,
}

impl Plot {
    pub fn new(document: &Document) -> Self {
        let dataset = &document.dataset;
        let Some(series) = dataset.series.first() else {
            return Self::default();
        };
        let offset = f64::from(dataset.time_basis.offset_seconds.unwrap_or(0));
        // Rows of a text file may be out of order; a chart needs them sorted.
        let mut order: Vec<usize> = (0..series.times.len()).collect();
        order.sort_by_key(|&row| series.times.get(row).copied());
        let times = order
            .iter()
            .filter_map(|&row| series.times.get(row))
            .map(|time| time.unix_micros() as f64 / 1e6 + offset)
            .collect();
        let columns = series
            .columns
            .iter()
            .map(|column| {
                order
                    .iter()
                    .map(|&row| match column.flags.get(row) {
                        Some(core_model::Quality::Missing) | None => f64::NAN,
                        Some(_) => column.values.get(row).copied().unwrap_or(f64::NAN),
                    })
                    .collect()
            })
            .collect();
        Self { times, columns }
    }

    /// First and last times.
    pub fn span(&self) -> Option<(f64, f64)> {
        Some((*self.times.first()?, *self.times.last()?))
    }

    /// The rows to draw between `from` and `to`, with one neighbour on each side: the
    /// extremes of every channel, at most `points` per channel. Returned flat: all the
    /// times, then each channel at those times.
    pub fn window(&self, from: f64, to: f64, points: usize) -> Vec<f64> {
        let first = self.times.partition_point(|&time| time < from);
        let last = self.times.partition_point(|&time| time <= to);
        let first = first.saturating_sub(1);
        let last = last.saturating_add(1).min(self.times.len());
        let mut kept: Vec<usize> = self
            .columns
            .iter()
            .flat_map(|column| min_max(column, first, last, points))
            .collect();
        kept.sort_unstable();
        kept.dedup();
        std::iter::once(&self.times)
            .chain(&self.columns)
            .flat_map(|column| kept.iter().filter_map(|&row| column.get(row).copied()))
            .collect()
    }
}

#[cfg(test)]
#[allow(clippy::indexing_slicing, clippy::arithmetic_side_effects)]
mod tests {
    use super::*;

    #[test]
    fn a_window_keeps_extremes_neighbours_and_equal_lengths() {
        let mut plot = Plot {
            times: (0..100_000).map(f64::from).collect(),
            columns: vec![vec![0.0; 100_000], vec![1.0; 100_000]],
        };
        plot.columns[0][500] = 9.0;
        plot.columns[1][70_000] = -9.0;
        let data = plot.window(0.0, 99_999.0, 100);
        assert_eq!(data.len() % 3, 0);
        let rows = data.len() / 3;
        assert!(rows <= 200, "{rows}");
        assert!(data[rows..2 * rows].contains(&9.0));
        assert!(data[2 * rows..].contains(&-9.0));
        assert!(data[..rows].windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(plot.window(10.5, 12.5, 100)[..4], [10.0, 11.0, 12.0, 13.0]);
        assert!(Plot::default().window(0.0, 1.0, 100).is_empty());
        assert_eq!(plot.span(), Some((0.0, 99_999.0)));
    }
}
