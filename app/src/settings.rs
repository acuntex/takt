//! The Settings layer's behaviour: which row has the focus, what a key does, the PIN's reveal.
//!
//! Pure model, no drawing and no I/O: a key gives back what the app should do ([`Act`]).

use std::time::{Duration, Instant};

use crate::anim::{Curve, Presence, Tween};
use crate::event::Key;
use crate::plane::controls;
use crate::react::Intensity;

/// A row of the panel. Not all are focus targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Pin,
    /// The name row's button: Change, and Save while the name is being edited.
    Name,
    /// Cancel, next to Save while the name is being edited.
    Cancel,
    Delay,
    /// The stepper's minus and plus buttons: pointer targets that act on the Delay row.
    Less,
    More,
    /// The beat reaction's row, a focus target.
    Reaction,
    /// The reaction stepper's arrows: pointer targets that act on the Reaction row.
    ReactLess,
    ReactMore,
    /// The About row's Open button.
    About,
    /// The About card's only control, Close.
    Close,
    Done,
}

impl Row {
    /// How many rows there are: `row as usize` is below it.
    pub const COUNT: usize = Row::Done as usize + 1;
}

/// The delay moves in steps of this many milliseconds, within the protocol's own bound.
const STEP_MS: u16 = 10;
pub const MAX_DELAY_MS: u16 = 5000;
/// The player name is capped at this many characters.
const NAME_MAX: usize = 40;
/// How long "Saved" shows under the name.
const SAVED_NOTE: Duration = Duration::from_millis(2600);
/// A step is posted this long after the last one, so a held key makes one request.
const POST_AFTER: Duration = Duration::from_millis(300);
/// A posted value that the daemon never reports (the request failed) stops holding the display.
const SENT_TIMEOUT: Duration = Duration::from_secs(2);
/// Without input the open layer dims after this, and closes itself after the longer one.
const DIM_AFTER: Duration = Duration::from_secs(60);
const CLOSE_AFTER: Duration = Duration::from_secs(180);
/// How dark the dimmer gets, and how long it takes to get there and to leave.
const LAYER_DIM: f32 = 0.45;
const DIM_MS: f32 = 1400.0;
const WAKE_MS: f32 = 600.0;

/// The rows the focus walks, top to bottom; the Server row is read-only and has none. Later pieces
/// are all here; the About card is a layer of its own on top (see [`Settings::about_amount`]).
pub const FOCUS_ORDER: [Row; 6] = [
    Row::Pin,
    Row::Name,
    Row::Delay,
    Row::Reaction,
    Row::About,
    Row::Done,
];

/// The beat reaction's buttons, left to right.
pub const LEVELS: [Intensity; 3] = [Intensity::Off, Intensity::Subtle, Intensity::Lively];

/// What a key asks the app to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// Fetch the PIN from the daemon (it answers on loopback only).
    ReadPin,
    /// Settings closed; the dock comes back with the Settings pill focused.
    Closed,
    /// Settings closed itself after 3 minutes without input: no dock comes back.
    TimedOut,
    /// Open the TV keyboard (the name edit began).
    StartText,
    /// Close the TV keyboard (the edit ended without saving).
    StopText,
    /// Save this trimmed, non-empty name through the daemon; the keyboard closes too.
    SaveName(String),
    /// Set the beat reaction through the daemon.
    SetReaction(Intensity),
}

#[derive(Default)]
pub struct Settings {
    open: bool,
    focus: usize,
    revealed: bool,
    pin: Option<String>,
    /// The button the pointer went down on.
    held: Option<Row>,
    /// The delay shown: the daemon's value, or the target of steps still on their way.
    delay: u16,
    /// When the steps taken so far are to be posted.
    post_at: Option<Instant>,
    /// The value last posted and when, until the daemon reports it.
    sent: Option<(u16, Instant)>,
    /// Whether the About card is up, and how far it has come (0 gone, 1 there).
    about: bool,
    about_presence: Option<Presence>,
    /// The beat reaction shown: the daemon's value, or the one just chosen.
    reaction: Intensity,
    /// The value last chosen and when, until the daemon reports it.
    reaction_sent: Option<(Intensity, Instant)>,
    /// When the last input came, for the layer's own dimming and timeout.
    last_input: Option<Instant>,
    /// The player name the daemon reports.
    name: String,
    /// The name being typed, while the TV keyboard is open.
    draft: Option<String>,
    /// While editing: whether Cancel (not Save) has the focus.
    cancel_focus: bool,
    /// When the name was saved, for the note.
    saved_at: Option<Instant>,
    dimmed: bool,
    dimmer: Option<Tween>,
}

impl Settings {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The control a held pointer button is on, for the press look.
    pub fn pressed(&self) -> Option<Row> {
        self.held
    }

    /// The pointer moved over a control (or off every control): it takes the focus.
    pub fn pointer_moved(&mut self, over: Option<Row>) {
        if self.about {
            // The card has one control and it always has the focus.
            return;
        }
        if let Some(row) = over.filter(|_| self.open) {
            if self.draft.is_some() {
                // While editing only Save and Cancel take the pointer.
                match row {
                    Row::Name => self.cancel_focus = false,
                    Row::Cancel => self.cancel_focus = true,
                    _ => {}
                }
                return;
            }
            let row = match row {
                Row::Less | Row::More => Row::Delay,
                Row::ReactLess | Row::ReactMore => Row::Reaction,
                row => row,
            };
            if let Some(at) = FOCUS_ORDER.iter().position(|r| *r == row) {
                self.focus = at;
            }
        }
    }

    pub fn pointer_pressed(&mut self, over: Option<Row>) {
        self.pointer_moved(over);
        let editing = self.draft.is_some();
        self.held = over.filter(|r| {
            self.open
                && if self.about {
                    *r == Row::Close
                } else if editing {
                    matches!(r, Row::Name | Row::Cancel)
                } else {
                    // Cancel shows only during an edit (the focus already passes it by).
                    *r != Row::Cancel
                }
        });
    }

    /// The button went up: over the control it went down on, that control acts.
    #[cfg(test)]
    pub fn pointer_released(&mut self, over: Option<Row>) -> Act {
        self.pointer_released_at(over, Instant::now())
    }

