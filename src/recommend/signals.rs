//! How one person's history with one title reads as one number, its strength: from `MIN` (clearly not for them) to
//! `MAX` (loved it, came back to it). Every signal adds to the others and none replaces one (the owner's rule: nothing
//! overrides anything). A film is one title; a show is one title too, however many episodes it has, and its strength
//! comes from how the person took to it as a whole (`show`).

use crate::playback::SEEN_AT;

pub const DAY: i64 = 86_400;

/// The strength is kept within these.
pub const MIN: f64 = -1.5;
pub const MAX: f64 = 2.0;

/// Seen once.
const SEEN: f64 = 0.6;
/// Added per rewatch, on a log scale: once is about +0.35, three times about +0.7.
const REWATCH: f64 = 0.5;
/// Plays of one title closer than this are one viewing, resumed; further apart, a new viewing.
const VIEWING_GAP_S: i64 = 7 * DAY;
/// Less than this in all is a look, not a try.
const MIN_WATCHED_S: i64 = 120;
/// A show needs a little more before it says anything.
const MIN_SHOW_WATCHED_S: i64 = 300;
/// How much a stop counts when only the play's length is known (Jellystat's plays), against a measured position.
const ESTIMATED: f64 = 0.6;
/// What a person says themselves, and Jellyfin's heart.
const LIKE: f64 = 0.6;
const DISLIKE: f64 = -0.8;
const FAVOURITE: f64 = 0.4;
const RATING: [f64; 5] = [-0.8, -0.4, 0.0, 0.4, 0.8];
/// A show nobody has come back to for this long, with episodes left, was put down.
const STALLED_S: i64 = 60 * DAY;

/// One play, as the history keeps it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Play {
    pub started_at: i64,
    /// How long it ran.
    pub duration_s: i64,
    /// Where it stopped, when that was measured (FinStats' own plays). An imported play keeps only its length.
    pub position_s: Option<i64>,
}

/// What a person said about a title: a thumb (-1, 0, 1), a rating from 1 to 5, Jellyfin's favourite, and when.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Said {
    pub thumb: i8,
    pub rating: Option<u8>,
    pub favourite: bool,
    pub at: i64,
}

impl Said {
    /// What it adds to the strength. A like and a rating both count when both were given.
    pub fn value(&self) -> f64 {
        let thumb = match self.thumb.signum() {
            1 => LIKE,
            -1 => DISLIKE,
            _ => 0.0,
        };
        let rating = self.rating.map(|r| RATING[usize::from(r.clamp(1, 5) - 1)]).unwrap_or(0.0);
        thumb + rating + if self.favourite { FAVOURITE } else { 0.0 }
    }

    pub fn is_empty(&self) -> bool {
        self.thumb == 0 && self.rating.is_none() && !self.favourite
    }
}

/// A title's strength for one person, when it was last true, and how much it counts as evidence (a film 1; a show more,
/// for the hours in it, within a bound).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Strength {
    pub value: f64,
    pub at: i64,
    pub weight: f64,
    /// They finished it (a film) or started it (a show): not something to recommend again.
    pub done: bool,
}

/// Stopping at `progress` (0 to just under `SEEN_AT`) and not coming back. Close to nothing early, when they most likely
/// had no time; most negative late, when they most likely did not like it. Linear between the points.
pub fn stop_signal(progress: f64) -> f64 {
    const CURVE: [(f64, f64); 6] = [(0.0, 0.0), (0.05, -0.05), (0.15, -0.12), (0.35, -0.30), (0.60, -0.55), (0.79, -0.60)];
    let p = if progress.is_finite() { progress.max(0.0) } else { 0.0 };
    for w in CURVE.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if p <= x1 {
            return y0 + (y1 - y0) * (p - x0) / (x1 - x0);
        }
    }
    CURVE[CURVE.len() - 1].1
}

/// How much an unfinished viewing counts by its age: nothing for two weeks (they may still finish it), half until a
/// month, then all of it.
pub fn grace(age_s: i64) -> f64 {
    if age_s < 14 * DAY {
        0.0
    } else if age_s < 30 * DAY {
        0.5
    } else {
        1.0
    }
}

/// Plays of one title with no gap longer than `VIEWING_GAP_S` between them.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Viewing {
    last: i64,
    /// How far it got, 0 to 1: the furthest measured position, else the lengths added up.
    frac: f64,
    measured: bool,
    watched_s: i64,
}

