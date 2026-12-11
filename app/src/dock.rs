//! The dock's behaviour: when it shows, where the focus is, what a key does.
//!
//! Pure model, no drawing and no I/O. A key gives back what the app should do ([`Do`]); the clock
//! comes in as an argument so every rule can be tested.

use std::time::{Duration, Instant};

use crate::control::Transport;
use crate::event::Key;

/// The dock hides itself this long after the last key.
const HIDE_AFTER: Duration = Duration::from_secs(6);
/// A burst of seek keys is sent once the keys have paused this long.
const SEEK_SETTLE: Duration = Duration::from_millis(600);
/// How long a sent seek target stays on the bar while the status catches up.
const SEEK_SHOWN: Duration = Duration::from_millis(1500);
/// One press on the seek bar moves this far.
const SEEK_STEP_MS: u64 = 10_000;
/// A seek never lands closer than this to the end.
const END_MARGIN_MS: u64 = 1_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Seek,
    Prev,
    Play,
    Next,
}

/// A control under the pointer; for the seek bar, how far along it the pointer is (0 to 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hit {
    pub focus: Focus,
    pub ratio: f32,
}

/// What the dock needs to know about playback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Playing {
    pub playing: bool,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
}

impl Playing {
    fn seekable(&self) -> bool {
        self.position_ms.is_some() && self.duration_ms.is_some()
    }
}

/// What a key or a tick asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Nothing,
    Transport(Transport),
    SeekTo(u64),
    /// Back with the dock closed: the app ends.
    Quit,
}

#[derive(Debug, Clone, Copy)]
struct Seek {
    target: u64,
    at: Instant,
    sent: bool,
}

pub struct Dock {
    visible: bool,
    focus: Focus,
    last_input: Instant,
    seek: Option<Seek>,
    pressed: Option<Focus>,
}

impl Dock {
    pub fn new() -> Self {
        Self {
            visible: false,
            focus: Focus::Play,
            last_input: Instant::now(),
            seek: None,
            pressed: None,
        }
    }

    pub fn visible(&self) -> bool {
        self.visible
    }

    pub fn focus(&self) -> Focus {
        self.focus
    }

    /// The control the button is held down on, for the press look.
    pub fn pressed(&self) -> Option<Focus> {
        self.pressed
    }

    /// A different track started: a seek aimed at the old one is void.
    pub fn new_track(&mut self) {
        self.seek = None;
    }

    /// Hides the dock at once, for a screen that has no track to control.
    pub fn close(&mut self) {
        self.visible = false;
        self.pressed = None;
        self.seek = None;
    }

    /// The position the bar shows while a seek is pending or just sent.
    pub fn seek_target(&self) -> Option<u64> {
        self.seek.map(|seek| seek.target)
    }

    pub fn key(&mut self, key: Key, playing: &Playing, now: Instant) -> Do {
        let dpad = matches!(
            key,
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Ok | Key::Back
        );
        if !dpad {
            return Do::Nothing;
        }
        if !self.visible {
            if key == Key::Back {
                return Do::Quit;
            }
            self.visible = true;
            self.focus = Focus::Play;
            self.last_input = now;
            return Do::Nothing;
        }
        self.last_input = now;
        if self.focus == Focus::Seek && !playing.seekable() {
            // The track lost its length under the focus: go on from the play button.
            self.focus = Focus::Play;
        }
        match key {
            Key::Back => {
                self.visible = false;
                self.pressed = None;
                Do::Nothing
            }
            Key::Up => {
                if playing.seekable() {
                    self.focus = Focus::Seek;
                }
                Do::Nothing
            }
            Key::Down => {
                if self.focus == Focus::Seek {
                    self.focus = Focus::Play;
                }
                Do::Nothing
            }
            Key::Left | Key::Right if self.focus == Focus::Seek => {
                self.step(key == Key::Right, playing, now);
                Do::Nothing
            }
            Key::Left => {
                self.focus = match self.focus {
                    Focus::Next => Focus::Play,
                    _ => Focus::Prev,
                };
                Do::Nothing
            }
            Key::Right => {
                self.focus = match self.focus {
                    Focus::Prev => Focus::Play,
                    _ => Focus::Next,
                };
                Do::Nothing
            }
            Key::Ok => self.press(playing, now),
            _ => Do::Nothing,
        }
    }