    pub fn pointer_released_at(&mut self, over: Option<Row>, now: Instant) -> Act {
        let held = self.held.take();
        if !(self.open && over.is_some() && over == held) {
            return Act::Nothing;
        }
        match over {
            Some(Row::Less) => self.step(-1, now),
            Some(Row::More) => self.step(1, now),
            Some(Row::ReactLess) => return self.shift_reaction(-1, now),
            Some(Row::ReactMore) => return self.shift_reaction(1, now),
            Some(Row::Close) => self.show_about(false, now),
            _ => return self.activate(now),
        }
        Act::Nothing
    }

    /// Input while open restarts both timers. Returns whether the layer was dimmed: the input that
    /// wakes it is consumed and does nothing else.
    pub fn touch(&mut self, now: Instant) -> bool {
        if !self.open {
            return false;
        }
        self.last_input = Some(now);
        if !std::mem::take(&mut self.dimmed) {
            return false;
        }
        self.dim_to(now, 0.0, WAKE_MS);
        true
    }

    /// Time passing: dims after 60 s without input (a revealed PIN hides), closes after 3 min.
    pub fn update(&mut self, now: Instant) -> Act {
        if self.open && self.draft.is_some() {
            // The TV keyboard is open: both timers wait and start again when it closes.
            self.last_input = Some(now);
        }
        let Some(last) = self.last_input.filter(|_| self.open) else {
            return Act::Nothing;
        };
        let quiet = now.saturating_duration_since(last);
        if quiet >= CLOSE_AFTER {
            // From the full dim, also when no frame dimmed it (the app was hidden), it lifts.
            self.dim_to(now, LAYER_DIM, 0.0);
            self.dim_to(now, 0.0, WAKE_MS);
            self.close(now);
            return Act::TimedOut;
        }
        if quiet >= DIM_AFTER && !self.dimmed {
            self.dimmed = true;
            self.revealed = false;
            self.dim_to(now, LAYER_DIM, DIM_MS);
        }
        Act::Nothing
    }

    /// How dark the layer's full-screen dimmer is, 0 to 0.45.
    pub fn dim(&self, now: Instant) -> f32 {
        // Open, or just closed while the dimmer still lifts: the tween decides.
        self.dimmer.as_ref().map_or(0.0, |d| d.value(now))
    }

    fn dim_to(&mut self, now: Instant, to: f32, ms: f32) {
        let dimmer = self
            .dimmer
            .get_or_insert_with(|| Tween::new(0.0, LAYER_DIM, now));
        dimmer.set(now, to, ms, Curve::InOut);
    }

    /// The delay to show.
    pub fn delay(&self) -> u16 {
        self.delay
    }

    /// The daemon reported its delay; it is shown unless steps are still on their way.
    pub fn sync_delay(&mut self, reported: u16, now: Instant) {
        if self.post_at.is_some() {
            return;
        }
        // A posted value is shown until the daemon reports it, or gives up after a while.
        if let Some((target, at)) = self.sent {
            if reported != target && now < at + SENT_TIMEOUT {
                return;
            }
            self.sent = None;
        }
        self.delay = reported;
    }

    /// The delay to post when 300 ms have passed since the last step; once per run of steps.
    pub fn due_delay(&mut self, now: Instant) -> Option<u16> {
        if self.post_at.is_some_and(|at| now >= at) {
            self.post_at = None;
            self.sent = Some((self.delay, now));
            return Some(self.delay);
        }
        None
    }

    /// Whether the About card is up (or on its way out).
    pub fn about_open(&self) -> bool {
        self.about
    }

    /// How far the About card has come, 0 to 1; it also covers the way out after the layer closed.
    pub fn about_amount(&self, now: Instant) -> f32 {
        self.about_presence.as_ref().map_or(0.0, |p| p.value(now))
    }

    fn show_about(&mut self, up: bool, now: Instant) {
        self.about = up;
        let presence = self.about_presence.get_or_insert_with(|| {
            // It moves in and out like every layer (design S 8.3).
            Presence::new(
                (controls::IN_MS, Curve::Out),
                (controls::OUT_MS, Curve::CoverOut),
                now,
            )
        });
        presence.set(up, now);
    }

    /// The beat reaction to show.
    pub fn reaction(&self) -> Intensity {
        self.reaction
    }

    /// The daemon reported its beat reaction; it is shown unless a choice is still on its way.
    /// Returns the one to show, which the screen takes at once.
    pub fn sync_reaction(&mut self, reported: Intensity, now: Instant) -> Intensity {
        if let Some((chosen, at)) = self.reaction_sent {
            if reported != chosen && now < at + SENT_TIMEOUT {
                return chosen;
            }
            self.reaction_sent = None;
        }
        self.reaction = reported;
        reported
    }

    /// One level left or right of the current one; the ends do not wrap.
    fn shift_reaction(&mut self, direction: i32, now: Instant) -> Act {
        let at = LEVELS.iter().position(|l| *l == self.reaction).unwrap_or(1) as i32;
        let next = (at + direction).clamp(0, LEVELS.len() as i32 - 1) as usize;
        self.choose(LEVELS[next], now)
    }

    /// Picks a beat reaction; the daemon is asked once, and only when it is a change.
    fn choose(&mut self, level: Intensity, now: Instant) -> Act {
        if level == self.reaction {
            return Act::Nothing;
        }
        self.reaction = level;
        self.reaction_sent = Some((level, now));
        Act::SetReaction(level)
    }

    fn step(&mut self, direction: i32, now: Instant) {
        let moved = i32::from(self.delay) + direction * i32::from(STEP_MS);
        self.delay = moved.clamp(0, i32::from(MAX_DELAY_MS)) as u16;
        self.post_at = Some(now + POST_AFTER);
    }

    pub fn focus(&self) -> Row {
        match (&self.draft, self.cancel_focus) {
            (Some(_), true) => Row::Cancel,
            (Some(_), false) => Row::Name,
            (None, _) => FOCUS_ORDER[self.focus],
        }
    }

    /// The name the daemon reports.
    #[cfg(test)]
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn sync_name(&mut self, name: &str) {
        if self.name != name {
            self.name = name.to_owned();
        }
    }