fn viewings(plays: &[Play], runtime_s: i64) -> Vec<Viewing> {
    let mut plays = plays.to_vec();
    plays.sort_by_key(|p| p.started_at);
    let mut out: Vec<Viewing> = vec![];
    let mut group: Vec<Play> = vec![];
    let close = |group: &[Play]| -> Viewing {
        let measured = group.iter().any(|p| p.position_s.is_some());
        let watched_s = group.iter().map(|p| p.duration_s.max(0)).fold(0i64, i64::saturating_add);
        let reach = if measured { group.iter().filter_map(|p| p.position_s).max().unwrap_or(0) } else { watched_s };
        let frac = if runtime_s > 0 { (reach as f64 / runtime_s as f64).clamp(0.0, 1.0) } else { 0.0 };
        let last = group.iter().map(|p| p.started_at.saturating_add(p.duration_s.max(0))).max().unwrap_or(0);
        Viewing { last, frac, measured, watched_s }
    };
    for p in plays {
        if group.last().is_some_and(|prev| p.started_at - prev.started_at.saturating_add(prev.duration_s.max(0)) > VIEWING_GAP_S) {
            out.push(close(&group));
            group.clear();
        }
        group.push(p);
    }
    if !group.is_empty() {
        out.push(close(&group));
    }
    out
}

/// A film, from its plays (`runtime_s` its length), whether Jellyfin or the person marked it seen, and what they said.
pub fn movie(plays: &[Play], runtime_s: i64, marked_seen: bool, said: Said, now: i64) -> Option<Strength> {
    let vs = viewings(plays, runtime_s);
    let watched: i64 = vs.iter().map(|v| v.watched_s).fold(0, i64::saturating_add);
    if watched < MIN_WATCHED_S && !marked_seen && said.is_empty() {
        return None;
    }
    let seen = vs.iter().filter(|v| v.frac >= SEEN_AT).count();
    let implicit = if seen > 0 || marked_seen {
        SEEN + REWATCH * (seen.max(1) as f64).ln()
    } else if let Some(last) = vs.iter().max_by_key(|v| v.last) {
        let tries = vs.iter().filter(|v| v.watched_s >= MIN_WATCHED_S).count();
        let retry = if tries >= 2 { 1.5 } else { 1.0 };
        let sure = if last.measured { 1.0 } else { ESTIMATED };
        let progress = vs.iter().map(|v| v.frac).fold(0.0, f64::max);
        stop_signal(progress) * grace(now - last.last) * retry * sure
    } else {
        0.0
    };
    let at = vs.iter().map(|v| v.last).max().unwrap_or(0).max(said.at);
    Some(Strength { value: (implicit + said.value()).clamp(MIN, MAX), at, weight: 1.0, done: seen > 0 || marked_seen })
}

/// One episode's plays and whether it was marked seen.
#[derive(Debug, Clone, PartialEq)]
pub struct Episode {
    pub plays: Vec<Play>,
    pub runtime_s: i64,
    pub marked_seen: bool,
}

