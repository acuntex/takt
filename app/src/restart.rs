//! The restart hint: when the native app has run the Channel setup and the daemon stays silent, the
//! screen asks for one restart. Pure state; `main` feeds the clock and the keys, `plane` and
//! `restart_draw` draw it.
//!
//! The setup runs at the start and again after 5 s and 12 s while the daemon is silent (on a fresh
//! install the hub may not have loaded the app's role at the first run). After 30 s of silence the
//! hint shows. It goes the moment the daemon answers, and never returns in the same session.

use std::time::{Duration, Instant};

use crate::event::Key;
use crate::luna::{self, Call, Reply, Spawn};

/// Silence after the start before the hint shows.
pub const GUARD: Duration = Duration::from_secs(30);
/// Without a reply by then, the reboot call counts as failed.
pub const REPLY_WITHIN: Duration = Duration::from_secs(10);
/// When the setup runs, from the start. A run can take a few seconds, so two may overlap; the
/// script is idempotent.
const SETUP_AT: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_secs(5),
    Duration::from_secs(12),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Reboot,
    NotNow,
}

/// Whether the hint took a key.
#[derive(Debug, PartialEq, Eq)]
pub enum Taken {
    No,
    Yes,
}

/// What the screen draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct View {
    pub focus: Button,
    pub held: Option<Button>,
    /// The reboot call is out; the first button reads "Rebooting…".
    pub pending: bool,
    /// The last reboot call failed; the note shows.
    pub failed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    /// Before the guard has run out.
    Quiet,
    Shown,
    /// "Not now" or Back.
    Closed,
    /// The daemon answered: nothing more to do this session.
    Gone,
}

struct Reboot {
    call: Box<dyn Call>,
    since: Instant,
    /// The service said yes; the TV is going down, so there is no timeout any more.
    done: bool,
}

pub struct Hint {
    started: Instant,
    stage: Stage,
    focus: Button,
    held: Option<Button>,
    failed: bool,
    reboot: Option<Reboot>,
    /// Setup calls whose reply is still out; dropping one ends it.
    setups: Vec<Box<dyn Call>>,
    setups_run: usize,
}

impl Hint {
    pub fn new(now: Instant) -> Self {
        Hint {
            started: now,
            stage: Stage::Quiet,
            focus: Button::Reboot,
            held: None,
            failed: false,
            reboot: None,
            setups: Vec::new(),
            setups_run: 0,
        }
    }

    /// Every frame: `online` is whether the daemon has answered (now or ever, for the hint it
    /// makes no difference once it has).
    pub fn tick(&mut self, now: Instant, online: bool, spawn: &mut dyn Spawn) {
        // A setup in flight finishes even when the daemon answers meanwhile.
        self.setups.retain_mut(|call| call.poll().is_none());
        let elapsed = now.saturating_duration_since(self.started);
        // The first run belongs to every start (an update from 0.1.1 has a daemon that answers
        // at once); the retries only to a daemon that stays silent.
        for due in &SETUP_AT[self.setups_run..] {
            let retry = !online && self.stage != Stage::Gone;
            if elapsed < *due || !(self.setups_run == 0 || retry) {
                break;
            }
            self.setups_run += 1;
            if let Some(call) = spawn.spawn(luna::EXEC_URI, &luna::setup_payload()) {
                self.setups.push(call);
            }
        }
        if online {
            self.stage = Stage::Gone;
            self.reboot = None;
            self.held = None;
            return;
        }
        if self.stage == Stage::Gone {
            return;
        }
        if self.stage == Stage::Quiet && elapsed >= GUARD {
            self.stage = Stage::Shown;
        }
        if let Some(reboot) = &mut self.reboot {
            if !reboot.done {
                match reboot.call.poll() {
                    Some(Reply::Done) => reboot.done = true,
                    Some(Reply::Failed) => self.fail(),
                    None if now.saturating_duration_since(reboot.since) >= REPLY_WITHIN => {
                        self.fail()
                    }
                    None => {}
                }
            }
        }
    }

    fn fail(&mut self) {
        self.reboot = None;
        self.failed = true;
        self.focus = Button::Reboot;
    }

    pub fn visible(&self) -> bool {
        self.stage == Stage::Shown
    }

    /// After "Not now" the waiting screen's hint line changes.
    pub fn waiting_line_changed(&self) -> bool {
        self.stage == Stage::Closed
    }

    pub fn shown(&self) -> View {
        View {
            focus: self.focus,
            held: self.held,
            pending: self.reboot.is_some(),
            failed: self.failed && self.reboot.is_none(),
        }
    }

