//! The Settings layer's behaviour: which row has the focus, what a key does, the PIN's reveal.
//!
//! Pure model, no drawing and no I/O: a key gives back what the app should do ([`Act`]).

use crate::event::Key;

/// A row of the panel. Not all are focus targets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    Pin,
    Done,
}

/// The rows the focus walks, top to bottom; the Server row is read-only and has none. Later pieces
/// add the name, the delay, the beat reaction and About here.
pub const FOCUS_ORDER: [Row; 2] = [Row::Pin, Row::Done];

/// What a key asks the app to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    Nothing,
    /// Fetch the PIN from the daemon (it answers on loopback only).
    ReadPin,
    /// Settings closed; the dock comes back with the Settings pill focused.
    Closed,
}

#[derive(Default)]
pub struct Settings {
    open: bool,
    focus: usize,
    revealed: bool,
    pin: Option<String>,
    /// The button the pointer went down on.
    held: Option<Row>,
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
        if let Some(row) = over.filter(|_| self.open) {
            if let Some(at) = FOCUS_ORDER.iter().position(|r| *r == row) {
                self.focus = at;
            }
        }
    }

    pub fn pointer_pressed(&mut self, over: Option<Row>) {
        self.pointer_moved(over);
        self.held = over.filter(|_| self.open);
    }

    /// The button went up: over the control it went down on, that control acts.
    pub fn pointer_released(&mut self, over: Option<Row>) -> Act {
        let held = self.held.take();
        if self.open && over.is_some() && over == held {
            self.activate()
        } else {
            Act::Nothing
        }
    }

    pub fn focus(&self) -> Row {
        FOCUS_ORDER[self.focus]
    }

    /// Opens the panel with the focus on the PIN button; the PIN starts hidden.
    pub fn open(&mut self) {
        self.open = true;
        self.focus = 0;
        self.revealed = false;
    }

    /// Closes the panel. The PIN is hidden again and forgotten.
    fn close(&mut self) -> Act {
        self.open = false;
        self.held = None;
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

    pub fn key(&mut self, key: Key) -> Act {
        if !self.open {
            return Act::Nothing;
        }
        match key {
            Key::Back => self.close(),
            Key::Up => {
                self.focus = self.focus.saturating_sub(1);
                Act::Nothing
            }
            Key::Down => {
                self.focus = (self.focus + 1).min(FOCUS_ORDER.len() - 1);
                Act::Nothing
            }
            Key::Ok => self.activate(),
            _ => Act::Nothing,
        }
    }

    /// What OK, or a click, does on the focused row.
    fn activate(&mut self) -> Act {
        match self.focus() {
            Row::Done => self.close(),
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
        s.open();
        s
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
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Done);
        s.key(Key::Down);
        assert_eq!(s.focus(), Row::Done);
        s.key(Key::Up);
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
        s.open();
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
        s.key(Key::Down);
        assert_eq!(s.key(Key::Ok), Act::Closed);
        s.pin_read("9999".into());
        s.open();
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

    #[test]
    fn a_closed_panel_ignores_keys() {
        let mut s = Settings::default();
        assert_eq!(s.key(Key::Ok), Act::Nothing);
        assert_eq!(s.key(Key::Back), Act::Nothing);
    }
}