    /// What OK does on the focused control.
    fn press(&mut self, playing: &Playing, now: Instant) -> Do {
        match self.focus {
            Focus::Seek => self.send_now(now),
            Focus::Prev => Do::Transport(Transport::Prev),
            Focus::Next => Do::Transport(Transport::Next),
            Focus::Play if playing.playing => Do::Transport(Transport::Pause),
            Focus::Play => Do::Transport(Transport::Play),
        }
    }

    /// The pointer moved: it shows the dock and focuses the control under it, if any.
    pub fn pointer_moved(&mut self, hit: Option<Hit>, playing: &Playing, now: Instant) {
        self.last_input = now;
        if !self.visible {
            self.visible = true;
            self.focus = Focus::Play;
        }
        if let Some(hit) = hit {
            if hit.focus != Focus::Seek || playing.seekable() {
                self.focus = hit.focus;
            }
        }
    }

    /// The button went down: on a hidden dock it only shows it; on a visible one it remembers the
    /// control under the pointer (the press look) and focuses it.
    pub fn pointer_pressed(&mut self, hit: Option<Hit>, playing: &Playing, now: Instant) {
        self.pressed = None;
        if !self.visible {
            self.pointer_moved(hit, playing, now);
            return;
        }
        self.last_input = now;
        if let Some(hit) = hit.filter(|hit| hit.focus != Focus::Seek || playing.seekable()) {
            self.focus = hit.focus;
            self.pressed = Some(hit.focus);
        }
    }

    /// The button went up: over the control it went down on, that control acts (on the seek bar
    /// it jumps to that point); anywhere else nothing happens.
    pub fn pointer_released(&mut self, hit: Option<Hit>, playing: &Playing, now: Instant) -> Do {
        let pressed = self.pressed.take();
        self.last_input = now;
        let Some(hit) = hit.filter(|hit| self.visible && Some(hit.focus) == pressed) else {
            return Do::Nothing;
        };
        if hit.focus != Focus::Seek {
            self.focus = hit.focus;
            return self.press(playing, now);
        }
        let Some(duration) = playing.duration_ms.filter(|_| playing.seekable()) else {
            return Do::Nothing;
        };
        self.focus = Focus::Seek;
        let target = ((duration as f64) * f64::from(hit.ratio.clamp(0.0, 1.0))) as u64;
        let target = target.min(duration.saturating_sub(END_MARGIN_MS));
        self.seek = Some(Seek {
            target,
            at: now,
            sent: true,
        });
        Do::SeekTo(target)
    }

    /// Time passing: sends a settled seek, forgets a shown one, hides an idle dock.
    pub fn tick(&mut self, now: Instant) -> Do {
        let mut action = Do::Nothing;
        if let Some(seek) = &mut self.seek {
            let waited = now.saturating_duration_since(seek.at);
            if !seek.sent && waited >= SEEK_SETTLE {
                seek.sent = true;
                seek.at = now;
                action = Do::SeekTo(seek.target);
            } else if seek.sent && waited >= SEEK_SHOWN {
                self.seek = None;
            }
        }
        let pending = self.seek.is_some_and(|seek| !seek.sent);
        if self.visible && !pending && now.saturating_duration_since(self.last_input) > HIDE_AFTER {
            self.visible = false;
            self.pressed = None;
        }
        action
    }

    fn step(&mut self, forward: bool, playing: &Playing, now: Instant) {
        let (Some(position), Some(duration)) = (playing.position_ms, playing.duration_ms) else {
            return;
        };
        let base = self.seek.map_or(position, |seek| seek.target);
        let target = if forward {
            base.saturating_add(SEEK_STEP_MS)
        } else {
            base.saturating_sub(SEEK_STEP_MS)
        };
        let target = target.min(duration.saturating_sub(END_MARGIN_MS));
        self.seek = Some(Seek {
            target,
            at: now,
            sent: false,
        });
    }

