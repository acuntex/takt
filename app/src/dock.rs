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

/// The second row, left to right.
const ROW: [Focus; 4] = [Focus::Prev, Focus::Play, Focus::Next, Focus::Settings];

/// The order counts: `dock_draw` keeps one focus tween per control, indexed by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Focus {
    Seek,
    Prev,
    Play,
    Next,
    /// The Settings pill, right of Next on the second row.
    Settings,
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
    /// A track is playing or paused: the transport controls and the bar work. Otherwise they are
    /// inert and only the Settings pill can take the focus.
    pub active: bool,
    pub playing: bool,
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
}

impl Playing {
    /// Whether the track can be sought: it plays or pauses, with a place and a length.
    pub fn seekable(&self) -> bool {
        self.active && self.position_ms.is_some() && self.duration_ms.is_some_and(|d| d > 0)
    }
}

/// What a key or a tick asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Do {
    Nothing,
    Transport(Transport),
    SeekTo(u64),
    /// OK on the Settings pill.
    OpenSettings,
    /// Back with the dock closed: the app ends.
    Quit,
}

#[derive(Debug, Clone, Copy)]
struct Seek {
    target: u64,
    at: Instant,
    sent: bool,
}

/// A transport command sent and not yet seen in the daemon's status.
#[derive(Debug, Clone, Copy)]
struct Pending {
    focus: Focus,
    /// For Play and Pause: the state the status will show.
    want: Option<bool>,
    since: Instant,
}

/// How long a sent command is shown as pending before the status is believed again.
const PENDING_MS: u64 = 6_000;

pub struct Dock {
    visible: bool,
    pending: Option<Pending>,
    focus: Focus,
    last_input: Instant,
    seek: Option<Seek>,
    pressed: Option<Focus>,
    /// The control on the second row the focus came from, for Down from the seek bar.
    row: Focus,
    /// The last command sent and when, for the disc on the cover.
    last_sent: Option<(Transport, Instant)>,
}

impl Dock {
    pub fn new() -> Self {
        Self {
            visible: false,
            pending: None,
            focus: Focus::Play,
            last_input: Instant::now(),
            seek: None,
            pressed: None,
            row: Focus::Play,
            last_sent: None,
        }
    }

    /// Whether a control can take the focus or a click now.
    fn reachable(focus: Focus, playing: &Playing) -> bool {
        match focus {
            Focus::Settings => true,
            Focus::Seek => playing.seekable(),
            _ => playing.active,
        }
    }

