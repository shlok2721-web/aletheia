//! Pure (GTK-free) layout maths for rendered tables.
//!
//! Kept separate from `buffer.rs` so it can be unit-tested on a headless
//! machine (see the module's tests) — nothing here touches GTK types.

/// Narrowest a table column may be dragged / auto-fitted to, in logical px.
pub const MIN_COL_WIDTH: i32 = 56;
/// Widest a column may be dragged to.
pub const MAX_COL_WIDTH: i32 = 2400;
/// Half-width of the grab zone around a column boundary, in px.
pub const GRAB_TOLERANCE: f64 = 5.0;

/// Relative "wish" of each column, from the longest cell (in chars) of that
/// column. Clamped so one huge paragraph cannot starve its neighbours and a
/// column of single digits still gets a usable width — this mirrors how an
/// HTML `table-layout: auto` table shares space.
pub fn column_weights(max_chars: &[usize]) -> Vec<f64> {
    max_chars
        .iter()
        .map(|&c| (c as f64).clamp(6.0, 60.0))
        .collect()
}

/// Split `avail` pixels between columns proportionally to `weights`, never
/// going below `min_col`, and summing to exactly `avail` (so the table spans
/// the whole visible width). If even all-minimum columns do not fit, every
/// column gets `min_col` (the table then scrolls horizontally).
pub fn fit_widths(weights: &[f64], avail: i32, min_col: i32) -> Vec<i32> {
    let n = weights.len();
    if n == 0 {
        return Vec::new();
    }
    let min_total = min_col.saturating_mul(n as i32);
    if avail <= min_total {
        return vec![min_col; n];
    }

    // Columns whose proportional share would be < min_col are pinned to
    // min_col; the rest share what is left. Repeat until stable (≤ n rounds).
    let mut pinned = vec![false; n];
    loop {
        let pinned_total: i32 = pinned.iter().filter(|p| **p).count() as i32 * min_col;
        let remaining = (avail - pinned_total) as f64;
        let wsum: f64 = (0..n).filter(|&i| !pinned[i]).map(|i| weights[i]).sum();
        if wsum <= 0.0 {
            break;
        }
        let mut changed = false;
        for i in 0..n {
            if !pinned[i] && remaining * weights[i] / wsum < min_col as f64 {
                pinned[i] = true;
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let pinned_total: i32 = pinned.iter().filter(|p| **p).count() as i32 * min_col;
    let remaining = (avail - pinned_total).max(0) as f64;
    let wsum: f64 = (0..n).filter(|&i| !pinned[i]).map(|i| weights[i]).sum();
    let mut out: Vec<i32> = (0..n)
        .map(|i| {
            if pinned[i] {
                min_col
            } else if wsum > 0.0 {
                ((remaining * weights[i] / wsum).floor() as i32).max(min_col)
            } else {
                min_col
            }
        })
        .collect();

    // Hand the rounding remainder to the widest flexible column so the sum
    // is exactly `avail`.
    let diff = avail - out.iter().sum::<i32>();
    if diff != 0 {
        if let Some(i) = (0..n)
            .filter(|&i| !pinned[i])
            .max_by_key(|&i| out[i])
        {
            out[i] = (out[i] + diff).max(min_col);
        }
    }
    out
}

/// Which column boundary (index of the column whose RIGHT edge it is) lies
/// within `tolerance` px of `x`? Picks the closest one.
pub fn boundary_hit(widths: &[i32], x: f64, tolerance: f64) -> Option<usize> {
    let mut edge = 0.0;
    let mut best: Option<(usize, f64)> = None;
    for (i, w) in widths.iter().enumerate() {
        edge += *w as f64;
        let d = (x - edge).abs();
        if d <= tolerance && best.map_or(true, |(_, bd)| d < bd) {
            best = Some((i, d));
        }
    }
    best.map(|(i, _)| i)
}

/// New width for a dragged column.
pub fn dragged_width(start: i32, dx: f64) -> i32 {
    ((start as f64 + dx).round() as i32).clamp(MIN_COL_WIDTH, MAX_COL_WIDTH)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_exactly() {
        for avail in [300, 641, 977, 1920] {
            let w = fit_widths(&[10.0, 30.0, 7.0, 60.0], avail, MIN_COL_WIDTH);
            assert_eq!(w.iter().sum::<i32>(), avail, "{w:?}");
            assert!(w.iter().all(|x| *x >= MIN_COL_WIDTH));
        }
    }

    #[test]
    fn proportional() {
        let w = fit_widths(&[10.0, 30.0], 800, MIN_COL_WIDTH);
        assert_eq!(w, vec![200, 600]);
    }

    #[test]
    fn narrow_column_is_pinned_to_min() {
        let w = fit_widths(&[1.0, 100.0, 100.0], 300, MIN_COL_WIDTH);
        assert_eq!(w[0], MIN_COL_WIDTH);
        assert_eq!(w.iter().sum::<i32>(), 300);
    }

    #[test]
    fn too_narrow_scrolls() {
        let w = fit_widths(&[1.0, 1.0, 1.0], 100, MIN_COL_WIDTH);
        assert_eq!(w, vec![MIN_COL_WIDTH; 3]);
    }

    #[test]
    fn empty() {
        assert!(fit_widths(&[], 500, MIN_COL_WIDTH).is_empty());
    }

    #[test]
    fn weights_clamped() {
        assert_eq!(column_weights(&[0, 200]), vec![6.0, 60.0]);
    }

    #[test]
    fn boundary_detection() {
        let w = [100, 200, 50];
        assert_eq!(boundary_hit(&w, 102.0, GRAB_TOLERANCE), Some(0));
        assert_eq!(boundary_hit(&w, 298.0, GRAB_TOLERANCE), Some(1));
        assert_eq!(boundary_hit(&w, 350.0, GRAB_TOLERANCE), Some(2));
        assert_eq!(boundary_hit(&w, 200.0, GRAB_TOLERANCE), None);
    }

    #[test]
    fn drag_clamps() {
        assert_eq!(dragged_width(100, -500.0), MIN_COL_WIDTH);
        assert_eq!(dragged_width(100, 40.4), 140);
        assert_eq!(dragged_width(100, 1e9), MAX_COL_WIDTH);
    }
}
