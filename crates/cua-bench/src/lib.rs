//! Statistics helpers for benchmark reports (spec section 12): percentiles and the exact
//! one-sided Clopper-Pearson lower bound. No sample is ever dropped here.

/// Nearest-rank percentile (p in 0..=100) over all samples, including slow/failed ones.
pub fn percentile(samples: &[f64], p: f64) -> Option<f64> {
    if samples.is_empty() {
        return None;
    }
    let mut v = samples.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank = ((p / 100.0) * v.len() as f64).ceil().max(1.0) as usize;
    Some(v[rank.min(v.len()) - 1])
}

fn ln_choose(n: u64, k: u64) -> f64 {
    let mut s = 0.0;
    for i in 0..k {
        s += ((n - i) as f64).ln() - ((i + 1) as f64).ln();
    }
    s
}

/// P(X >= k) for X ~ Bin(n, p).
fn binom_sf_ge(n: u64, k: u64, p: f64) -> f64 {
    if k == 0 {
        return 1.0;
    }
    let (lp, lq) = (p.ln(), (1.0 - p).ln());
    (k..=n)
        .map(|i| (ln_choose(n, i) + i as f64 * lp + (n - i) as f64 * lq).exp())
        .sum()
}

/// Exact one-sided lower confidence bound for a success probability (confidence = 1 - alpha).
pub fn clopper_pearson_lower(successes: u64, n: u64, alpha: f64) -> f64 {
    if n == 0 || successes == 0 {
        return 0.0;
    }
    // smallest p such that P(X >= successes | p) >= alpha
    let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
    for _ in 0..80 {
        let mid = 0.5 * (lo + hi);
        if binom_sf_ge(n, successes, mid) >= alpha {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    hi
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_keeps_outliers() {
        let v = [1.0, 2.0, 3.0, 4.0, 1000.0];
        assert_eq!(percentile(&v, 50.0), Some(3.0));
        assert_eq!(percentile(&v, 99.0), Some(1000.0));
        assert_eq!(percentile(&[], 50.0), None);
    }

    #[test]
    fn cp_300_of_300_is_about_99_0_percent() {
        // spec section 12: 300/300 gives a lower bound around 99.006% (one-sided 95%)
        let lb = clopper_pearson_lower(300, 300, 0.05);
        assert!((lb - 0.99006).abs() < 1e-4, "{lb}");
    }

    #[test]
    fn cp_2995_of_2995_reaches_99_9() {
        let lb = clopper_pearson_lower(2995, 2995, 0.05);
        assert!((0.9990..0.9991).contains(&lb), "{lb}");
    }
}