    fn send_now(&mut self, now: Instant) -> Do {
        match &mut self.seek {
            Some(seek) if !seek.sent => {
                seek.sent = true;
                seek.at = now;
                Do::SeekTo(seek.target)
            }
            _ => Do::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn ms(base: Instant, n: u64) -> Instant {
        base + Duration::from_millis(n)
    }

    fn playing() -> Playing {
        Playing {
            playing: true,
            position_ms: Some(60_000),
            duration_ms: Some(200_000),
        }
    }

    fn open(dock: &mut Dock, now: Instant) {
        assert_eq!(dock.key(Key::Down, &playing(), now), Do::Nothing);
        assert!(dock.visible());
    }

    #[test]
    fn a_dpad_key_raises_the_dock_with_the_focus_on_play() {
        for key in [Key::Left, Key::Right, Key::Up, Key::Down, Key::Ok] {
            let (mut dock, now) = (Dock::new(), Instant::now());
            assert!(!dock.visible());
            assert_eq!(dock.key(key, &playing(), now), Do::Nothing, "{key:?}");
            assert!(dock.visible() && dock.focus() == Focus::Play);
        }
    }

    #[test]
    fn close_hides_the_dock_and_forgets_a_pending_seek() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        dock.key(Key::Right, &playing(), now);
        dock.close();
        assert!(!dock.visible() && dock.seek_target().is_none());
        assert_eq!(dock.tick(ms(now, 5_000)), Do::Nothing);
    }

    /// Button down and up on the same point.
    fn click(dock: &mut Dock, hit: Option<Hit>, playing: &Playing, now: Instant) -> Do {
        dock.pointer_pressed(hit, playing, now);
        dock.pointer_released(hit, playing, now)
    }

    fn over(focus: Focus) -> Option<Hit> {
        Some(Hit { focus, ratio: 0.5 })
    }

    #[test]
    fn moving_the_pointer_shows_the_dock_and_focuses_what_is_under_it() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.pointer_moved(None, &playing(), now);
        assert!(dock.visible());
        assert_eq!(dock.focus(), Focus::Play);
        dock.pointer_moved(over(Focus::Next), &playing(), now);
        assert_eq!(dock.focus(), Focus::Next);
        dock.pointer_moved(over(Focus::Seek), &playing(), now);
        assert_eq!(dock.focus(), Focus::Seek);
    }

