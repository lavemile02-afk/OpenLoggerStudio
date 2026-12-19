//! Reduces a series for display without hiding its extremes.

/// Returns the indices of at most `max_points` values of `values[start..end]`,
/// keeping the minimum and the maximum of each bucket, in their original order.
/// A range that already fits is returned whole. `max_points` below 2 gives nothing.
pub fn min_max(values: &[f64], start: usize, end: usize, max_points: usize) -> Vec<usize> {
    let end = end.min(values.len());
    let start = start.min(end);
    let count = end - start;
    if max_points < 2 {
        return Vec::new();
    }
    if count <= max_points {
        return (start..end).collect();
    }
    let buckets = max_points / 2;
    let mut kept = Vec::with_capacity(buckets * 2);
    for bucket in 0..buckets {
        // count > max_points >= 2 * buckets, so every bucket holds at least two values.
        let from = start + bucket * count / buckets;
        let to = start + (bucket + 1) * count / buckets;
        let (mut low, mut high) = (from, from);
        for (index, value) in values.iter().enumerate().take(to).skip(from) {
            if *value < values[low] || values[low].is_nan() {
                low = index;
            }
            if *value > values[high] || values[high].is_nan() {
                high = index;
            }
        }
        kept.push(low.min(high));
        if low != high {
            kept.push(low.max(high));
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_ranges_are_returned_whole() {
        assert_eq!(min_max(&[1.0, 2.0, 3.0], 0, 3, 10), vec![0, 1, 2]);
        assert_eq!(min_max(&[1.0, 2.0, 3.0], 1, 99, 10), vec![1, 2]);
        assert!(min_max(&[1.0, 2.0], 5, 1, 10).is_empty());
        assert!(min_max(&[1.0, 2.0], 0, 2, 1).is_empty());
    }

    #[test]
    fn extremes_survive_and_order_is_kept() {
        let mut values = vec![0.0; 10_000];
        values[1234] = 50.0;
        values[8765] = -50.0;
        let kept = min_max(&values, 0, values.len(), 100);
        assert!(kept.len() <= 100);
        assert!(kept.contains(&1234) && kept.contains(&8765));
        assert!(kept.windows(2).all(|pair| pair[0] < pair[1]));
    }

    #[test]
    fn missing_values_do_not_hide_real_ones() {
        let mut values = vec![f64::NAN; 100];
        values[3] = 7.0;
        assert!(min_max(&values, 0, 100, 4).contains(&3));
    }
}