    /// The name being typed, `None` when the keyboard is closed.
    pub fn draft(&self) -> Option<&str> {
        self.draft.as_deref()
    }

    /// Typed characters join the draft: control characters are dropped, 40 characters at most.
    pub fn type_text(&mut self, text: &str) {
        if let Some(draft) = &mut self.draft {
            for c in text.chars().filter(|c| !c.is_control()) {
                if draft.chars().count() < NAME_MAX {
                    draft.push(c);
                }
            }
        }
    }

    /// Whether the "Saved" note shows at `now`.
    pub fn saved_note(&self, now: Instant) -> bool {
        self.saved_at
            .is_some_and(|at| now.saturating_duration_since(at) < SAVED_NOTE)
    }

    fn start_edit(&mut self) -> Act {
        self.draft = Some(self.name.clone());
        self.cancel_focus = false;
        Act::StartText
    }

    fn cancel_edit(&mut self) -> Act {
        self.draft = None;
        self.cancel_focus = false;
        Act::StopText
    }

    fn save_edit(&mut self, now: Instant) -> Act {
        let name = self.draft.as_deref().unwrap_or_default().trim().to_owned();
        if name.is_empty() {
            return Act::Nothing;
        }
        self.draft = None;
        self.cancel_focus = false;
        self.saved_at = Some(now);
        Act::SaveName(name)
    }

    fn edit_key(&mut self, key: Key, now: Instant) -> Act {
        match key {
            Key::Back => self.cancel_edit(),
            Key::Left => {
                self.cancel_focus = false;
                Act::Nothing
            }
            Key::Right => {
                self.cancel_focus = true;
                Act::Nothing
            }
            Key::Ok => self.activate(now),
            Key::Backspace => {
                if let Some(draft) = &mut self.draft {
                    draft.pop();
                }
                Act::Nothing
            }
            _ => Act::Nothing,
        }
    }

    /// Opens the panel with the focus on the PIN button; the PIN starts hidden, the dimmer is off
    /// and both timers start.
    pub fn open(&mut self, now: Instant) {
        self.open = true;
        self.last_input = Some(now);
        self.dimmed = false;
        self.dimmer = None;
        self.focus = 0;
        self.revealed = false;
    }

    /// Closes the panel. The PIN is hidden again and forgotten.
    fn close(&mut self, now: Instant) -> Act {
        if self.about {
            self.show_about(false, now);
        }
        self.open = false;
        self.held = None;
        self.draft = None;
        self.cancel_focus = false;
        self.revealed = false;
        self.pin = None;
        Act::Closed
    }

    /// The PIN to show: its four digits when revealed and known, nothing otherwise.
    pub fn shown_pin(&self) -> Option<&str> {
        self.pin.as_deref().filter(|_| self.revealed)
    }

    pub fn revealed(&self) -> bool {
        self.revealed
    }

    /// The daemon answered with the PIN.
    pub fn pin_read(&mut self, pin: String) {
        if self.open {
            self.pin = Some(pin);
        }
    }

    #[cfg(test)]
    pub fn key(&mut self, key: Key) -> Act {
        self.key_at(key, Instant::now())
    }

    pub fn key_at(&mut self, key: Key, now: Instant) -> Act {
        if !self.open {
            return Act::Nothing;
        }
        if self.about {
            // Close is the only control: OK or Back closes the card and nothing else moves.
            if matches!(key, Key::Ok | Key::Back) {
                self.show_about(false, now);
            }
            return Act::Nothing;
        }
        if self.draft.is_some() {
            return self.edit_key(key, now);
        }
        match key {
            Key::Back => self.close(now),
            Key::Up => {
                self.focus = self.focus.saturating_sub(1);
                Act::Nothing
            }
            Key::Down => {
                self.focus = (self.focus + 1).min(FOCUS_ORDER.len() - 1);
                Act::Nothing
            }
            Key::Ok => self.activate(now),
            Key::Left | Key::Right if self.focus() == Row::Delay => {
                self.step(if key == Key::Right { 1 } else { -1 }, now);
                Act::Nothing
            }
            Key::Left | Key::Right if self.focus() == Row::Reaction => {
                self.shift_reaction(if key == Key::Right { 1 } else { -1 }, now)
            }
            _ => Act::Nothing,
        }
    }

