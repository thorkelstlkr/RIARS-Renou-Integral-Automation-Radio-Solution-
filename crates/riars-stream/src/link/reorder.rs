//! Frames come numbered and may arrive late, twice or not at all. `Reorder` hands them on
//! in order: a missing one is waited for `hold`, then given up as lost so the decoder can
//! hide it. The caller passes the time, so it is tested without a clock.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// A frame this far ahead means the sender started again: waiting for the ones between
/// would only add delay.
pub const MAX_AHEAD: u64 = 50;

#[derive(Debug, PartialEq, Eq)]
pub enum Out {
    Frame(Vec<u8>),
    /// The frame never came: the decoder fills its place.
    Lost,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Counts {
    pub lost: u64,
    /// Came after their place was given up, or twice.
    pub late: u64,
    pub restarts: u64,
}

pub struct Reorder {
    hold: Duration,
    next: Option<u64>,
    waiting: BTreeMap<u64, Vec<u8>>,
    /// Since when a frame is missing while later ones wait.
    gap_since: Option<Instant>,
    counts: Counts,
}

impl Reorder {
    pub fn new(hold: Duration) -> Self {
        Self { hold, next: None, waiting: BTreeMap::new(), gap_since: None, counts: Counts::default() }
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// Frame `index` arrived. What can be handed on now goes to `out`.
    pub fn push(&mut self, index: u64, frame: Vec<u8>, now: Instant, out: &mut Vec<Out>) {
        // The last number is never used, so counting on from a frame cannot overflow.
        if index == u64::MAX {
            self.counts.late += 1;
            return;
        }
        let next = *self.next.get_or_insert(index);
        if index < next || self.waiting.contains_key(&index) {
            self.counts.late += 1;
            return;
        }
        if index - next > MAX_AHEAD {
            self.counts.restarts += 1;
            self.waiting.clear();
            self.gap_since = None;
            self.next = Some(index);
        }
        self.waiting.insert(index, frame);
        self.drain(now, out);
    }

    /// Call it every few milliseconds: a frame waited for long enough is given up.
    pub fn poll(&mut self, now: Instant, out: &mut Vec<Out>) {
        let Some(since) = self.gap_since else { return };
        if now.saturating_duration_since(since) < self.hold {
            return;
        }
        let (Some(next), Some(&first)) = (self.next, self.waiting.keys().next()) else { return };
        // Bounded by MAX_AHEAD: nothing further ahead is kept.
        for _ in next..first {
            out.push(Out::Lost);
            self.counts.lost += 1;
        }
        self.next = Some(first);
        self.gap_since = None;
        self.drain(now, out);
    }

    fn drain(&mut self, now: Instant, out: &mut Vec<Out>) {
        let Some(mut next) = self.next else { return };
        while let Some(frame) = self.waiting.remove(&next) {
            out.push(Out::Frame(frame));
            next += 1;
        }
        self.next = Some(next);
        if self.waiting.is_empty() {
            self.gap_since = None;
        } else if self.gap_since.is_none() {
            self.gap_since = Some(now);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOLD: Duration = Duration::from_millis(60);

    fn frames(out: &mut Vec<Out>) -> Vec<String> {
        out.drain(..)
            .map(|o| match o {
                Out::Frame(f) => String::from_utf8(f).unwrap(),
                Out::Lost => "-".to_string(),
            })
            .collect()
    }

    #[test]
    fn frames_in_order_go_straight_through() {
        let (t, mut out) = (Instant::now(), Vec::new());
        let mut r = Reorder::new(HOLD);
        for i in 10..14 {
            r.push(i, i.to_string().into_bytes(), t, &mut out);
        }
        assert_eq!(frames(&mut out), ["10", "11", "12", "13"]);
        r.poll(t + HOLD * 10, &mut out);
        assert!(out.is_empty());
    }

    #[test]
    fn a_late_frame_is_waited_for_and_put_in_its_place() {
        let (t, mut out) = (Instant::now(), Vec::new());
        let mut r = Reorder::new(HOLD);
        r.push(0, b"0".to_vec(), t, &mut out);
        r.push(2, b"2".to_vec(), t, &mut out);
        r.push(3, b"3".to_vec(), t, &mut out);
        assert_eq!(frames(&mut out), ["0"]);
        r.poll(t + HOLD / 2, &mut out);
        assert!(out.is_empty());
        r.push(1, b"1".to_vec(), t + HOLD / 2, &mut out);
        assert_eq!(frames(&mut out), ["1", "2", "3"]);
        assert_eq!(r.counts(), Counts::default());
    }

    #[test]
    fn a_frame_that_never_comes_is_given_up_and_comes_too_late() {
        let (t, mut out) = (Instant::now(), Vec::new());
        let mut r = Reorder::new(HOLD);
        r.push(0, b"0".to_vec(), t, &mut out);
        r.push(3, b"3".to_vec(), t, &mut out);
        r.push(4, b"4".to_vec(), t, &mut out);
        r.poll(t + HOLD, &mut out);
        assert_eq!(frames(&mut out), ["0", "-", "-", "3", "4"]);
        r.push(1, b"1".to_vec(), t + HOLD, &mut out);
        r.push(4, b"4".to_vec(), t + HOLD, &mut out);
        assert!(out.is_empty());
        assert_eq!(r.counts(), Counts { lost: 2, late: 2, restarts: 0 });
        // The next gap waits its own time.
        r.push(6, b"6".to_vec(), t + HOLD * 2, &mut out);
        r.poll(t + HOLD * 2 + HOLD / 2, &mut out);
        assert!(out.is_empty());
        r.poll(t + HOLD * 3, &mut out);
        assert_eq!(frames(&mut out), ["-", "6"]);
    }

    #[test]
    fn duplicates_are_dropped() {
        let (t, mut out) = (Instant::now(), Vec::new());
        let mut r = Reorder::new(HOLD);
        r.push(0, b"0".to_vec(), t, &mut out);
        r.push(2, b"2".to_vec(), t, &mut out);
        r.push(2, b"X".to_vec(), t, &mut out);
        r.push(0, b"X".to_vec(), t, &mut out);
        r.push(1, b"1".to_vec(), t, &mut out);
        assert_eq!(frames(&mut out), ["0", "1", "2"]);
        assert_eq!(r.counts().late, 2);
    }

    #[test]
    fn a_jump_far_ahead_starts_again_without_a_flood_of_lost_frames() {
        let (t, mut out) = (Instant::now(), Vec::new());
        let mut r = Reorder::new(HOLD);
        r.push(0, b"0".to_vec(), t, &mut out);
        r.push(5, b"5".to_vec(), t, &mut out);
        r.push(1_000_000, b"a".to_vec(), t, &mut out);
        r.push(1_000_001, b"b".to_vec(), t, &mut out);
        assert_eq!(frames(&mut out), ["0", "a", "b"]);
        r.poll(t + HOLD * 10, &mut out);
        assert!(out.is_empty());
        r.push(5, b"5".to_vec(), t, &mut out);
        assert!(out.is_empty());
        assert_eq!(r.counts(), Counts { lost: 0, late: 1, restarts: 1 });
        // At most MAX_AHEAD frames wait, and at most MAX_AHEAD are given up at once.
        r.push(1_000_002 + MAX_AHEAD, b"z".to_vec(), t, &mut out);
        r.poll(t + HOLD, &mut out);
        assert_eq!(out.len() as u64, MAX_AHEAD + 1);
    }

    #[test]
    fn the_last_numbers_do_not_overflow() {
        let (t, mut out) = (Instant::now(), Vec::new());
        let mut r = Reorder::new(HOLD);
        r.push(u64::MAX - 1, b"a".to_vec(), t, &mut out);
        r.push(u64::MAX, b"b".to_vec(), t, &mut out);
        r.push(u64::MAX - 1, b"c".to_vec(), t, &mut out);
        r.poll(t + HOLD, &mut out);
        assert_eq!(frames(&mut out), ["a"]);
        assert_eq!(r.counts().late, 2);
    }
}