    #[test]
    fn a_pointer_over_nothing_keeps_the_focus_the_remote_set() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Left, &playing(), now);
        dock.pointer_moved(None, &playing(), ms(now, 10));
        assert_eq!(dock.focus(), Focus::Prev);
    }

    #[test]
    fn the_seek_bar_is_not_focused_by_the_pointer_without_a_length() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        let nothing = Playing {
            playing: false,
            position_ms: None,
            duration_ms: None,
        };
        dock.pointer_moved(over(Focus::Seek), &nothing, now);
        assert_eq!(dock.focus(), Focus::Play);
        assert_eq!(
            click(&mut dock, over(Focus::Seek), &nothing, ms(now, 5)),
            Do::Nothing
        );
    }

    #[test]
    fn a_click_on_a_hidden_dock_only_shows_it() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        assert_eq!(
            click(&mut dock, over(Focus::Next), &playing(), now),
            Do::Nothing
        );
        assert!(dock.visible());
    }

    #[test]
    fn a_click_presses_the_button_under_the_pointer() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        assert_eq!(
            click(&mut dock, over(Focus::Play), &playing(), now),
            Do::Transport(Transport::Pause)
        );
        assert_eq!(
            click(&mut dock, over(Focus::Prev), &playing(), now),
            Do::Transport(Transport::Prev)
        );
        assert_eq!(dock.focus(), Focus::Prev);
        assert_eq!(
            click(&mut dock, over(Focus::Next), &playing(), now),
            Do::Transport(Transport::Next)
        );
    }

    #[test]
    fn a_click_on_the_seek_bar_seeks_to_that_point_and_clamps_at_the_ends() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        let at = |ratio| {
            Some(Hit {
                focus: Focus::Seek,
                ratio,
            })
        };
        assert_eq!(
            click(&mut dock, at(0.5), &playing(), now),
            Do::SeekTo(100_000)
        );
        assert_eq!(
            dock.seek_target(),
            Some(100_000),
            "shown while the status catches up"
        );
        assert_eq!(
            click(&mut dock, at(1.0), &playing(), now),
            Do::SeekTo(199_000)
        );
        assert_eq!(click(&mut dock, at(0.0), &playing(), now), Do::SeekTo(0));
        dock.tick(ms(now, 1_600));
        assert_eq!(dock.seek_target(), None);
    }

    #[test]
    fn a_press_shows_the_press_look_and_acts_only_on_release_over_the_same_control() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.pointer_pressed(over(Focus::Next), &playing(), now);
        assert_eq!(dock.pressed(), Some(Focus::Next));
        assert_eq!(dock.focus(), Focus::Next);
        assert_eq!(
            dock.pointer_released(over(Focus::Next), &playing(), now),
            Do::Transport(Transport::Next)
        );
        assert_eq!(dock.pressed(), None);
        dock.pointer_pressed(over(Focus::Next), &playing(), now);
        assert_eq!(
            dock.pointer_released(over(Focus::Prev), &playing(), now),
            Do::Nothing,
            "released elsewhere"
        );
        assert_eq!(dock.pressed(), None);
        assert_eq!(
            dock.pointer_released(over(Focus::Prev), &playing(), now),
            Do::Nothing,
            "a release without a press"
        );
    }

    #[test]
    fn a_press_on_the_seek_bar_of_a_stream_without_a_length_is_ignored() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        let live = Playing {
            duration_ms: None,
            ..playing()
        };
        dock.pointer_pressed(over(Focus::Seek), &live, now);
        assert_eq!(dock.pressed(), None);
        assert_eq!(dock.focus(), Focus::Play);
        dock.pointer_pressed(over(Focus::Next), &live, now);
        assert_eq!(
            dock.pressed(),
            Some(Focus::Next),
            "the other buttons still work"
        );
    }

    #[test]
    fn hiding_the_dock_forgets_a_held_button() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.pointer_pressed(over(Focus::Next), &playing(), now);
        dock.close();
        assert_eq!(dock.pressed(), None);
        assert_eq!(
            dock.pointer_released(over(Focus::Next), &playing(), now),
            Do::Nothing
        );
        open(&mut dock, now);
        dock.pointer_pressed(over(Focus::Next), &playing(), now);
        dock.key(Key::Back, &playing(), now);
        assert_eq!(dock.pressed(), None);
        open(&mut dock, now);
        dock.pointer_pressed(over(Focus::Next), &playing(), now);
        dock.tick(ms(now, 11_000));
        assert!(!dock.visible());
        assert_eq!(dock.pressed(), None);
    }

    #[test]
    fn a_click_on_nothing_does_nothing_and_keeps_the_dock_open() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        assert_eq!(click(&mut dock, None, &playing(), now), Do::Nothing);
        assert!(dock.visible());
    }

    #[test]
    fn pointer_activity_restarts_the_hide_timer() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.pointer_moved(None, &playing(), ms(now, 5_000));
        dock.tick(ms(now, 10_000));
        assert!(dock.visible());
        dock.tick(ms(now, 11_100));
        assert!(!dock.visible());
    }

    #[test]
    fn media_keys_do_not_open_the_dock() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        for key in [Key::Play, Key::Pause, Key::Next, Key::Prev] {
            assert_eq!(dock.key(key, &playing(), now), Do::Nothing);
        }
        assert!(!dock.visible());
    }

    #[test]
    fn back_closes_the_dock_first_and_quits_only_when_it_is_closed() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        assert_eq!(dock.key(Key::Back, &playing(), now), Do::Nothing);
        assert!(!dock.visible());
        assert_eq!(dock.key(Key::Back, &playing(), now), Do::Quit);
    }

    #[test]
    fn left_and_right_move_between_the_buttons_and_stop_at_the_ends() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Left, &playing(), now);
        assert_eq!(dock.focus(), Focus::Prev);
        dock.key(Key::Left, &playing(), now);
        assert_eq!(dock.focus(), Focus::Prev);
        dock.key(Key::Right, &playing(), now);
        dock.key(Key::Right, &playing(), now);
        assert_eq!(dock.focus(), Focus::Next);
        dock.key(Key::Right, &playing(), now);
        assert_eq!(dock.focus(), Focus::Next);
    }

    #[test]
    fn up_reaches_the_seek_bar_and_down_leaves_it() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        assert_eq!(dock.focus(), Focus::Seek);
        dock.key(Key::Down, &playing(), now);
        assert_eq!(dock.focus(), Focus::Play);
    }

    #[test]
    fn ok_acts_on_the_focused_button() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        assert_eq!(
            dock.key(Key::Ok, &playing(), now),
            Do::Transport(Transport::Pause)
        );
        let paused = Playing {
            playing: false,
            ..playing()
        };
        assert_eq!(
            dock.key(Key::Ok, &paused, now),
            Do::Transport(Transport::Play)
        );
        dock.key(Key::Left, &playing(), now);
        assert_eq!(
            dock.key(Key::Ok, &playing(), now),
            Do::Transport(Transport::Prev)
        );
        dock.key(Key::Right, &playing(), now);
        dock.key(Key::Right, &playing(), now);
        assert_eq!(
            dock.key(Key::Ok, &playing(), now),
            Do::Transport(Transport::Next)
        );
    }

    #[test]
    fn the_dock_hides_after_six_seconds_and_any_key_restarts_the_timer() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Left, &playing(), ms(now, 4_000));
        assert_eq!(dock.tick(ms(now, 9_999)), Do::Nothing);
        assert!(dock.visible());
        dock.tick(ms(now, 10_001));
        assert!(!dock.visible());
    }

    #[test]
    fn a_seek_burst_sends_one_command_with_the_last_target() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        dock.key(Key::Right, &playing(), ms(now, 100));
        dock.key(Key::Right, &playing(), ms(now, 300));
        dock.key(Key::Left, &playing(), ms(now, 500));
        assert_eq!(dock.seek_target(), Some(70_000));
        assert_eq!(dock.tick(ms(now, 1_000)), Do::Nothing, "600 ms not yet");
        assert_eq!(dock.tick(ms(now, 1_100)), Do::SeekTo(70_000));
        assert_eq!(dock.tick(ms(now, 1_200)), Do::Nothing, "sent once");
        assert_eq!(
            dock.seek_target(),
            Some(70_000),
            "shown until the status catches up"
        );
        dock.tick(ms(now, 2_700));
        assert_eq!(dock.seek_target(), None);
    }

    #[test]
    fn a_pending_seek_keeps_the_dock_open() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        dock.key(Key::Right, &playing(), ms(now, 5_900));
        dock.tick(ms(now, 6_100));
        assert!(dock.visible());
    }

    #[test]
    fn ok_on_the_seek_bar_sends_the_pending_target_at_once() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        dock.key(Key::Right, &playing(), now);
        assert_eq!(
            dock.key(Key::Ok, &playing(), ms(now, 50)),
            Do::SeekTo(70_000)
        );
        assert_eq!(dock.key(Key::Ok, &playing(), ms(now, 60)), Do::Nothing);
    }

    #[test]
    fn a_seek_is_clamped_to_the_track() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        let near_end = Playing {
            position_ms: Some(195_000),
            ..playing()
        };
        open(&mut dock, now);
        dock.key(Key::Up, &near_end, now);
        dock.key(Key::Right, &near_end, now);
        dock.key(Key::Right, &near_end, now);
        assert_eq!(dock.seek_target(), Some(199_000));
        let near_start = Playing {
            position_ms: Some(4_000),
            ..playing()
        };
        let mut dock = Dock::new();
        open(&mut dock, now);
        dock.key(Key::Up, &near_start, now);
        dock.key(Key::Left, &near_start, now);
        assert_eq!(dock.seek_target(), Some(0));
    }

    #[test]
    fn without_a_track_the_seek_bar_is_out_of_reach() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        let nothing = Playing {
            playing: false,
            position_ms: None,
            duration_ms: None,
        };
        dock.key(Key::Down, &nothing, now);
        dock.key(Key::Up, &nothing, now);
        assert_eq!(dock.focus(), Focus::Play);
        assert_eq!(dock.seek_target(), None);
    }

    #[test]
    fn back_still_closes_the_dock_when_the_track_vanished_under_the_seek_focus() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        let nothing = Playing {
            playing: false,
            position_ms: None,
            duration_ms: None,
        };
        dock.key(Key::Back, &nothing, ms(now, 10));
        assert!(!dock.visible());
    }

    #[test]
    fn a_new_track_forgets_a_pending_seek() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        dock.key(Key::Right, &playing(), now);
        dock.new_track();
        assert_eq!(dock.seek_target(), None);
        assert_eq!(dock.tick(ms(now, 1_000)), Do::Nothing, "nothing is sent");
    }

    #[test]
    fn a_track_that_vanishes_moves_the_focus_off_the_seek_bar() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        let nothing = Playing {
            playing: false,
            position_ms: None,
            duration_ms: None,
        };
        dock.key(Key::Up, &nothing, ms(now, 10));
        assert_eq!(dock.focus(), Focus::Play);
    }
}