    /// What OK, or a click, does on the focused row.
    fn activate(&mut self, now: Instant) -> Act {
        if self.draft.is_some() {
            return match self.focus() {
                Row::Cancel => self.cancel_edit(),
                _ => self.save_edit(now),
            };
        }
        match self.focus() {
            Row::Done => self.close(now),
            Row::About => {
                self.show_about(true, now);
                Act::Nothing
            }
            Row::Close => {
                self.show_about(false, now);
                Act::Nothing
            }
            Row::Name => self.start_edit(),
            Row::Delay
            | Row::Less
            | Row::More
            | Row::Cancel
            | Row::Reaction
            | Row::ReactLess
            | Row::ReactMore => Act::Nothing,
            Row::Pin => {
                self.revealed = !self.revealed;
                if self.revealed && self.pin.is_none() {
                    Act::ReadPin
                } else {
                    Act::Nothing
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open() -> Settings {
        let mut s = Settings::default();
        s.open(Instant::now());
        s
    }

    #[test]
    fn every_row_has_its_own_slot() {
        let rows = [
            Row::Pin,
            Row::Name,
            Row::Cancel,
            Row::Delay,
            Row::Less,
            Row::More,
            Row::Reaction,
            Row::ReactLess,
            Row::ReactMore,
            Row::About,
            Row::Close,
            Row::Done,
        ];
        assert_eq!(rows.len(), Row::COUNT);
        for (slot, row) in rows.into_iter().enumerate() {
            // A new variant does not compile until it is named here and above.
            match row {
                Row::Pin | Row::Name | Row::Cancel | Row::Delay | Row::Less | Row::More => {}
                Row::Reaction | Row::ReactLess | Row::ReactMore => {}
                Row::About | Row::Close | Row::Done => {}
            }
            assert_eq!(row as usize, slot, "{row:?}");
            assert!((row as usize) < Row::COUNT);
        }
    }

    #[test]
    fn it_opens_on_the_pin_button_with_the_pin_hidden() {
        let s = open();
        assert!(s.is_open());
        assert_eq!(s.focus(), Row::Pin);
        assert_eq!(s.shown_pin(), None);
    }

    #[test]
    fn up_and_down_walk_the_rows_without_wrapping() {
        let mut s = open();
        s.key(Key::Up);
        assert_eq!(s.focus(), Row::Pin);
        for _ in 0..5 {
            s.key(Key::Down);
        }
        assert_eq!(s.focus(), Row::Done);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Done);
        for _ in 0..5 {
            s.key(Key::Up);
        }
        assert_eq!(s.focus(), Row::Pin);
    }

    #[test]
    fn revealing_asks_for_the_pin_once_and_hiding_keeps_it_hidden() {
        let mut s = open();
        assert_eq!(s.key(Key::Ok), Act::ReadPin);
        assert!(s.revealed());
        assert_eq!(
            s.shown_pin(),
            None,
            "nothing to show until the daemon answers"
        );
        s.pin_read("1234".into());
        assert_eq!(s.shown_pin(), Some("1234"));
        assert_eq!(s.key(Key::Ok), Act::Nothing, "hide");
        assert_eq!(s.shown_pin(), None);
        assert_eq!(s.key(Key::Ok), Act::Nothing, "reveal again: already known");
        assert_eq!(s.shown_pin(), Some("1234"));
    }

    #[test]
    fn closing_hides_and_forgets_the_pin() {
        let mut s = open();
        s.key(Key::Ok);
        s.pin_read("1234".into());
        assert_eq!(s.key(Key::Back), Act::Closed);
        assert!(!s.is_open());
        assert_eq!(s.shown_pin(), None);
        s.open(Instant::now());
        assert!(!s.revealed());
        assert_eq!(
            s.key(Key::Ok),
            Act::ReadPin,
            "asked for again after a close"
        );
    }

    #[test]
    fn done_closes_and_a_late_pin_after_closing_is_dropped() {
        let mut s = open();
        s.key(Key::Ok); // ReadPin requested
        for _ in 0..5 {
            s.key(Key::Down);
        }
        assert_eq!(s.key(Key::Ok), Act::Closed);
        s.pin_read("9999".into());
        s.open(Instant::now());
        s.key(Key::Ok);
        assert_eq!(s.shown_pin(), None, "the late answer was not kept");
    }

    #[test]
    fn a_click_acts_only_on_release_over_the_control_it_went_down_on() {
        let mut s = open();
        s.pointer_pressed(Some(Row::Done));
        assert_eq!(s.focus(), Row::Done);
        assert_eq!(s.pressed(), Some(Row::Done));
        assert_eq!(
            s.pointer_released(Some(Row::Pin)),
            Act::Nothing,
            "moved away"
        );
        assert!(s.is_open());
        s.pointer_pressed(Some(Row::Pin));
        assert_eq!(s.pointer_released(Some(Row::Pin)), Act::ReadPin);
        s.pointer_pressed(Some(Row::Done));
        assert_eq!(s.pointer_released(Some(Row::Done)), Act::Closed);
        assert_eq!(s.pressed(), None);
    }

    #[test]
    fn hovering_focuses_and_over_nothing_keeps_the_focus() {
        let mut s = open();
        s.pointer_moved(Some(Row::Done));
        assert_eq!(s.focus(), Row::Done);
        s.pointer_moved(None);
        assert_eq!(s.focus(), Row::Done);
    }

    use std::time::{Duration, Instant};

    fn at(t0: Instant, ms: u64) -> Instant {
        t0 + Duration::from_millis(ms)
    }

    fn on_delay(reported: u16) -> Settings {
        let mut s = open();
        s.sync_delay(reported, Instant::now());
        s.key(Key::Down);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Delay);
        s
    }

    #[test]
    fn left_and_right_step_the_delay_by_ten_and_clamp_at_the_ends() {
        let mut s = on_delay(40);
        s.key(Key::Right);
        s.key(Key::Right);
        assert_eq!(s.delay(), 60);
        s.key(Key::Left);
        assert_eq!(s.delay(), 50);
        let mut low = on_delay(5);
        low.key(Key::Left);
        assert_eq!(low.delay(), 0);
        low.key(Key::Left);
        assert_eq!(low.delay(), 0);
        let mut high = on_delay(4995);
        high.key(Key::Right);
        assert_eq!(high.delay(), 5000);
        high.key(Key::Right);
        assert_eq!(high.delay(), 5000);
    }

    #[test]
    fn left_and_right_do_nothing_off_the_delay_row() {
        let mut s = open();
        s.sync_delay(40, Instant::now());
        s.key(Key::Right);
        assert_eq!(s.delay(), 40);
    }

    #[test]
    fn the_delay_is_posted_once_300_ms_after_the_last_step() {
        let t0 = Instant::now();
        let mut s = on_delay(40);
        s.key_at(Key::Right, t0);
        s.key_at(Key::Right, at(t0, 200));
        assert_eq!(
            s.due_delay(at(t0, 450)),
            None,
            "300 ms count from the last step"
        );
        assert_eq!(s.due_delay(at(t0, 500)), Some(60));
        assert_eq!(s.due_delay(at(t0, 900)), None, "sent once");
    }

    #[test]
    fn a_step_survives_closing_and_is_still_posted() {
        let t0 = Instant::now();
        let mut s = on_delay(40);
        s.key_at(Key::Right, t0);
        s.key(Key::Back);
        assert_eq!(s.due_delay(at(t0, 300)), Some(50));
    }

    #[test]
    fn the_reported_delay_does_not_overwrite_a_step_still_on_its_way() {
        let t0 = Instant::now();
        let mut s = on_delay(40);
        s.key_at(Key::Right, t0);
        s.sync_delay(40, t0);
        assert_eq!(s.delay(), 50, "the shown value is the target");
        s.due_delay(at(t0, 300));
        s.sync_delay(50, t0);
        assert_eq!(s.delay(), 50);
        s.sync_delay(70, t0);
        assert_eq!(s.delay(), 70, "once nothing is pending, the daemon rules");
    }

    #[test]
    fn a_posted_step_holds_the_display_until_the_daemon_reports_it() {
        let t0 = Instant::now();
        let mut s = on_delay(40);
        s.key_at(Key::Right, t0);
        s.key_at(Key::Right, t0);
        assert_eq!(s.due_delay(at(t0, 300)), Some(60));
        s.sync_delay(40, at(t0, 310));
        assert_eq!(s.delay(), 60, "the old status does not snap it back");
        s.key_at(Key::Right, at(t0, 320));
        assert_eq!(s.delay(), 70, "the next step builds on the target");
        assert_eq!(s.due_delay(at(t0, 620)), Some(70));
        s.sync_delay(70, at(t0, 700));
        s.sync_delay(90, at(t0, 800));
        assert_eq!(s.delay(), 90, "reported: the daemon rules again");
    }

    #[test]
    fn a_post_the_daemon_never_reports_stops_holding_after_two_seconds() {
        let t0 = Instant::now();
        let mut s = on_delay(40);
        s.key_at(Key::Right, t0);
        s.due_delay(at(t0, 300));
        s.sync_delay(40, at(t0, 1500));
        assert_eq!(s.delay(), 50);
        s.sync_delay(40, at(t0, 2400));
        assert_eq!(s.delay(), 40, "the post failed; the daemon's value shows");
    }

    #[test]
    fn a_post_is_held_up_to_the_last_millisecond_before_two_seconds() {
        for (ms, shown) in [(2_299, 50), (2_300, 40)] {
            let t0 = Instant::now();
            let mut s = on_delay(40);
            s.key_at(Key::Right, t0);
            s.due_delay(at(t0, 300));
            s.sync_delay(40, at(t0, ms));
            assert_eq!(s.delay(), shown, "{ms} ms");
        }
    }

    #[test]
    fn the_stepper_buttons_step_on_release_and_focus_the_row() {
        let t0 = Instant::now();
        let mut s = open();
        s.sync_delay(40, t0);
        s.pointer_pressed(Some(Row::More));
        assert_eq!(s.focus(), Row::Delay);
        assert_eq!(s.pointer_released_at(Some(Row::More), t0), Act::Nothing);
        assert_eq!(s.delay(), 50);
        s.pointer_pressed(Some(Row::Less));
        s.pointer_released_at(Some(Row::Less), t0);
        s.pointer_pressed(Some(Row::Less));
        s.pointer_released_at(Some(Row::Less), t0);
        assert_eq!(s.delay(), 30);
    }

    fn secs(t0: Instant, s: u64) -> Instant {
        t0 + Duration::from_secs(s)
    }

    fn opened_at(t0: Instant) -> Settings {
        let mut s = Settings::default();
        s.open(t0);
        s
    }

    #[test]
    fn after_60_seconds_the_layer_dims_and_a_revealed_pin_hides() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        s.key_at(Key::Ok, t0);
        s.pin_read("4821".into());
        assert_eq!(s.shown_pin(), Some("4821"));
        assert_eq!(s.update(secs(t0, 59)), Act::Nothing);
        assert_eq!(s.dim(secs(t0, 59)), 0.0);
        assert_eq!(s.update(secs(t0, 60)), Act::Nothing);
        assert_eq!(s.shown_pin(), None, "hidden again");
        assert!(!s.revealed());
        let mid = s.dim(secs(t0, 60) + Duration::from_millis(700));
        assert!(mid > 0.0 && mid < 0.45, "{mid}");
        assert!((s.dim(secs(t0, 62)) - 0.45).abs() < 1e-4);
    }

    #[test]
    fn the_waking_input_is_consumed_and_undims_over_600_ms() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        s.update(secs(t0, 61));
        let woke = secs(t0, 70);
        assert!(s.touch(woke), "the key that wakes is consumed");
        assert!(!s.touch(woke), "the next one is not");
        let mid = s.dim(woke + Duration::from_millis(300));
        assert!(mid > 0.0 && mid < 0.45, "{mid}");
        assert_eq!(s.dim(woke + Duration::from_millis(700)), 0.0);
    }

