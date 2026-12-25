//! Statistics for `bench-compare`: is a difference real, and which files were measured noisily.
//!
//! **Significance.** The per-file median ratio comes with a 95% confidence interval made of two
//! parts, added in quadrature:
//! - **Files:** a bootstrap. The files are resampled with replacement and the median recomputed,
//!   which says how much the median depends on which files are in the corpus.
//! - **Rounds:** a Student t interval over the median ratio of each round on its own (each round
//!   runs one pass of every engine back to back). This carries the run-to-run drift that hits
//!   every file alike, such as the machine slowing down for a while, which the bootstrap cannot
//!   see. Measured: two identical builds gave a files-only interval of 0.998-0.999, which would
//!   have called a no-op "faster"; their rounds were 1.001, 1.000 and 0.996.
//!
//! The verdict is "faster" or "slower" only when the whole interval is on one side of 1.
//!
//! **Noisy files.** The timers report the median run beside the fastest. A file is noisy when its
//! median run is well above its fastest (runs scattered: interrupts, frequency changes, another
//! process), or when its best time differs a lot between rounds.

use crate::live::Sample;

/// Median run / fastest run above this: the runs scattered.
pub const SPREAD_LIMIT: f64 = 1.25;
/// Slowest round's best / fastest round's best above this: the rounds disagree.
pub const ROUNDS_LIMIT: f64 = 1.10;
/// Bootstrap resamples. 2,000 puts the 2.5th and 97.5th percentiles within about ±0.002 of where
/// more resamples would put them.
const RESAMPLES: usize = 2000;

/// A 95% confidence interval.
#[derive(Clone, Copy)]
pub struct Interval {
    pub lo: f64,
    pub hi: f64,
}

/// SplitMix64: small, and seeded the same every time, so a report can be reproduced exactly.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `0..n`.
    fn below(&mut self, n: usize) -> usize {
        ((self.next() as u128 * n as u128) >> 64) as usize
    }
}

fn median_in_place(v: &mut [f64]) -> f64 {
    v.sort_unstable_by(f64::total_cmp);
    crate::live::median(v).unwrap_or(f64::NAN)
}

fn percentile(sorted: &[f64], q: f64) -> f64 {
    let i = ((sorted.len().saturating_sub(1)) as f64 * q).round() as usize;
    sorted.get(i).copied().unwrap_or(f64::NAN)
}

/// 95% bootstrap intervals for the median of `a/b` per file and for the total ratio
/// `sum(a)/sum(b)`, from (subject ns, other ns) pairs.
pub fn bootstrap(pairs: &[(u64, u64)]) -> Option<(Interval, Interval)> {
    let n = pairs.len();
    if n < 2 {
        return None;
    }
    let mut rng = Rng(0x5eed_1077_1e50_0001);
    let mut scratch = vec![0.0; n];
    let mut medians = Vec::with_capacity(RESAMPLES);
    let mut totals = Vec::with_capacity(RESAMPLES);
    for _ in 0..RESAMPLES {
        let (mut sa, mut sb) = (0u64, 0u64);
        for slot in scratch.iter_mut() {
            let (a, b) = pairs.get(rng.below(n)).copied().unwrap_or((0, 1));
            sa += a;
            sb += b;
            *slot = a as f64 / b.max(1) as f64;
        }
        medians.push(median_in_place(&mut scratch));
        totals.push(sa as f64 / sb.max(1) as f64);
    }
    medians.sort_unstable_by(f64::total_cmp);
    totals.sort_unstable_by(f64::total_cmp);
    let ci = |v: &[f64]| Interval {
        lo: percentile(v, 0.025),
        hi: percentile(v, 0.975),
    };
    Some((ci(&medians), ci(&totals)))
}

/// Two-sided 95% Student t quantile for `df` degrees of freedom.
fn t95(df: usize) -> f64 {
    const T: [f64; 10] = [
        12.706, 4.303, 3.182, 2.776, 2.571, 2.447, 2.365, 2.306, 2.262, 2.228,
    ];
    match df {
        0 => f64::INFINITY,
        1..=10 => T.get(df - 1).copied().unwrap_or(2.228),
        11..=20 => 2.13,
        21..=30 => 2.05,
        _ => 1.96,
    }
}