/// A show as one title: how much of it they saw, how fast, whether they caught up or put it down, and where.
/// `available` is how many episodes the library holds.
pub fn show(episodes: &[Episode], available: usize, said: Said, now: i64) -> Option<Strength> {
    let mut seen_eps = 0usize;
    let mut rewatched_eps = 0usize;
    let mut watched_s = 0i64;
    let mut days = std::collections::HashSet::new();
    // The episode played last: (its last moment, how far it got, measured).
    let mut latest: Option<(i64, f64, bool, bool)> = None;
    for e in episodes {
        let vs = viewings(&e.plays, e.runtime_s);
        let seen = vs.iter().filter(|v| v.frac >= SEEN_AT).count();
        if seen > 0 || e.marked_seen {
            seen_eps += 1;
        }
        if seen >= 2 {
            rewatched_eps += 1;
        }
        watched_s = vs.iter().map(|v| v.watched_s).fold(watched_s, i64::saturating_add);
        days.extend(e.plays.iter().map(|p| p.started_at.div_euclid(DAY)));
        if let Some(v) = vs.iter().max_by_key(|v| v.last)
            && latest.is_none_or(|(at, ..)| v.last > at)
        {
            latest = Some((v.last, vs.iter().map(|v| v.frac).fold(0.0, f64::max), v.measured, seen > 0 || e.marked_seen));
        }
    }
    let started = watched_s > 0 || seen_eps > 0;
    if watched_s < MIN_SHOW_WATCHED_S && seen_eps == 0 && said.is_empty() {
        return None;
    }
    let available = available.max(seen_eps).max(1);
    let frac = seen_eps as f64 / available as f64;
    let caught_up = seen_eps >= available;
    let last_at = latest.map(|(at, ..)| at).unwrap_or(0);
    let stalled = started && !caught_up && now - last_at > STALLED_S;
    let implicit = if !started {
        0.0
    } else if stalled && seen_eps <= 2 {
        // Tried it, and it did not take.
        -0.5
    } else {
        let pace = seen_eps as f64 / days.len().max(1) as f64;
        let engagement = 0.5 * frac.sqrt() + 0.2 * (pace / 3.0).clamp(0.0, 1.0) + if caught_up { 0.15 } else { 0.0 };
        // Put down halfway: it counts less the further in they got, since thirty episodes in they liked a lot of it.
        let drop = if stalled { -0.3 * (1.0 - frac) / (1.0 + seen_eps as f64 / 10.0) } else { 0.0 };
        // The last episode abandoned partway, and never gone back to.
        let last_ep = match latest {
            Some((at, progress, measured, false)) => stop_signal(progress) * 0.3 * grace(now - at) * if measured { 1.0 } else { ESTIMATED },
            _ => 0.0,
        };
        let rewatch = REWATCH * (1.0 + rewatched_eps as f64 / 10.0).ln();
        engagement + drop + last_ep + rewatch
    };
    let hours = watched_s as f64 / 3600.0;
    let weight = (1.0 + 0.4 * (1.0 + hours / 10.0).ln()).min(2.5);
    Some(Strength { value: (implicit + said.value()).clamp(MIN, MAX), at: last_at.max(said.at), weight, done: started })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_800_000_000;
    const FILM: i64 = 6000;

    fn imported(days_ago: i64, watched_s: i64) -> Play {
        Play { started_at: NOW - days_ago * DAY, duration_s: watched_s, position_s: None }
    }

    fn measured(days_ago: i64, watched_s: i64, stopped_at: i64) -> Play {
        Play { started_at: NOW - days_ago * DAY, duration_s: watched_s, position_s: Some(stopped_at) }
    }

    fn film(plays: &[Play]) -> f64 {
        movie(plays, FILM, false, Said::default(), NOW).expect("a film with plays has a strength").value
    }

    #[test]
    fn stopping_early_is_nearly_nothing_and_stopping_late_is_the_strongest_no() {
        assert!(stop_signal(0.05).abs() < 0.06, "5% in: most likely no time");
        assert!(stop_signal(0.65) < stop_signal(0.30), "60 to 70% in says more than 30%");
        assert!(stop_signal(0.65) < -0.5);
        assert_eq!(stop_signal(0.0), 0.0);
        assert!(stop_signal(f64::NAN).abs() < 1e-9, "no runtime is no signal");
    }

    #[test]
    fn a_seen_film_counts_and_rewatches_add_on_a_log_scale() {
        let once = film(&[imported(100, 5800)]);
        let twice = film(&[imported(100, 5800), imported(50, 5800)]);
        let four = film(&[imported(200, 5800), imported(150, 5800), imported(100, 5800), imported(50, 5800)]);
        assert!((once - 0.6).abs() < 1e-9);
        assert!(twice > once + 0.3, "a rewatch boosts it a lot");
        assert!(four - twice < twice - once + 0.5, "but each one adds less");
    }

    #[test]
    fn plays_within_a_week_are_one_viewing_resumed_not_a_rewatch() {
        // Watched in two sittings a day apart: seen once, not twice, and not abandoned.
        let resumed = film(&[imported(40, 3000), imported(39, 2900)]);
        assert!((resumed - 0.6).abs() < 1e-9, "{resumed}");
    }

    #[test]
    fn an_unfinished_film_waits_two_weeks_before_it_counts_against_it() {
        assert_eq!(film(&[measured(3, 4000, 4000)]), 0.0, "still watching, maybe");
        let half = film(&[measured(20, 4000, 4000)]);
        let full = film(&[measured(60, 4000, 4000)]);
        assert!(full < half && half < 0.0, "{half} {full}");
    }

    #[test]
    fn a_measured_stop_counts_more_than_one_worked_out_from_the_length() {
        let m = film(&[measured(60, 4000, 4000)]);
        let e = film(&[imported(60, 4000)]);
        assert!(m < e && e < 0.0, "{m} {e}");
    }

    #[test]
    fn trying_twice_and_never_finishing_is_a_clearer_no() {
        let once = film(&[measured(90, 2000, 2000)]);
        let twice = film(&[measured(90, 2000, 2000), measured(40, 2100, 2100)]);
        assert!(twice < once, "{once} {twice}");
    }

    #[test]
    fn a_glance_is_nothing_at_all() {
        assert_eq!(movie(&[imported(30, 60)], FILM, false, Said::default(), NOW), None);
    }

    #[test]
    fn what_a_person_says_adds_and_never_replaces() {
        let seen = [imported(30, 5800)];
        let disliked = movie(&seen, FILM, false, Said { thumb: -1, ..Said::default() }, NOW).unwrap().value;
        assert!((disliked - -0.2).abs() < 1e-9, "watched it all and disliked it: {disliked}");
        let loved = [imported(300, 5800), imported(200, 5800), imported(100, 5800), imported(30, 5800)];
        let still = movie(&loved, FILM, false, Said { thumb: -1, ..Said::default() }, NOW).unwrap().value;
        assert!(still > 0.0, "rewatched three times: the dislike pulls it down but does not flip it ({still})");
        let liked_unseen = movie(&[], FILM, false, Said { thumb: 1, at: NOW, ..Said::default() }, NOW).unwrap();
        assert!((liked_unseen.value - 0.6).abs() < 1e-9 && !liked_unseen.done);
        let rated = movie(&seen, FILM, false, Said { thumb: 1, rating: Some(5), favourite: true, at: NOW }, NOW).unwrap().value;
        assert_eq!(rated, MAX, "kept within the bound");
    }

    #[test]
    fn a_mark_counts_as_seen_without_plays() {
        let s = movie(&[], FILM, true, Said::default(), NOW).unwrap();
        assert!((s.value - 0.6).abs() < 1e-9 && s.done);
    }

    fn episodes(seen: usize, days_ago_first: i64, per_day: usize) -> Vec<Episode> {
        (0..seen)
            .map(|n| Episode { plays: vec![imported(days_ago_first - (n / per_day.max(1)) as i64, 2500)], runtime_s: 2600, marked_seen: false })
            .collect()
    }

    #[test]
    fn a_show_is_one_title_however_many_episodes() {
        let binged = show(&episodes(100, 400, 5), 100, Said::default(), NOW).unwrap();
        assert!(binged.weight < 2.5 && binged.weight > 1.5, "100 episodes weigh about two films, not a hundred: {}", binged.weight);
        assert!(binged.value > 0.8 && binged.value <= MAX, "{}", binged.value);
        assert!(binged.done);
    }

    #[test]
    fn a_show_put_down_after_two_episodes_is_a_no_and_after_thirty_barely_counts_against() {
        let tried = show(&episodes(2, 200, 1), 50, Said::default(), NOW).unwrap().value;
        assert!(tried <= -0.5, "{tried}");
        let far = show(&episodes(30, 300, 2), 60, Said::default(), NOW).unwrap().value;
        assert!(far > 0.2, "half of it seen: they liked a lot of it ({far})");
    }

    #[test]
    fn a_show_still_being_watched_is_not_put_down() {
        let watching = show(&episodes(2, 10, 1), 50, Said::default(), NOW).unwrap().value;
        assert!(watching > 0.0, "{watching}");
    }

    #[test]
    fn a_fast_pace_and_catching_up_count_for_a_show() {
        let slow = show(&episodes(10, 400, 1), 10, Said::default(), NOW).unwrap().value;
        let fast = show(&episodes(10, 400, 5), 10, Said::default(), NOW).unwrap().value;
        let not_caught_up = show(&episodes(10, 400, 5), 40, Said::default(), NOW).unwrap().value;
        assert!(fast > slow && fast > not_caught_up, "{slow} {fast} {not_caught_up}");
    }
}