    /// The control a raised dock starts on: Play, or the pill when nothing can be played.
    fn home(playing: &Playing) -> Focus {
        if playing.active {
            Focus::Play
        } else {
            Focus::Settings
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
        self.pending = self.pending.filter(|p| p.want.is_some());
    }

    /// A transport command was just sent: the dock shows it at once, the control pulses, and for
    /// Play and Pause the new state shows before the daemon has confirmed it.
    pub fn sent(&mut self, transport: Transport, now: Instant) {
        let (focus, want) = match transport {
            Transport::Play => (Focus::Play, Some(true)),
            Transport::Pause => (Focus::Play, Some(false)),
            Transport::Next => (Focus::Next, None),
            Transport::Prev => (Focus::Prev, None),
        };
        // A repeat of the same command keeps its ring going, and a command without a state of its
        // own (Next) leaves a pending Play or Pause standing.
        let same = self
            .pending
            .is_some_and(|p| p.focus == focus && p.want == want);
        let want = want.or(self.pending.and_then(|p| p.want));
        if !same {
            self.pending = Some(Pending {
                focus,
                want,
                since: now,
            });
        }
        // The focus stays where it is; open controls wait their time anew.
        self.last_input = now;
        self.last_sent = Some((transport, now));
    }

    /// The last command sent and when.
    pub fn last_sent(&self) -> Option<(Transport, Instant)> {
        self.last_sent
    }

    /// The control a command is pending on, and since when.
    #[cfg(test)]
    pub fn pending(&self) -> Option<(Focus, Instant)> {
        self.pending.map(|p| (p.focus, p.since))
    }

    /// Whether the player counts as playing: the status, unless a sent Play or Pause is still
    /// waiting for it. Called every frame; it settles the pending command.
    pub fn settle(&mut self, playing: bool, now: Instant) -> bool {
        let Some(pending) = self.pending else {
            return playing;
        };
        let late = now.saturating_duration_since(pending.since).as_millis() as u64 >= PENDING_MS;
        match pending.want {
            Some(want) if want != playing && !late => want,
            Some(_) => {
                self.pending = None;
                playing
            }
            None => {
                if late {
                    self.pending = None;
                }
                playing
            }
        }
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

    /// Raises the dock with the focus on the Settings pill: Settings was just closed.
    pub fn show_settings(&mut self, now: Instant) {
        self.visible = true;
        self.focus = Focus::Settings;
        self.pressed = None;
        self.last_input = now;
    }

    /// Keeps the focus on something that can take it: called every frame, so a control that goes
    /// inert under the focus (the track stops) is left at once and an OK never lands on it.
    pub fn sync(&mut self, playing: &Playing) {
        if !self.visible {
            return;
        }
        if self.focus == Focus::Seek && !playing.seekable() {
            self.focus = Self::home(playing);
        }
        if !playing.active {
            self.focus = Focus::Settings;
            self.pressed = self.pressed.filter(|focus| *focus == Focus::Settings);
        }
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
            self.focus = Self::home(playing);
            self.last_input = now;
            return Do::Nothing;
        }
        self.last_input = now;
        if self.focus == Focus::Seek && !playing.seekable() {
            // The track lost its length under the focus: go on from the second row.
            self.focus = Self::home(playing);
        }
        if !playing.active && self.focus != Focus::Settings {
            // The transport went inert under the focus: the pill is the only target left.
            self.focus = Focus::Settings;
        }
        match key {
            Key::Back => {
                self.visible = false;
                self.pressed = None;
                Do::Nothing
            }
            Key::Up => {
                if playing.seekable() && self.focus != Focus::Seek {
                    self.row = self.focus;
                    self.focus = Focus::Seek;
                }
                Do::Nothing
            }
            Key::Down => {
                if self.focus == Focus::Seek {
                    self.focus = if playing.active {
                        self.row
                    } else {
                        Focus::Settings
                    };
                }
                Do::Nothing
            }
            Key::Left | Key::Right if self.focus == Focus::Seek => {
                self.step(key == Key::Right, playing, now);
                Do::Nothing
            }
            Key::Left | Key::Right if playing.active => {
                let at = ROW.iter().position(|f| *f == self.focus).unwrap_or(1);
                let to = if key == Key::Right {
                    (at + 1).min(ROW.len() - 1)
                } else {
                    at.saturating_sub(1)
                };
                self.focus = ROW[to];
                Do::Nothing
            }
            Key::Ok => self.press(playing, now),
            _ => Do::Nothing,
        }
    }

    /// What OK does on the focused control.
    fn press(&mut self, playing: &Playing, now: Instant) -> Do {
        match self.focus {
            Focus::Settings => Do::OpenSettings,
            _ if !playing.active => Do::Nothing,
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
            self.focus = Self::home(playing);
        }
        if let Some(hit) = hit.filter(|hit| Self::reachable(hit.focus, playing)) {
            self.focus = hit.focus;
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
        if let Some(hit) = hit.filter(|hit| Self::reachable(hit.focus, playing)) {
            self.focus = hit.focus;
            self.pressed = Some(hit.focus);
        }
    }

    /// The button went up: over the control it went down on, that control acts (on the seek bar
    /// it jumps to that point); anywhere else nothing happens.
    pub fn pointer_released(&mut self, hit: Option<Hit>, playing: &Playing, now: Instant) -> Do {
        let pressed = self.pressed.take();
        self.last_input = now;
        let Some(hit) = hit.filter(|hit| {
            self.visible && Some(hit.focus) == pressed && Self::reachable(hit.focus, playing)
        }) else {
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
        let pending = self.seek.is_some_and(|seek| !seek.sent) || self.pending.is_some();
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
            active: true,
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
    fn a_track_of_no_length_cannot_be_sought() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        let none = Playing {
            duration_ms: Some(0),
            ..playing()
        };
        dock.key(Key::Down, &none, now);
        dock.key(Key::Up, &none, now);
        assert_eq!(dock.focus(), Focus::Play, "Up has nowhere to go");
        assert!(!none.seekable());
    }

    #[test]
    fn a_sent_command_is_remembered_with_its_time() {
        let (mut dock, t0) = (Dock::new(), Instant::now());
        assert_eq!(dock.last_sent(), None);
        dock.sent(Transport::Play, t0);
        dock.sent(Transport::Next, ms(t0, 300));
        assert_eq!(dock.last_sent(), Some((Transport::Next, ms(t0, 300))));
        assert!(!dock.visible(), "sending raises nothing");
    }

    #[test]
    fn a_new_track_keeps_the_last_sent() {
        let (mut dock, t0) = (Dock::new(), Instant::now());
        dock.sent(Transport::Prev, t0);
        dock.new_track();
        assert_eq!(dock.last_sent(), Some((Transport::Prev, t0)));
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

    #[test]
    fn a_seek_waiting_to_settle_keeps_the_dock_up_however_old_the_last_input() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        // A step armed long after the last input: the dock would be idle, but the seek has not been
        // sent yet, so it stays; once sent and shown, it goes.
        let later = ms(now, 7_000);
        dock.step(true, &playing(), later);
        assert_eq!(dock.tick(ms(later, 10)), Do::Nothing);
        assert!(dock.visible(), "an unsent seek keeps the dock up");
        assert!(matches!(dock.tick(ms(later, 700)), Do::SeekTo(_)));
        assert!(!dock.visible(), "sent, and the last input is old: it hides");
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
    fn a_sent_pause_shows_at_once_and_pulses_until_the_status_follows() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.sent(Transport::Pause, now);
        open(&mut dock, now);
        assert!(dock.visible());
        assert_eq!(dock.pending().map(|p| p.0), Some(Focus::Play));
        // The status still says playing: the screen shows paused already.
        assert!(!dock.settle(true, ms(now, 300)));
        assert!(!dock.settle(true, ms(now, 2_000)));
        // The status caught up: pending is gone and the status rules again.
        assert!(!dock.settle(false, ms(now, 2_500)));
        assert!(dock.pending().is_none());
        assert!(dock.settle(true, ms(now, 2_600)));
    }

    #[test]
    fn a_command_the_status_never_confirms_is_believed_away_after_a_while() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.sent(Transport::Play, now);
        assert!(dock.settle(false, ms(now, 5_000)));
        assert!(
            !dock.settle(false, ms(now, 6_000)),
            "the status rules again"
        );
        assert!(dock.pending().is_none());
    }

    #[test]
    fn next_pulses_until_the_track_changes_and_changes_no_state() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.sent(Transport::Next, now);
        assert_eq!(dock.pending().map(|p| p.0), Some(Focus::Next));
        assert!(
            dock.settle(true, ms(now, 1_000)),
            "the state is the status's"
        );
        dock.new_track();
        assert!(dock.pending().is_none());
    }

    #[test]
    fn a_repeat_keeps_the_ring_and_next_keeps_a_pending_play() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.sent(Transport::Play, now);
        dock.sent(Transport::Play, ms(now, 400));
        assert_eq!(dock.pending().map(|p| p.1), Some(now), "the ring runs on");
        dock.sent(Transport::Next, ms(now, 800));
        assert!(dock.settle(false, ms(now, 900)), "the Play is still wanted");
    }