/// The interval around `estimate`: the files part (`files`, from [`bootstrap`]) and the rounds
/// part (from the per-round values), added in quadrature. With one round only the files part is
/// there, and the report says so.
pub fn combine(estimate: f64, files: Interval, rounds: &[f64]) -> Interval {
    let hw_files = (files.hi - files.lo) / 2.0;
    let n = rounds.len();
    let hw_rounds = if n >= 2 {
        let mean = rounds.iter().sum::<f64>() / n as f64;
        let var = rounds.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / (n - 1) as f64;
        t95(n - 1) * (var / n as f64).sqrt()
    } else {
        0.0
    };
    let hw = (hw_files * hw_files + hw_rounds * hw_rounds).sqrt();
    Interval {
        lo: estimate - hw,
        hi: estimate + hw,
    }
}

/// What the interval says.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Verdict {
    Faster,
    Slower,
    Inconclusive,
}

impl Verdict {
    pub fn of(ci: Interval) -> Verdict {
        if ci.hi < 1.0 {
            Verdict::Faster
        } else if ci.lo > 1.0 {
            Verdict::Slower
        } else {
            Verdict::Inconclusive
        }
    }
}

/// (median run / fastest, slowest round's best / fastest), when the file is noisy.
pub fn noise(s: &Sample) -> Option<(f64, f64)> {
    if !s.ok || s.ns == 0 {
        return None;
    }
    let spread = s.median_ns as f64 / s.ns as f64;
    let rounds = s.round_worst as f64 / s.ns as f64;
    (spread > SPREAD_LIMIT || rounds > ROUNDS_LIMIT).then_some((spread, rounds))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_times_give_a_tight_interval_around_one() {
        let pairs: Vec<(u64, u64)> = (1..=200).map(|i| (i * 1000, i * 1000)).collect();
        let (m, t) = bootstrap(&pairs).unwrap();
        assert!((m.lo - 1.0).abs() < 1e-9 && (m.hi - 1.0).abs() < 1e-9);
        assert!((t.lo - 1.0).abs() < 1e-9 && (t.hi - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_clear_speedup_is_significant() {
        // Every file 5% faster, with ±2% jitter.
        let pairs: Vec<(u64, u64)> = (0..300u64)
            .map(|i| (9500 + (i * 37 % 400), 10_000 + (i * 53 % 400)))
            .collect();
        let (m, _) = bootstrap(&pairs).unwrap();
        assert!(m.hi < 1.0, "{} {}", m.lo, m.hi);
        let ci = combine(0.95, m, &[0.95, 0.96, 0.94]);
        assert_eq!(Verdict::of(ci), Verdict::Faster);
        // Rounds that scatter widen the interval past 1.
        let ci = combine(0.95, m, &[0.92, 1.01, 0.94]);
        assert_eq!(Verdict::of(ci), Verdict::Inconclusive);
    }

    #[test]
    fn a_no_op_with_drifting_rounds_is_inconclusive() {
        // The measured case: identical builds, a tight files-only interval below 1.
        let files = Interval {
            lo: 0.998,
            hi: 0.999,
        };
        let ci = combine(0.998, files, &[1.001, 1.000, 0.996]);
        assert_eq!(Verdict::of(ci), Verdict::Inconclusive);
        assert!(ci.lo < 0.993 && ci.hi > 1.003, "{} {}", ci.lo, ci.hi);
    }

    #[test]
    fn noise_flags_scattered_runs_and_disagreeing_rounds() {
        let s = |ns, median_ns, round_worst| Sample {
            bytes: 1,
            ok: true,
            ns,
            median_ns,
            round_worst,
        };
        assert!(noise(&s(100, 110, 105)).is_none());
        assert!(noise(&s(100, 140, 100)).is_some());
        assert!(noise(&s(100, 100, 120)).is_some());
    }
}