    #[test]
    fn input_restarts_both_timers() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        s.update(secs(t0, 61));
        s.touch(secs(t0, 100));
        assert_eq!(
            s.update(secs(t0, 150)),
            Act::Nothing,
            "60 s from the touch not yet"
        );
        assert_eq!(s.update(secs(t0, 161)), Act::Nothing);
        assert!(s.dim(secs(t0, 165)) > 0.0, "dims again");
        assert_eq!(s.update(secs(t0, 279)), Act::Nothing);
        assert_eq!(
            s.update(secs(t0, 280)),
            Act::TimedOut,
            "3 min from the touch"
        );
    }

    #[test]
    fn after_3_minutes_it_closes_without_the_dock_and_the_dimmer_lifts() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        s.key_at(Key::Ok, t0);
        s.pin_read("4821".into());
        s.update(secs(t0, 61));
        let end = secs(t0, 180);
        assert_eq!(s.update(end), Act::TimedOut);
        assert!(!s.is_open());
        assert_eq!(s.shown_pin(), None);
        let ms = |n| end + Duration::from_millis(n);
        assert!((s.dim(end) - LAYER_DIM).abs() < 1e-4, "no pop at the close");
        let half = s.dim(ms(WAKE_MS as u64 / 2));
        assert!(half > 0.0 && half < LAYER_DIM, "{half}");
        assert_eq!(s.dim(ms(WAKE_MS as u64)), 0.0, "lifted");
        assert_eq!(
            s.update(secs(t0, 200)),
            Act::Nothing,
            "closed: nothing more"
        );
    }

    #[test]
    fn a_timeout_without_a_dim_frame_lifts_from_the_full_dim() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        let end = secs(t0, 200);
        assert_eq!(
            s.update(end),
            Act::TimedOut,
            "e.g. the app was hidden meanwhile"
        );
        assert!((s.dim(end) - LAYER_DIM).abs() < 1e-4);
        assert_eq!(s.dim(end + Duration::from_millis(WAKE_MS as u64)), 0.0);
    }

    #[test]
    fn closing_during_the_wake_fade_lets_the_dimmer_finish_instead_of_popping() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        s.update(secs(t0, 62));
        let woke = secs(t0, 70);
        s.touch(woke);
        s.key_at(Key::Back, woke + Duration::from_millis(100));
        assert!(!s.is_open());
        let soon = s.dim(woke + Duration::from_millis(150));
        assert!(soon > 0.2 && soon < 0.45, "{soon}");
        assert_eq!(s.dim(woke + Duration::from_millis(700)), 0.0);
    }

    #[test]
    fn a_timeout_without_a_dim_frame_still_hands_over_at_the_full_dim() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        assert_eq!(
            s.update(secs(t0, 200)),
            Act::TimedOut,
            "e.g. the app was hidden meanwhile"
        );
        assert!((s.dim(secs(t0, 200)) - 0.45).abs() < 1e-4);
    }

    #[test]
    fn reopening_starts_undimmed_with_fresh_timers() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        s.update(secs(t0, 180));
        s.open(secs(t0, 300));
        assert_eq!(s.dim(secs(t0, 300)), 0.0);
        assert_eq!(s.update(secs(t0, 350)), Act::Nothing);
    }

    fn named(name: &str) -> Settings {
        let mut s = open();
        s.sync_name(name);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Name);
        s
    }

    #[test]
    fn the_focus_walks_pin_name_delay_reaction_done() {
        let mut s = open();
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Name);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Delay);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Reaction);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::About);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Done);
    }

    fn on_about() -> Settings {
        let mut s = open();
        for _ in 0..4 {
            s.key(Key::Down);
        }
        assert_eq!(s.focus(), Row::About);
        s
    }

    #[test]
    fn ok_on_about_opens_the_card_and_ok_or_back_closes_only_the_card() {
        let t0 = Instant::now();
        for closing in [Key::Ok, Key::Back] {
            let mut s = on_about();
            assert!(!s.about_open());
            assert_eq!(s.key_at(Key::Ok, t0), Act::Nothing);
            assert!(s.about_open());
            assert_eq!(
                s.key_at(closing, t0),
                Act::Nothing,
                "{closing:?} leaves Settings up"
            );
            assert!(!s.about_open() && s.is_open());
            assert_eq!(s.focus(), Row::About, "focus returns to the About row");
        }
    }

    #[test]
    fn with_the_card_up_no_other_key_moves_anything() {
        let t0 = Instant::now();
        let mut s = on_about();
        s.key_at(Key::Ok, t0);
        for key in [Key::Up, Key::Down, Key::Left, Key::Right] {
            assert_eq!(s.key_at(key, t0), Act::Nothing);
        }
        assert_eq!(s.focus(), Row::About);
        assert!(s.about_open());
    }

    #[test]
    fn the_card_comes_in_over_250_ms_and_leaves_in_200() {
        let t0 = Instant::now();
        let ms = |n: u64| t0 + Duration::from_millis(n);
        let mut s = on_about();
        assert_eq!(s.about_amount(t0), 0.0);
        s.key_at(Key::Ok, t0);
        assert!(s.about_amount(ms(100)) > 0.0 && s.about_amount(ms(100)) < 1.0);
        assert!((s.about_amount(ms(250)) - 1.0).abs() < 0.001);
        s.key_at(Key::Back, ms(1000));
        assert!(s.about_amount(ms(1100)) < 1.0 && s.about_amount(ms(1100)) > 0.0);
        assert!(s.about_amount(ms(1200)).abs() < 0.001, "gone after 200 ms");
    }

    #[test]
    fn the_close_button_by_pointer_closes_the_card_and_nothing_else_takes_the_pointer() {
        let t0 = Instant::now();
        let mut s = on_about();
        s.pointer_pressed(Some(Row::About));
        assert_eq!(s.pointer_released_at(Some(Row::About), t0), Act::Nothing);
        assert!(s.about_open(), "the About row opened it");
        s.pointer_pressed(Some(Row::Done));
        assert_eq!(s.pointer_released_at(Some(Row::Done), t0), Act::Nothing);
        assert!(s.is_open() && s.about_open(), "Done is behind the card");
        s.pointer_moved(Some(Row::Pin));
        assert_eq!(s.focus(), Row::About);
        s.pointer_pressed(Some(Row::Close));
        assert_eq!(s.pressed(), Some(Row::Close));
        s.pointer_released_at(Some(Row::Close), t0);
        assert!(!s.about_open() && s.is_open());
    }

    #[test]
    fn closing_settings_closes_the_card_with_it_and_a_timeout_too() {
        let t0 = Instant::now();
        let mut s = on_about();
        s.key_at(Key::Ok, t0);
        s.touch(t0);
        assert_eq!(s.update(t0 + Duration::from_secs(180)), Act::TimedOut);
        assert!(!s.about_open() && !s.is_open());
        assert!(
            s.about_amount(t0 + Duration::from_secs(180) + Duration::from_millis(100)) < 1.0,
            "it leaves with the layer"
        );
    }

    fn on_reaction() -> Settings {
        let mut s = open();
        for _ in 0..3 {
            s.key(Key::Down);
        }
        assert_eq!(s.focus(), Row::Reaction);
        s
    }

    #[test]
    fn left_and_right_move_the_beat_reaction_one_step_and_stop_at_the_ends() {
        let now = Instant::now();
        let mut s = on_reaction();
        assert_eq!(s.reaction(), Intensity::Lively, "the default");
        assert_eq!(s.key_at(Key::Right, now), Act::Nothing, "no wrap");
        assert_eq!(
            s.key_at(Key::Left, now),
            Act::SetReaction(Intensity::Subtle)
        );
        assert_eq!(s.key_at(Key::Left, now), Act::SetReaction(Intensity::Off));
        assert_eq!(s.key_at(Key::Left, now), Act::Nothing, "no wrap");
        assert_eq!(s.reaction(), Intensity::Off);
        assert_eq!(s.key_at(Key::Ok, now), Act::Nothing, "OK does nothing here");
        assert_eq!(
            s.key_at(Key::Right, now),
            Act::SetReaction(Intensity::Subtle)
        );
        assert_eq!(
            s.key_at(Key::Right, now),
            Act::SetReaction(Intensity::Lively)
        );
        assert_eq!(s.reaction(), Intensity::Lively);
    }

    #[test]
    fn left_and_right_off_the_reaction_row_leave_it_alone() {
        let mut s = open();
        s.key(Key::Left);
        assert_eq!(s.reaction(), Intensity::Lively);
        s.key(Key::Down);
        s.key(Key::Down);
        assert_eq!(s.key(Key::Left), Act::Nothing, "that is the delay row");
        assert_eq!(s.reaction(), Intensity::Lively);
    }

    #[test]
    fn a_click_on_a_reaction_arrow_steps_it_focuses_the_row_and_asks_once() {
        let now = Instant::now();
        let mut s = open();
        s.pointer_pressed(Some(Row::ReactLess));
        assert_eq!(s.focus(), Row::Reaction);
        assert_eq!(
            s.pointer_released_at(Some(Row::ReactLess), now),
            Act::SetReaction(Intensity::Subtle)
        );
        // Down on one arrow and up on the other steps nothing.
        s.pointer_pressed(Some(Row::ReactLess));
        assert_eq!(
            s.pointer_released_at(Some(Row::ReactMore), now),
            Act::Nothing
        );
        assert_eq!(s.reaction(), Intensity::Subtle);
        s.pointer_pressed(Some(Row::ReactMore));
        assert_eq!(
            s.pointer_released_at(Some(Row::ReactMore), now),
            Act::SetReaction(Intensity::Lively)
        );
        s.pointer_pressed(Some(Row::ReactMore));
        assert_eq!(
            s.pointer_released_at(Some(Row::ReactMore), now),
            Act::Nothing,
            "no step past the last level"
        );
    }

    #[test]
    fn the_reported_reaction_does_not_overwrite_a_choice_still_on_its_way() {
        let t0 = Instant::now();
        let mut s = on_reaction();
        s.key_at(Key::Left, t0); // chose Subtle
        s.sync_reaction(Intensity::Lively, t0 + Duration::from_millis(500));
        assert_eq!(s.reaction(), Intensity::Subtle, "an older report waits");
        s.sync_reaction(Intensity::Subtle, t0 + Duration::from_millis(600));
        s.sync_reaction(Intensity::Off, t0 + Duration::from_millis(700));
        assert_eq!(
            s.reaction(),
            Intensity::Off,
            "reported, so it follows again"
        );
        // A choice the daemon never reports gives up after 2 s.
        s.key_at(Key::Right, t0 + Duration::from_secs(10));
        s.sync_reaction(Intensity::Off, t0 + Duration::from_millis(11_900));
        assert_eq!(s.reaction(), Intensity::Subtle);
        s.sync_reaction(Intensity::Off, t0 + Duration::from_millis(12_000));
        assert_eq!(s.reaction(), Intensity::Off);
    }

    #[test]
    fn a_chosen_reaction_is_the_one_to_show_until_the_daemon_gives_up() {
        let t0 = Instant::now();
        let mut s = Settings::default();
        s.open(t0);
        s.sync_reaction(Intensity::Subtle, t0);
        for _ in 0..3 {
            s.key_at(Key::Down, t0);
        }
        s.key_at(Key::Right, t0);
        let old = Intensity::Subtle;
        assert_eq!(s.sync_reaction(old, t0), Intensity::Lively, "at once");
        assert_eq!(s.sync_reaction(old, t0 + SENT_TIMEOUT), old, "not taken");
    }

    #[test]
    fn ok_on_the_name_starts_an_edit_with_the_name_as_the_draft() {
        let mut s = named("Living Room");
        assert_eq!(s.key(Key::Ok), Act::StartText);
        assert_eq!(s.draft(), Some("Living Room"));
        assert_eq!(s.focus(), Row::Name, "focus goes to Save");
    }

    #[test]
    fn typing_appends_backspace_removes_and_the_draft_is_capped_at_40_characters() {
        let mut s = named("Ab");
        s.key(Key::Ok);
        s.type_text("c\u{e4}");
        assert_eq!(s.draft(), Some("Abc\u{e4}"));
        s.key(Key::Backspace);
        s.key(Key::Backspace);
        assert_eq!(s.draft(), Some("Ab"));
        s.type_text(&"x".repeat(60));
        assert_eq!(s.draft().unwrap().chars().count(), 40);
        s.type_text("\n\t\u{7f}");
        assert_eq!(
            s.draft().unwrap().chars().count(),
            40,
            "control characters are dropped"
        );
    }

    #[test]
    fn typing_without_an_edit_does_nothing() {
        let mut s = named("Ab");
        s.type_text("zz");
        assert_eq!(s.draft(), None);
        s.key(Key::Backspace);
        assert_eq!(s.draft(), None);
    }

    #[test]
    fn save_sends_the_trimmed_draft_and_is_inert_while_it_is_empty() {
        let t0 = Instant::now();
        let mut s = named("Kitchen");
        s.key(Key::Ok);
        for _ in 0..7 {
            s.key(Key::Backspace);
        }
        assert_eq!(s.key_at(Key::Ok, t0), Act::Nothing, "empty: inert");
        s.type_text("  Den  ");
        assert_eq!(s.key_at(Key::Ok, t0), Act::SaveName("Den".into()));
        assert_eq!(s.draft(), None, "the edit is over");
        assert!(s.saved_note(at(t0, 2000)));
        assert!(s.saved_note(at(t0, 2599)));
        assert!(!s.saved_note(at(t0, 2600)), "the note lasts 2.6 s");
    }

    #[test]
    fn a_name_of_only_spaces_is_empty() {
        let mut s = named("");
        s.key(Key::Ok);
        s.type_text("   ");
        assert_eq!(s.key(Key::Ok), Act::Nothing);
    }

    #[test]
    fn back_cancels_the_edit_and_keeps_the_panel_open() {
        let mut s = named("Kitchen");
        s.key(Key::Ok);
        s.type_text("x");
        assert_eq!(s.key(Key::Back), Act::StopText);
        assert_eq!(s.draft(), None);
        assert!(s.is_open());
        assert_eq!(s.focus(), Row::Name);
        assert_eq!(
            s.key(Key::Back),
            Act::Closed,
            "a second Back closes the panel"
        );
    }

    #[test]
    fn left_and_right_switch_between_save_and_cancel_and_ok_on_cancel_cancels() {
        let mut s = named("Kitchen");
        s.key(Key::Ok);
        s.key(Key::Right);
        assert_eq!(s.focus(), Row::Cancel);
        s.key(Key::Left);
        assert_eq!(s.focus(), Row::Name);
        s.key(Key::Right);
        assert_eq!(s.key(Key::Ok), Act::StopText);
        assert_eq!(s.draft(), None);
        assert_eq!(s.focus(), Row::Name);
    }

    #[test]
    fn up_and_down_do_nothing_while_editing() {
        let mut s = named("Kitchen");
        s.key(Key::Ok);
        s.key(Key::Down);
        s.key(Key::Up);
        assert_eq!(s.focus(), Row::Name);
        assert!(s.draft().is_some());
    }

    #[test]
    fn while_editing_a_click_on_done_does_nothing_and_back_twice_closes() {
        let mut s = named("Kitchen");
        s.key(Key::Ok);
        s.pointer_pressed(Some(Row::Done));
        assert_eq!(s.pointer_released(Some(Row::Done)), Act::Nothing);
        assert!(s.draft().is_some(), "still editing, nothing saved");
        s.key(Key::Back);
        assert_eq!(s.key(Key::Back), Act::Closed);
        s.open(Instant::now());
        assert_eq!(s.draft(), None);
    }

    #[test]
    fn while_editing_the_pointer_moves_the_focus_between_save_and_cancel() {
        let mut s = named("Kitchen");
        s.key(Key::Ok);
        assert_eq!(s.focus(), Row::Name);
        s.pointer_moved(Some(Row::Cancel));
        assert_eq!(s.focus(), Row::Cancel);
        s.pointer_moved(Some(Row::Name));
        assert_eq!(s.focus(), Row::Name);
        s.pointer_moved(Some(Row::Cancel));
        s.pointer_moved(Some(Row::Done));
        assert_eq!(s.focus(), Row::Cancel, "nothing else takes the pointer");
    }

    #[test]
    fn while_editing_only_save_and_cancel_take_the_pointer() {
        let mut s = named("Kitchen");
        s.key(Key::Ok);
        for row in [
            Row::Pin,
            Row::Delay,
            Row::Less,
            Row::More,
            Row::Reaction,
            Row::ReactLess,
            Row::ReactMore,
            Row::About,
            Row::Close,
            Row::Done,
        ] {
            s.pointer_pressed(Some(row));
            assert_eq!(s.pressed(), None, "{row:?}");
            assert_eq!(s.focus(), Row::Name, "{row:?}");
        }
        s.pointer_pressed(Some(Row::Cancel));
        assert_eq!(s.pressed(), Some(Row::Cancel));
        s.pointer_pressed(Some(Row::Name));
        assert_eq!(s.pressed(), Some(Row::Name));
    }

    #[test]
    fn cancel_takes_the_pointer_only_while_editing() {
        let t0 = Instant::now();
        let mut s = named("Kitchen");
        s.pointer_moved(Some(Row::Cancel));
        assert_eq!(s.focus(), Row::Name, "no focus outside an edit");
        s.pointer_pressed(Some(Row::Cancel));
        assert_eq!(s.pressed(), None, "no press outside an edit");
        assert_eq!(s.pointer_released_at(Some(Row::Cancel), t0), Act::Nothing);
        assert_eq!(s.draft(), None);
        s.key(Key::Ok);
        s.pointer_moved(Some(Row::Cancel));
        assert_eq!(s.focus(), Row::Cancel);
        s.pointer_pressed(Some(Row::Cancel));
        assert_eq!(s.pressed(), Some(Row::Cancel));
        assert_eq!(s.pointer_released_at(Some(Row::Cancel), t0), Act::StopText);
    }

    #[test]
    fn the_name_button_by_pointer_starts_and_saves() {
        let t0 = Instant::now();
        let mut s = open();
        s.sync_name("Kitchen");
        s.pointer_pressed(Some(Row::Name));
        assert_eq!(s.pointer_released_at(Some(Row::Name), t0), Act::StartText);
        s.pointer_pressed(Some(Row::Cancel));
        assert_eq!(s.pointer_released_at(Some(Row::Cancel), t0), Act::StopText);
        s.pointer_pressed(Some(Row::Name));
        s.pointer_released_at(Some(Row::Name), t0);
        s.pointer_pressed(Some(Row::Name));
        assert_eq!(
            s.pointer_released_at(Some(Row::Name), t0),
            Act::SaveName("Kitchen".into())
        );
    }

    #[test]
    fn the_name_follows_the_daemon_except_while_editing() {
        let mut s = open();
        s.sync_name("One");
        assert_eq!(s.name(), "One");
        s.key(Key::Down);
        s.key(Key::Ok);
        s.sync_name("Two");
        assert_eq!(s.draft(), Some("One"), "the draft is not touched");
        s.key(Key::Back);
        assert_eq!(s.name(), "Two");
    }

    #[test]
    fn both_layer_timers_pause_while_editing_and_restart_after() {
        let t0 = Instant::now();
        let mut s = opened_at(t0);
        s.sync_name("Kitchen");
        s.key_at(Key::Down, t0);
        s.key_at(Key::Ok, t0);
        assert_eq!(
            s.update(secs(t0, 200)),
            Act::Nothing,
            "no timeout while the keyboard is open"
        );
        assert_eq!(s.dim(secs(t0, 200)), 0.0);
        s.key_at(Key::Back, secs(t0, 200));
        s.update(secs(t0, 210));
        assert_eq!(s.update(secs(t0, 259)), Act::Nothing);
        s.update(secs(t0, 261));
        assert!(s.dim(secs(t0, 264)) > 0.0, "60 s after the keyboard closed");
    }

    #[test]
    fn a_closed_panel_ignores_keys() {
        let mut s = Settings::default();
        assert_eq!(s.key(Key::Ok), Act::Nothing);
        assert_eq!(s.key(Key::Back), Act::Nothing);
    }
}