    #[test]
    fn a_different_command_replaces_the_pending_one_whatever_they_share() {
        // Next then Prev share "no state wanted" but not the control.
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.sent(Transport::Next, now);
        dock.sent(Transport::Prev, ms(now, 400));
        assert_eq!(
            dock.pending(),
            Some((Focus::Prev, ms(now, 400))),
            "the ring moves to Prev and starts again"
        );
        // Play then Pause share the control but not the state wanted.
        let mut dock = Dock::new();
        dock.sent(Transport::Play, now);
        dock.sent(Transport::Pause, ms(now, 400));
        assert_eq!(dock.pending().map(|p| p.1), Some(ms(now, 400)));
        assert!(!dock.settle(true, ms(now, 500)), "Pause is what is wanted");
    }

    #[test]
    fn the_dock_stays_up_while_a_command_is_pending() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.sent(Transport::Play, now);
        open(&mut dock, now);
        assert_eq!(dock.tick(ms(now, 6_500)), Do::Nothing);
        assert!(dock.visible(), "past the idle time, still pending");
        dock.settle(true, ms(now, 6_600));
        assert_eq!(dock.tick(ms(now, 13_000)), Do::Nothing);
        assert!(!dock.visible(), "settled, then idle: it hides");
    }

    #[test]
    fn clicks_that_miss_every_control_never_lock_the_remote_out() {
        // The pointer wakes the dock; a click lands on nothing: the d-pad and Back still work.
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.pointer_moved(None, &playing(), now);
        assert_eq!(click(&mut dock, None, &playing(), ms(now, 10)), Do::Nothing);
        assert!(dock.visible());
        assert_eq!(dock.key(Key::Right, &playing(), ms(now, 20)), Do::Nothing);
        assert_eq!(dock.focus(), Focus::Next);
        assert_eq!(
            dock.key(Key::Ok, &playing(), ms(now, 30)),
            Do::Transport(Transport::Next)
        );
        assert_eq!(dock.key(Key::Back, &playing(), ms(now, 40)), Do::Nothing);
        assert!(!dock.visible(), "Back closes the dock");
        assert_eq!(dock.key(Key::Back, &playing(), ms(now, 50)), Do::Quit);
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
            active: true,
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
        assert_eq!(dock.focus(), Focus::Settings, "the pill is right of Next");
        dock.key(Key::Right, &playing(), now);
        assert_eq!(dock.focus(), Focus::Settings);
    }

    #[test]
    fn down_from_the_bar_returns_to_the_control_the_focus_came_from() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Right, &playing(), now);
        dock.key(Key::Right, &playing(), now);
        assert_eq!(dock.focus(), Focus::Settings);
        dock.key(Key::Up, &playing(), now);
        assert_eq!(dock.focus(), Focus::Seek);
        dock.key(Key::Down, &playing(), now);
        assert_eq!(dock.focus(), Focus::Settings);
    }

    #[test]
    fn ok_on_the_pill_opens_settings_and_a_click_on_it_too() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Right, &playing(), now);
        dock.key(Key::Right, &playing(), now);
        assert_eq!(dock.key(Key::Ok, &playing(), now), Do::OpenSettings);
        let mut dock = Dock::new();
        dock.pointer_moved(over(Focus::Play), &playing(), now);
        assert_eq!(
            click(&mut dock, over(Focus::Settings), &playing(), now),
            Do::OpenSettings
        );
    }

    fn inert() -> Playing {
        Playing {
            active: false,
            playing: false,
            position_ms: None,
            duration_ms: None,
        }
    }

    #[test]
    fn without_playback_the_dock_opens_on_the_pill_and_the_arrows_keep_it_there() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        assert_eq!(dock.key(Key::Down, &inert(), now), Do::Nothing);
        assert!(dock.visible());
        assert_eq!(dock.focus(), Focus::Settings);
        for key in [Key::Left, Key::Right, Key::Up, Key::Down] {
            dock.key(key, &inert(), now);
            assert_eq!(dock.focus(), Focus::Settings, "{key:?}");
        }
        assert_eq!(dock.key(Key::Ok, &inert(), now), Do::OpenSettings);
    }

    #[test]
    fn inert_transport_controls_ignore_the_pointer() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.pointer_moved(over(Focus::Play), &inert(), now);
        assert_eq!(dock.focus(), Focus::Settings);
        dock.pointer_pressed(over(Focus::Play), &inert(), now);
        assert_eq!(dock.pressed(), None);
        assert_eq!(
            dock.pointer_released(over(Focus::Play), &inert(), now),
            Do::Nothing
        );
    }

    #[test]
    fn closing_settings_raises_the_dock_on_the_pill() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        assert!(!dock.visible());
        dock.show_settings(now);
        assert!(dock.visible());
        assert_eq!(dock.focus(), Focus::Settings);
        dock.pointer_pressed(over(Focus::Settings), &playing(), now);
        dock.show_settings(ms(now, 6_000));
        assert_eq!(dock.pressed(), None, "a held press is forgotten");
        dock.tick(ms(now, 12_000));
        assert!(dock.visible(), "the hide timer restarted at the call");
    }

    #[test]
    fn the_pill_takes_a_press_even_when_the_transport_is_inert() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.pointer_pressed(over(Focus::Settings), &inert(), now);
        assert_eq!(dock.pressed(), Some(Focus::Settings));
        assert_eq!(
            dock.pointer_released(over(Focus::Settings), &inert(), now),
            Do::OpenSettings
        );
    }

    #[test]
    fn sync_only_leaves_the_seek_bar_when_it_lost_its_length() {
        let live = Playing {
            duration_ms: None,
            ..playing()
        };
        for (focus, playing, expect) in [
            (Focus::Seek, live, Focus::Play),
            (Focus::Seek, self::playing(), Focus::Seek),
            (Focus::Next, live, Focus::Next),
        ] {
            let (mut dock, now) = (Dock::new(), Instant::now());
            open(&mut dock, now);
            dock.focus = focus;
            dock.sync(&playing);
            assert_eq!(dock.focus(), expect, "{focus:?}");
        }
    }

    #[test]
    fn sync_keeps_only_a_held_pill_when_the_transport_goes_inert() {
        for (held, kept) in [
            (Focus::Next, None),
            (Focus::Settings, Some(Focus::Settings)),
        ] {
            let (mut dock, now) = (Dock::new(), Instant::now());
            open(&mut dock, now);
            dock.pressed = Some(held);
            dock.sync(&inert());
            assert_eq!(dock.pressed(), kept, "{held:?}");
        }
    }

    #[test]
    fn a_key_leaves_the_seek_bar_only_when_it_lost_its_length() {
        let live = Playing {
            duration_ms: None,
            ..playing()
        };
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.focus = Focus::Next;
        assert_eq!(
            dock.key(Key::Ok, &live, now),
            Do::Transport(Transport::Next),
            "a stream without a length still skips"
        );
        dock.focus = Focus::Seek;
        dock.key(Key::Left, &live, now);
        assert_ne!(dock.focus(), Focus::Seek, "the bar is gone under the focus");
    }

    #[test]
    fn pressing_a_transport_control_that_went_inert_does_nothing() {
        for focus in [Focus::Prev, Focus::Play, Focus::Next, Focus::Seek] {
            let (mut dock, now) = (Dock::new(), Instant::now());
            dock.focus = focus;
            assert_eq!(dock.press(&inert(), now), Do::Nothing, "{focus:?}");
        }
    }

    #[test]
    fn sync_moves_the_focus_off_a_control_that_went_inert_before_any_key() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        assert_eq!(dock.focus(), Focus::Play);
        dock.sync(&inert());
        assert_eq!(dock.focus(), Focus::Settings);
        // An OK now is on the pill, which says so, not a surprise on a dimmed Play.
        assert_eq!(dock.key(Key::Ok, &inert(), now), Do::OpenSettings);
    }

    #[test]
    fn sync_leaves_an_active_dock_and_a_hidden_dock_alone() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        dock.sync(&inert());
        assert!(!dock.visible());
        open(&mut dock, now);
        dock.sync(&playing());
        assert_eq!(dock.focus(), Focus::Play);
    }

    #[test]
    fn a_transport_that_goes_inert_moves_the_focus_to_the_pill() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Left, &inert(), ms(now, 10));
        assert_eq!(dock.focus(), Focus::Settings);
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
            active: true,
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
            active: false,
            playing: false,
            position_ms: None,
            duration_ms: None,
        };
        dock.key(Key::Down, &nothing, now);
        dock.key(Key::Up, &nothing, now);
        assert_eq!(dock.focus(), Focus::Settings);
        assert_eq!(dock.seek_target(), None);
    }

    #[test]
    fn back_still_closes_the_dock_when_the_track_vanished_under_the_seek_focus() {
        let (mut dock, now) = (Dock::new(), Instant::now());
        open(&mut dock, now);
        dock.key(Key::Up, &playing(), now);
        let nothing = Playing {
            active: false,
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
            active: false,
            playing: false,
            position_ms: None,
            duration_ms: None,
        };
        dock.key(Key::Up, &nothing, ms(now, 10));
        assert_eq!(dock.focus(), Focus::Settings);
    }
}