    pub fn key(&mut self, key: Key, now: Instant, spawn: &mut dyn Spawn) -> Taken {
        if !self.visible() {
            return Taken::No;
        }
        match key {
            Key::Left => self.focus = Button::Reboot,
            Key::Right => self.focus = Button::NotNow,
            Key::Up | Key::Down => {}
            Key::Ok => self.activate(self.focus, now, spawn),
            Key::Back => self.activate(Button::NotNow, now, spawn),
            _ => return Taken::No,
        }
        Taken::Yes
    }

    pub fn pointer_moved(&mut self, over: Option<Button>) {
        if let Some(button) = over.filter(|_| self.visible()) {
            self.focus = button;
        }
    }

    pub fn pointer_pressed(&mut self, over: Option<Button>) {
        self.pointer_moved(over);
        self.held = over.filter(|_| self.visible());
    }

    /// The button went up: over the button it went down on, that button acts.
    pub fn pointer_released_at(
        &mut self,
        over: Option<Button>,
        now: Instant,
        spawn: &mut dyn Spawn,
    ) {
        let held = self.held.take();
        if self.visible() && over.is_some() && over == held {
            self.activate(over.unwrap_or(Button::NotNow), now, spawn);
        }
    }

    fn activate(&mut self, button: Button, now: Instant, spawn: &mut dyn Spawn) {
        match button {
            Button::NotNow => {
                self.stage = Stage::Closed;
                self.held = None;
            }
            Button::Reboot if self.reboot.is_some() => {}
            Button::Reboot => {
                self.failed = false;
                match spawn.spawn(luna::REBOOT_URI, "{}") {
                    Some(call) => {
                        self.reboot = Some(Reboot {
                            call,
                            since: now,
                            done: false,
                        })
                    }
                    None => self.failed = true,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::rc::Rc;

    type Slot = Rc<RefCell<Option<Reply>>>;

    struct Pending(Slot);
    impl Call for Pending {
        fn poll(&mut self) -> Option<Reply> {
            *self.0.borrow()
        }
    }

    /// Records every call; answers are set from the outside.
    #[derive(Default)]
    struct Fake {
        calls: Vec<(String, String)>,
        slots: Vec<Slot>,
        refuse: bool,
    }
    impl Spawn for Fake {
        fn spawn(&mut self, uri: &str, payload: &str) -> Option<Box<dyn Call>> {
            if self.refuse {
                return None;
            }
            self.calls.push((uri.to_owned(), payload.to_owned()));
            let slot: Slot = Rc::default();
            self.slots.push(slot.clone());
            Some(Box::new(Pending(slot)))
        }
    }
    impl Fake {
        fn execs(&self) -> usize {
            self.calls.iter().filter(|c| c.0 == luna::EXEC_URI).count()
        }
        fn reboots(&self) -> usize {
            self.calls
                .iter()
                .filter(|c| c.0 == luna::REBOOT_URI)
                .count()
        }
        fn answer_last(&self, reply: Reply) {
            *self.slots.last().unwrap().borrow_mut() = Some(reply);
        }
    }

    fn secs(t0: Instant, s: u64) -> Instant {
        t0 + Duration::from_secs(s)
    }

    /// A hint that has been silent for the guard time and shows.
    fn shown(t0: Instant, fake: &mut Fake) -> Hint {
        let mut hint = Hint::new(t0);
        hint.tick(secs(t0, 31), false, fake);
        assert!(hint.visible());
        hint
    }

    #[test]
    fn setup_runs_at_start_and_again_at_5_and_12_seconds_while_silent() {
        let t0 = Instant::now();
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(t0, false, &mut fake);
        assert_eq!(fake.execs(), 1);
        assert_eq!(fake.calls[0].1, luna::setup_payload());
        hint.tick(secs(t0, 4), false, &mut fake);
        assert_eq!(fake.execs(), 1, "not yet");
        hint.tick(secs(t0, 5), false, &mut fake);
        assert_eq!(fake.execs(), 2);
        hint.tick(secs(t0, 11), false, &mut fake);
        assert_eq!(fake.execs(), 2);
        hint.tick(secs(t0, 12), false, &mut fake);
        hint.tick(secs(t0, 20), false, &mut fake);
        assert_eq!(fake.execs(), 3, "three runs and no more");
    }

    #[test]
    fn setup_does_not_repeat_once_the_daemon_answers() {
        let t0 = Instant::now();
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(t0, false, &mut fake);
        hint.tick(secs(t0, 2), true, &mut fake);
        hint.tick(secs(t0, 6), true, &mut fake);
        hint.tick(secs(t0, 13), true, &mut fake);
        assert_eq!(fake.execs(), 1);
    }

    #[test]
    fn an_answering_daemon_at_the_start_still_gets_the_first_setup_and_no_retries() {
        let t0 = Instant::now();
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(t0, true, &mut fake);
        hint.tick(secs(t0, 6), true, &mut fake);
        hint.tick(secs(t0, 13), true, &mut fake);
        assert_eq!(
            fake.execs(),
            1,
            "an update from 0.1.1 refreshes the setup too"
        );
        assert!(!hint.visible());
    }

    #[test]
    fn a_setup_in_flight_is_not_cut_short_when_the_daemon_answers() {
        let t0 = Instant::now();
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(t0, true, &mut fake);
        assert_eq!(hint.setups.len(), 1, "still waiting for its reply");
        fake.answer_last(Reply::Done);
        hint.tick(secs(t0, 1), true, &mut fake);
        assert!(hint.setups.is_empty(), "dropped once answered");
    }

    #[test]
    fn retries_need_a_silent_daemon_that_never_answered() {
        let t0 = Instant::now();
        // First seen at 13 s and already answering: one setup, not three.
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(secs(t0, 13), true, &mut fake);
        assert_eq!(fake.execs(), 1);
        // Answered once, link gone later: no retries either.
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(t0, true, &mut fake);
        hint.tick(secs(t0, 6), false, &mut fake);
        hint.tick(secs(t0, 13), false, &mut fake);
        assert_eq!(fake.execs(), 1);
    }

    #[test]
    fn a_hint_that_has_not_failed_shows_no_failure_note() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        assert!(!hint.shown().failed && !hint.shown().pending);
        // After a failed reboot and a retry the note is gone while the call runs, and back when
        // it fails again.
        hint.key(Key::Ok, secs(t0, 32), &mut fake);
        fake.answer_last(Reply::Failed);
        hint.tick(secs(t0, 33), false, &mut fake);
        assert!(hint.shown().failed);
        hint.key(Key::Ok, secs(t0, 34), &mut fake);
        assert!(!hint.shown().failed);
    }

    #[test]
    fn left_moves_the_focus_back_to_reboot_and_the_hint_takes_the_key() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        let now = secs(t0, 32);
        assert_eq!(hint.key(Key::Right, now, &mut fake), Taken::Yes);
        assert_eq!(hint.shown().focus, Button::NotNow);
        assert_eq!(hint.key(Key::Left, now, &mut fake), Taken::Yes);
        assert_eq!(hint.shown().focus, Button::Reboot);
    }

    #[test]
    fn a_failed_spawn_changes_nothing() {
        let t0 = Instant::now();
        let mut fake = Fake {
            refuse: true,
            ..Fake::default()
        };
        let mut hint = Hint::new(t0);
        hint.tick(t0, false, &mut fake);
        hint.tick(secs(t0, 31), false, &mut fake);
        assert!(hint.visible(), "the hint still comes");
        assert_eq!(hint.key(Key::Ok, secs(t0, 32), &mut fake), Taken::Yes);
        assert!(hint.shown().failed, "a reboot that cannot start says so");
        assert!(!hint.shown().pending);
    }

    #[test]
    fn the_hint_shows_30_seconds_after_start_without_status() {
        let t0 = Instant::now();
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(secs(t0, 29), false, &mut fake);
        assert!(!hint.visible());
        hint.tick(secs(t0, 30), false, &mut fake);
        assert!(hint.visible());
    }

    #[test]
    fn a_link_that_was_up_never_shows_it() {
        let t0 = Instant::now();
        let (mut hint, mut fake) = (Hint::new(t0), Fake::default());
        hint.tick(secs(t0, 1), true, &mut fake);
        hint.tick(secs(t0, 60), false, &mut fake);
        assert!(!hint.visible());
    }

    #[test]
    fn the_default_focus_is_reboot_and_left_right_do_not_wrap() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        let now = secs(t0, 32);
        assert_eq!(hint.shown().focus, Button::Reboot);
        hint.key(Key::Left, now, &mut fake);
        assert_eq!(hint.shown().focus, Button::Reboot);
        hint.key(Key::Right, now, &mut fake);
        assert_eq!(hint.shown().focus, Button::NotNow);
        hint.key(Key::Right, now, &mut fake);
        assert_eq!(hint.shown().focus, Button::NotNow);
        assert_eq!(hint.key(Key::Up, now, &mut fake), Taken::Yes);
        assert_eq!(hint.key(Key::Down, now, &mut fake), Taken::Yes);
        assert_eq!(hint.shown().focus, Button::NotNow);
        assert_eq!(
            hint.key(Key::Play, now, &mut fake),
            Taken::No,
            "media keys pass"
        );
    }

    #[test]
    fn ok_on_reboot_sends_reboot_and_shows_pending() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        hint.key(Key::Ok, secs(t0, 32), &mut fake);
        assert_eq!(fake.reboots(), 1);
        assert!(hint.shown().pending && !hint.shown().failed);
    }

