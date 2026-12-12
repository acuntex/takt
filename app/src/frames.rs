//! How long the frames take, as a log line every 5 s: the time between two swaps (what the screen
//! shows: 16.7 ms is 60 fps) and the time from the start of a frame to its swap (events, drawing and the swap itself). The TV has no tool to
//! see this, and a frame over 22 ms is the budget's limit. A window that was hidden shows as one
//! long period when it comes back.

use std::time::{Duration, Instant};

/// A report comes this often.
const EVERY: Duration = Duration::from_secs(5);
/// A frame longer than this (ms) is slow.
const SLOW_MS: f32 = 22.0;

pub struct Frames {
    draw: Vec<f32>,
    work: Vec<f32>,
    period: Vec<f32>,
    since: Instant,
    last_swap: Option<Instant>,
}

impl Frames {
    pub fn new(now: Instant) -> Self {
        Self {
            draw: Vec::new(),
            work: Vec::new(),
            period: Vec::new(),
            since: now,
            last_swap: None,
        }
    }

    /// Notes a swap at `now`: `draw` is the time from the start of the frame to the call of the
    /// swap (the CPU's share), `work` the time to its return; every 5 s it returns the report line.
    pub fn swapped(&mut self, now: Instant, draw: Duration, work: Duration) -> Option<String> {
        if let Some(last) = self.last_swap.replace(now) {
            self.period
                .push(now.duration_since(last).as_secs_f32() * 1000.0);
        }
        self.draw.push(draw.as_secs_f32() * 1000.0);
        self.work.push(work.as_secs_f32() * 1000.0);
        if now.duration_since(self.since) < EVERY {
            return None;
        }
        let line = report(&self.draw, &self.work, &self.period);
        self.draw.clear();
        self.work.clear();
        self.period.clear();
        self.since = now;
        Some(line)
    }
}

/// The value `q` (0 to 1) of the way up the sorted values, nearest rank; 0 for none.
fn percentile(sorted: &[f32], q: f32) -> f32 {
    if sorted.is_empty() {
        return 0.0;
    }
    let rank = (q * sorted.len() as f32).ceil() as usize;
    sorted[rank.clamp(1, sorted.len()) - 1]
}

fn sorted(values: &[f32]) -> Vec<f32> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted
}

/// "frames 297: period p50 16.7 p95 17.1 max 40.2 ms, work p50 4.0 p95 7.5 ms, draw p50 3.0 p95 6.0 ms, 2 over 22 ms".
pub fn report(draw: &[f32], work: &[f32], period: &[f32]) -> String {
    let (draw, work, period) = (sorted(draw), sorted(work), sorted(period));
    let slow = period.iter().filter(|&&ms| ms > SLOW_MS).count();
    format!(
        "frames {}: period p50 {:.1} p95 {:.1} max {:.1} ms, work p50 {:.1} p95 {:.1} ms, draw p50 {:.1} p95 {:.1} ms, {} over {} ms",
        period.len(),
        percentile(&period, 0.5),
        percentile(&period, 0.95),
        period.last().copied().unwrap_or(0.0),
        percentile(&work, 0.5),
        percentile(&work, 0.95),
        percentile(&draw, 0.5),
        percentile(&draw, 0.95),
        slow,
        SLOW_MS
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_report_names_the_median_the_95th_percentile_the_worst_and_the_slow_ones() {
        let period: Vec<f32> = (1..=20).map(|n| n as f32).collect();
        let work = [2.0, 4.0, 6.0, 8.0];
        let draw = [1.0, 2.0, 3.0, 5.0];
        assert_eq!(
            report(&draw, &work, &period),
            "frames 20: period p50 10.0 p95 19.0 max 20.0 ms, work p50 4.0 p95 8.0 ms, draw p50 2.0 p95 5.0 ms, 0 over 22 ms"
        );
        let slow = [16.0, 23.0, 22.0, 30.0];
        assert!(
            report(&[], &[], &slow).ends_with("2 over 22 ms"),
            "22 itself is not slow"
        );
    }

    #[test]
    fn a_report_of_nothing_is_zeros() {
        assert_eq!(
            report(&[], &[], &[]),
            "frames 0: period p50 0.0 p95 0.0 max 0.0 ms, work p50 0.0 p95 0.0 ms, draw p50 0.0 p95 0.0 ms, 0 over 22 ms"
        );
    }

    #[test]
    fn a_line_comes_every_5_s_and_starts_a_new_window() {
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        let mut frames = Frames::new(t0);
        let work = Duration::from_millis(4);
        let draw = Duration::from_millis(3);
        assert_eq!(frames.swapped(at(0), draw, work), None);
        assert_eq!(frames.swapped(at(20), draw, work), None);
        assert_eq!(frames.swapped(at(4_999), draw, work), None);
        let line = frames
            .swapped(at(5_000), draw, work)
            .expect("a report at 5 s");
        assert_eq!(
            line,
            "frames 3: period p50 20.0 p95 4979.0 max 4979.0 ms, work p50 4.0 p95 4.0 ms, draw p50 3.0 p95 3.0 ms, 1 over 22 ms"
        );
        assert_eq!(frames.swapped(at(5_020), draw, work), None);
        let next = frames
            .swapped(at(10_000), draw, Duration::from_millis(9))
            .expect("and again");
        assert_eq!(
            next,
            "frames 2: period p50 20.0 p95 4980.0 max 4980.0 ms, work p50 4.0 p95 9.0 ms, draw p50 3.0 p95 3.0 ms, 1 over 22 ms"
        );
    }
}
