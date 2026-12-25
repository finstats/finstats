//! Choosing what to show from a person's stored scores, at random but leaning towards the best: every refresh is a
//! new draw, and the randomness slider says how far down the list a draw may reach. Nothing here computes a score.

use super::signals::DAY;

/// The slider (0 to 100) as a temperature: 0 almost always the very top, 100 close to an even draw over the pool.
pub fn temperature(slider: i64) -> f64 {
    let s = slider.clamp(0, 100) as f64 / 100.0;
    0.05 * 60f64.powf(s)
}

/// Scores as standard scores within their pool, so one slider position feels the same for everybody.
pub fn zscores(scores: &[f64]) -> Vec<f64> {
    let n = scores.len() as f64;
    if scores.is_empty() {
        return vec![];
    }
    let mean = scores.iter().sum::<f64>() / n;
    let sd = (scores.iter().map(|s| (s - mean).powi(2)).sum::<f64>() / n).sqrt();
    scores.iter().map(|s| if sd > 1e-9 { (s - mean) / sd } else { 0.0 }).collect()
}

/// The order a draw takes, best first: each score divided by the temperature plus Gumbel noise, which is a draw without
/// replacement weighted by `exp(score / t)`. `uniform` gives numbers in (0, 1).
pub fn draw_order(scores: &[f64], t: f64, mut uniform: impl FnMut() -> f64) -> Vec<usize> {
    let t = t.max(1e-6);
    let mut keyed: Vec<(usize, f64)> = scores
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let u = uniform().clamp(1e-12, 1.0 - 1e-12);
            (i, s / t - (-u.ln()).ln())
        })
        .collect();
    keyed.sort_by(|a, b| b.1.total_cmp(&a.1));
    keyed.into_iter().map(|(i, _)| i).collect()
}

/// How tired a title is of being shown, in standard-score units, from when it was shown without being opened. Two
/// parts: shown a lot today, which is gone by tomorrow (a hundred refreshes mean "not today", not "never"); and
/// passed over on many separate days lately, which lowers it for a while and then fades too.
pub fn fatigue(shown: &[i64], opened: Option<i64>, now: i64) -> f64 {
    const SHORT_HALF_S: f64 = 8.0 * 3600.0;
    let since = opened.unwrap_or(i64::MIN);
    let shown: Vec<i64> = shown.iter().copied().filter(|at| *at > since && *at <= now).collect();
    if shown.is_empty() {
        return 0.0;
    }
    let recent: f64 = shown.iter().map(|at| 0.5f64.powf((now - at) as f64 / SHORT_HALF_S)).sum();
    let short = 1.0 - (-recent / 3.0).exp();
    let days: std::collections::HashSet<i64> = shown.iter().filter(|at| now - **at <= 30 * DAY).map(|at| at.div_euclid(DAY)).collect();
    let last = shown.iter().max().copied().unwrap_or(now);
    let long = days.len() as f64 / 30.0 * 0.5f64.powf((now - last) as f64 / (14.0 * DAY as f64)) * 2.0;
    short + long.min(1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;

    /// A fixed sequence standing in for the random source.
    fn seq(seed: u64) -> impl FnMut() -> f64 {
        let mut x = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        move || {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((x >> 11) as f64 + 0.5) / (1u64 << 53) as f64
        }
    }

    #[test]
    fn a_cold_draw_keeps_to_the_top_and_a_hot_one_reaches_down() {
        let scores = zscores(&(0..100).map(|i| -(i as f64)).collect::<Vec<_>>());
        let reach = |slider: i64| -> f64 {
            (0..200).map(|seed| draw_order(&scores, temperature(slider), seq(seed))[..10].iter().map(|i| *i as f64).sum::<f64>() / 10.0).sum::<f64>() / 200.0
        };
        let cold = reach(0);
        let warm = reach(35);
        let hot = reach(100);
        assert!(cold < 6.0, "slider 0 is about the top ten: {cold}");
        assert!(cold < warm && warm < hot, "{cold} {warm} {hot}");
        assert!(hot > 30.0, "slider 100 is close to even: {hot}");
    }

    #[test]
    fn every_refresh_is_a_new_draw() {
        let scores = zscores(&(0..300).map(|i| -(i as f64) / 30.0).collect::<Vec<_>>());
        let a = draw_order(&scores, temperature(35), seq(1));
        let b = draw_order(&scores, temperature(35), seq(2));
        assert_ne!(a[..10], b[..10]);
    }

    #[test]
    fn standard_scores_of_one_value_are_all_zero() {
        assert_eq!(zscores(&[3.0, 3.0]), vec![0.0, 0.0]);
        assert!(zscores(&[]).is_empty());
    }

    #[test]
    fn a_hundred_refreshes_today_are_gone_by_next_week() {
        let today: Vec<i64> = (0..100).map(|n| NOW - n * 60).collect();
        let now_tired = fatigue(&today, None, NOW);
        let next_week = fatigue(&today, None, NOW + 7 * DAY);
        assert!(now_tired > 0.9, "{now_tired}");
        assert!(next_week < 0.1, "a hundred refreshes on one day count as one day: {next_week}");
    }

    #[test]
    fn passed_over_on_many_days_weighs_longer_and_fades_too() {
        let fifteen_days: Vec<i64> = (0..15).map(|d| NOW - d * DAY - 3600).collect();
        let one_day: Vec<i64> = vec![NOW - 3600 - 14 * DAY];
        let many = fatigue(&fifteen_days, None, NOW + DAY);
        let once = fatigue(&one_day, None, NOW + DAY);
        assert!(many > once + 0.3, "{many} {once}");
        assert!(fatigue(&fifteen_days, None, NOW + 60 * DAY) < 0.1, "and it fades");
    }

    #[test]
    fn opening_a_title_resets_its_fatigue() {
        let shown: Vec<i64> = (0..20).map(|n| NOW - n * 3600).collect();
        assert_eq!(fatigue(&shown, Some(NOW), NOW), 0.0);
        assert_eq!(fatigue(&[], None, NOW), 0.0);
    }
}