    #[test]
    fn ok_while_pending_is_ignored_but_not_now_still_works() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        let now = secs(t0, 32);
        hint.key(Key::Ok, now, &mut fake);
        hint.key(Key::Ok, now, &mut fake);
        assert_eq!(fake.reboots(), 1, "the second OK does nothing");
        hint.key(Key::Right, now, &mut fake);
        hint.key(Key::Ok, now, &mut fake);
        assert!(!hint.visible(), "Not now closes it");
    }

    #[test]
    fn a_done_reply_stays_pending() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        hint.key(Key::Ok, secs(t0, 32), &mut fake);
        fake.answer_last(Reply::Done);
        hint.tick(secs(t0, 33), false, &mut fake);
        hint.tick(secs(t0, 120), false, &mut fake);
        assert!(
            hint.shown().pending && !hint.shown().failed,
            "the TV is going down"
        );
    }

    #[test]
    fn an_error_reply_or_ten_seconds_without_one_brings_the_buttons_back_with_the_failure_note() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        hint.key(Key::Ok, secs(t0, 32), &mut fake);
        fake.answer_last(Reply::Failed);
        hint.tick(secs(t0, 33), false, &mut fake);
        assert!(!hint.shown().pending && hint.shown().failed);
        assert_eq!(hint.shown().focus, Button::Reboot);

        // Silence: not yet failed at 9 s, failed at 10 s.
        let mut quiet = shown(t0, &mut fake);
        quiet.key(Key::Ok, secs(t0, 40), &mut fake);
        quiet.tick(secs(t0, 49), false, &mut fake);
        assert!(quiet.shown().pending);
        quiet.tick(secs(t0, 50), false, &mut fake);
        assert!(!quiet.shown().pending && quiet.shown().failed);
    }

    #[test]
    fn a_retry_sends_again() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        hint.key(Key::Ok, secs(t0, 32), &mut fake);
        fake.answer_last(Reply::Failed);
        hint.tick(secs(t0, 33), false, &mut fake);
        hint.key(Key::Ok, secs(t0, 34), &mut fake);
        assert_eq!(fake.reboots(), 2);
        assert!(
            hint.shown().pending && !hint.shown().failed,
            "the note goes while it runs"
        );
    }

    #[test]
    fn back_is_not_now_and_the_hint_does_not_return() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        assert!(!hint.waiting_line_changed());
        assert_eq!(hint.key(Key::Back, secs(t0, 32), &mut fake), Taken::Yes);
        assert!(!hint.visible() && hint.waiting_line_changed());
        hint.tick(secs(t0, 300), false, &mut fake);
        assert!(!hint.visible(), "no repeat this session");
        assert_eq!(
            hint.key(Key::Back, secs(t0, 301), &mut fake),
            Taken::No,
            "Back reaches the app again"
        );
    }

    #[test]
    fn the_daemon_answering_ends_the_hint_in_every_state() {
        let t0 = Instant::now();
        // Showing.
        let mut fake = Fake::default();
        let mut hint = shown(t0, &mut fake);
        hint.tick(secs(t0, 33), true, &mut fake);
        assert!(!hint.visible());
        hint.tick(secs(t0, 34), false, &mut fake);
        assert!(!hint.visible(), "and it never returns");
        // After Not now.
        let mut hint = shown(t0, &mut fake);
        hint.key(Key::Back, secs(t0, 32), &mut fake);
        hint.tick(secs(t0, 33), true, &mut fake);
        assert!(
            !hint.waiting_line_changed(),
            "the daemon is back, the line is moot"
        );
        // While rebooting.
        let mut hint = shown(t0, &mut fake);
        hint.key(Key::Ok, secs(t0, 32), &mut fake);
        hint.tick(secs(t0, 33), true, &mut fake);
        assert!(!hint.visible() && !hint.shown().pending);
    }

    #[test]
    fn a_press_on_one_button_released_on_another_does_nothing() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        let now = secs(t0, 32);
        hint.pointer_pressed(Some(Button::Reboot));
        assert_eq!(hint.shown().held, Some(Button::Reboot));
        hint.pointer_released_at(Some(Button::NotNow), now, &mut fake);
        assert_eq!(fake.reboots(), 0);
        assert!(hint.visible());
        hint.pointer_pressed(Some(Button::Reboot));
        hint.pointer_released_at(None, now, &mut fake);
        assert_eq!(fake.reboots(), 0);
        hint.pointer_pressed(Some(Button::Reboot));
        hint.pointer_released_at(Some(Button::Reboot), now, &mut fake);
        assert_eq!(fake.reboots(), 1);
    }

    #[test]
    fn the_pointer_moves_the_focus_and_leaving_keeps_it() {
        let (t0, mut fake) = (Instant::now(), Fake::default());
        let mut hint = shown(t0, &mut fake);
        hint.pointer_moved(Some(Button::NotNow));
        assert_eq!(hint.shown().focus, Button::NotNow);
        hint.pointer_moved(None);
        assert_eq!(hint.shown().focus, Button::NotNow);
    }
}
