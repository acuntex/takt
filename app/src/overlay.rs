//! The order of the layers over the playing screen: Settings, then the restart hint, then the
//! controls (the dock). Keys and the pointer are passed on here, once, to the layer they belong to.
//!
//! Pure routing on the layers' models, no I/O: what is left to do outside (send a command, start
//! the keyboard, quit) comes back as [`Effect`]s.

use std::time::Instant;

use crate::control::{self, Transport};
use crate::dock::{Do, Dock, Playing};
use crate::event::Key;
use crate::luna::Spawn;
use crate::plane::controls;
use crate::plane::layout::Layout;
use crate::restart::{self, Hint};
use crate::settings::{self, Act, Settings};
use crate::{restart_draw, sheet};

/// A layer over the playing screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layer {
    Hint,
    Settings,
    Controls,
}

/// The layer on top: Settings, then the restart hint, then the controls. A hint that comes due
/// while Settings is open waits for it to close: nothing else opens Settings over the hint, since
/// it takes every key and the pointer.
pub fn top(hint_visible: bool, settings_open: bool) -> Layer {
    if settings_open {
        Layer::Settings
    } else if hint_visible {
        Layer::Hint
    } else {
        Layer::Controls
    }
}

/// What is left to do outside the layers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// The command of a media key; the caller always sends it.
    Media(Transport),
    /// What the controls asked for (a command, a seek, quit).
    Dock(Do),
    /// What Settings asked for.
    Settings(Act),
}

/// A remote key.
pub fn key(
    key: Key,
    hint: &mut Hint,
    settings: &mut Settings,
    dock: &mut Dock,
    playing: &Playing,
    now: Instant,
    spawn: &mut dyn Spawn,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    if let Some(transport) = control::media(key) {
        effects.push(Effect::Media(transport));
        // It raises nothing: the disc on the cover shows it, and open controls stay as they are.
        if playing.active {
            dock.sent(transport, now);
        }
    }
    // The hint on top takes its keys before the dock does; Back closes only the hint.
    let layer = top(hint.visible(), settings.is_open());
    if layer == Layer::Hint && hint.key(key, now, spawn) == restart::Taken::Yes {
        return effects;
    }
    if layer == Layer::Settings {
        let act = settings.key_at(key, now);
        settings_did(act, dock, now, &mut effects);
        return effects;
    }
    let act = dock.key(key, playing, now);
    dock_did(act, settings, dock, now, &mut effects);
    effects
}

/// What the pointer did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pointer {
    Move,
    Press,
    Release,
}

/// The pointer at (`x`, `y`), on the screen's 1920 by 1080 grid.
#[allow(clippy::too_many_arguments)]
pub fn pointer(
    kind: Pointer,
    x: f32,
    y: f32,
    layout: Layout,
    hint: &mut Hint,
    settings: &mut Settings,
    dock: &mut Dock,
    playing: &Playing,
    now: Instant,
    spawn: &mut dyn Spawn,
) -> Vec<Effect> {
    let mut effects = Vec::new();
    match top(hint.visible(), settings.is_open()) {
        Layer::Hint => {
            let target = restart_draw::hit(x, y, layout);
            match kind {
                Pointer::Move => hint.pointer_moved(target),
                Pointer::Press => hint.pointer_pressed(target),
                Pointer::Release => hint.pointer_released_at(target, now, spawn),
            }
        }
        Layer::Settings => {
            let target = settings_target(settings, x, y);
            match kind {
                Pointer::Move => settings.pointer_moved(target),
                Pointer::Press => settings.pointer_pressed(target),
                Pointer::Release => {
                    let act = settings.pointer_released_at(target, now);
                    settings_did(act, dock, now, &mut effects);
                }
            }
        }
        Layer::Controls => {
            let hit = controls::hit(x, y, layout);
            match kind {
                Pointer::Move => dock.pointer_moved(hit, playing, now),
                Pointer::Press => dock.pointer_pressed(hit, playing, now),
                Pointer::Release => {
                    let act = dock.pointer_released(hit, playing, now);
                    dock_did(act, settings, dock, now, &mut effects);
                }
            }
        }
    }
    effects
}

/// The control under the pointer: the card's Close while About is up, else the panel's controls.
fn settings_target(settings: &Settings, x: f32, y: f32) -> Option<settings::Row> {
    if settings.about_open() {
        sheet::about_hit(x, y)
    } else {
        sheet::hit(x, y, settings.draft().is_some())
    }
}

/// Settings closed onto the controls, with the pill focused; anything else leaves as an effect.
fn settings_did(act: Act, dock: &mut Dock, now: Instant, effects: &mut Vec<Effect>) {
    if act == Act::Closed {
        dock.show_settings(now);
    }
    if act != Act::Nothing {
        effects.push(Effect::Settings(act));
    }
}

/// OK or a click on the pill opens Settings and closes the controls; anything else leaves as an
/// effect.
fn dock_did(
    act: Do,
    settings: &mut Settings,
    dock: &mut Dock,
    now: Instant,
    effects: &mut Vec<Effect>,
) {
    if act == Do::OpenSettings {
        settings.open(now);
        dock.close();
    } else if act != Do::Nothing {
        effects.push(Effect::Dock(act));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REST: Layout = Layout { dx: 0.0, dy: 0.0 };
    use crate::dock::Focus;
    use crate::luna::Call;
    use crate::settings::Row;

    /// Luna that never starts a call.
    struct NoLuna;
    impl Spawn for NoLuna {
        fn spawn(&mut self, _uri: &str, _payload: &str) -> Option<Box<dyn Call>> {
            None
        }
    }

    const TRACK: Playing = Playing {
        active: true,
        playing: true,
        position_ms: Some(10_000),
        duration_ms: Some(100_000),
    };
    const NO_TRACK: Playing = Playing {
        active: false,
        playing: false,
        position_ms: None,
        duration_ms: None,
    };

    /// The layers, all closed, and Luna.
    struct World {
        hint: Hint,
        settings: Settings,
        dock: Dock,
        luna: NoLuna,
        now: Instant,
    }

    impl World {
        fn new() -> Self {
            let now = Instant::now();
            World {
                hint: Hint::new(now),
                settings: Settings::default(),
                dock: Dock::new(),
                luna: NoLuna,
                now,
            }
        }

        fn show_hint(&mut self) {
            self.hint
                .tick(self.now + restart::GUARD, false, &mut self.luna);
            assert!(self.hint.visible());
        }

        fn key_with(&mut self, key: Key, playing: &Playing) -> Vec<Effect> {
            super::key(
                key,
                &mut self.hint,
                &mut self.settings,
                &mut self.dock,
                playing,
                self.now,
                &mut self.luna,
            )
        }

        fn key(&mut self, key: Key) -> Vec<Effect> {
            self.key_with(key, &TRACK)
        }

        fn pointer(&mut self, kind: Pointer, (x, y): (f32, f32), playing: &Playing) -> Vec<Effect> {
            super::pointer(
                kind,
                x,
                y,
                REST,
                &mut self.hint,
                &mut self.settings,
                &mut self.dock,
                playing,
                self.now,
                &mut self.luna,
            )
        }

        /// A press and a release at the same place.
        fn click(&mut self, at: (f32, f32), playing: &Playing) -> Vec<Effect> {
            assert_eq!(self.pointer(Pointer::Press, at, playing), []);
            self.pointer(Pointer::Release, at, playing)
        }
    }

    /// A point of the screen where `is` holds.
    fn spot(is: impl Fn(f32, f32) -> bool) -> (f32, f32) {
        (0..1080)
            .step_by(4)
            .flat_map(|y| (0..1920).step_by(4).map(move |x| (x as f32, y as f32)))
            .find(|&(x, y)| is(x, y))
            .expect("a point")
    }

    fn pill() -> (f32, f32) {
        spot(|x, y| controls::hit(x, y, REST).is_some_and(|h| h.focus == Focus::Settings))
    }

    fn play_button() -> (f32, f32) {
        spot(|x, y| controls::hit(x, y, REST).is_some_and(|h| h.focus == Focus::Play))
    }

    fn row(row: Row) -> (f32, f32) {
        spot(|x, y| sheet::hit(x, y, false) == Some(row))
    }

    #[test]
    fn top_is_settings_then_the_hint_then_the_controls() {
        assert_eq!(top(true, true), Layer::Settings);
        assert_eq!(top(true, false), Layer::Hint);
        assert_eq!(top(false, true), Layer::Settings);
        assert_eq!(top(false, false), Layer::Controls);
    }

    /// What is open over the playing screen, top first.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Thing {
        Hint,
        About,
        Edit,
        Settings,
        Controls,
    }

    #[test]
    fn back_closes_one_thing_at_a_time() {
        for hint in [false, true] {
            for controls in [false, true] {
                // About and the name edit need Settings and exclude each other.
                for inner in [
                    None,
                    Some(Thing::About),
                    Some(Thing::Edit),
                    Some(Thing::Settings),
                ] {
                    let settings = inner.is_some();
                    let case = format!("hint {hint}, controls {controls}, {inner:?}");
                    let mut w = World::new();
                    let mut open = Vec::new();
                    if controls {
                        w.dock.key(Key::Down, &TRACK, w.now);
                    }
                    if settings {
                        w.settings.open(w.now);
                    }
                    match inner {
                        Some(Thing::About) => {
                            for _ in 0..4 {
                                w.settings.key_at(Key::Down, w.now);
                            }
                            w.settings.key_at(Key::Ok, w.now);
                            assert!(w.settings.about_open(), "{case}");
                            open.push(Thing::About);
                        }
                        Some(Thing::Edit) => {
                            w.settings.key_at(Key::Down, w.now);
                            assert_eq!(w.settings.key_at(Key::Ok, w.now), Act::StartText);
                            open.push(Thing::Edit);
                        }
                        _ => {}
                    }
                    if settings {
                        open.push(Thing::Settings);
                    }
                    // The hint comes when it is due and waits for an open Settings to close.
                    if hint {
                        w.show_hint();
                        open.push(Thing::Hint);
                    }
                    // Settings closes onto the controls, with the pill focused.
                    if controls || settings {
                        open.push(Thing::Controls);
                    }
                    while !open.is_empty() {
                        let closing = open.remove(0);
                        let effects = w.key(Key::Back);
                        let want = match closing {
                            Thing::Edit => vec![Effect::Settings(Act::StopText)],
                            Thing::Settings => vec![Effect::Settings(Act::Closed)],
                            _ => vec![],
                        };
                        assert_eq!(effects, want, "{case}: closing {closing:?}");
                        assert_eq!(w.hint.visible(), open.contains(&Thing::Hint), "{case}");
                        assert_eq!(
                            w.settings.about_open(),
                            open.contains(&Thing::About),
                            "{case}"
                        );
                        assert_eq!(
                            w.settings.draft().is_some(),
                            open.contains(&Thing::Edit),
                            "{case}"
                        );
                        assert_eq!(
                            w.settings.is_open(),
                            open.contains(&Thing::Settings),
                            "{case}"
                        );
                        if !w.settings.is_open() {
                            assert_eq!(
                                w.dock.visible(),
                                open.contains(&Thing::Controls),
                                "{case}: after {closing:?}"
                            );
                        }
                    }
                    assert_eq!(w.key(Key::Back), [Effect::Dock(Do::Quit)], "{case}");
                }
            }
        }
    }

    #[test]
    fn a_media_key_sends_its_command_and_raises_nothing() {
        // (a track, Settings open)
        for (track, settings) in [(true, false), (false, false), (true, true)] {
            let case = format!("track {track}, settings {settings}");
            let mut w = World::new();
            if settings {
                w.settings.open(w.now);
            }
            let playing = if track { TRACK } else { NO_TRACK };
            let effects = w.key_with(Key::Next, &playing);
            assert_eq!(effects, [Effect::Media(Transport::Next)], "{case}");
            assert!(!w.dock.visible(), "{case}: only the disc shows");
            let shown = w.dock.last_sent().map(|(transport, _)| transport);
            assert_eq!(shown, track.then_some(Transport::Next), "{case}");
            assert_eq!(w.settings.is_open(), settings, "{case}: Settings stays");
        }
    }

    #[test]
    fn open_controls_stay_open_through_a_media_key_and_wait_anew() {
        let mut w = World::new();
        w.key(Key::Ok);
        w.key(Key::Right);
        assert!(w.dock.visible());
        let later = w.now + std::time::Duration::from_secs(5);
        w.now = later;
        w.key(Key::Pause);
        assert!(w.dock.visible(), "it stays open");
        assert_eq!(w.dock.focus(), Focus::Next, "the focus stays where it was");
        w.dock.tick(later + std::time::Duration::from_millis(5_900));
        assert!(w.dock.visible(), "its six seconds began again");
    }

    #[test]
    fn the_hint_waits_while_settings_is_open() {
        let mut w = World::new();
        w.settings.open(w.now);
        w.show_hint();
        let focus = w.settings.focus();
        assert_eq!(w.key(Key::Down), []);
        assert_ne!(w.settings.focus(), focus, "the key went to Settings");
        assert_eq!(w.key(Key::Right), []);
        assert_eq!(
            w.hint.shown().focus,
            restart::Button::Reboot,
            "not to the hint"
        );
        // The pointer where the hint's buttons stand reaches Settings, never the hint.
        let not_now = spot(|x, y| restart_draw::hit(x, y, REST) == Some(restart::Button::NotNow));
        w.pointer(Pointer::Move, not_now, &NO_TRACK);
        assert_eq!(w.hint.shown().focus, restart::Button::Reboot);
        assert_eq!(w.key(Key::Back), [Effect::Settings(Act::Closed)]);
        assert_eq!(top(w.hint.visible(), w.settings.is_open()), Layer::Hint);
        assert_eq!(w.key(Key::Back), []);
        assert!(!w.hint.visible(), "then the hint is on top");
    }

    #[test]
    fn a_media_key_goes_on_to_the_layers_without_acting_there() {
        let mut w = World::new();
        w.show_hint();
        assert_eq!(w.key(Key::Pause), [Effect::Media(Transport::Pause)]);
        assert!(w.hint.visible(), "the hint does not take it");
    }

    #[test]
    fn open_settings_is_handled_here() {
        let mut w = World::new();
        // Without a track a raised dock starts on the pill.
        assert_eq!(w.key_with(Key::Left, &NO_TRACK), []);
        assert_eq!(w.dock.focus(), Focus::Settings);
        assert_eq!(w.key_with(Key::Ok, &NO_TRACK), []);
        assert!(w.settings.is_open());
        assert!(!w.dock.visible());
    }

    #[test]
    fn a_dock_command_leaves_as_an_effect() {
        let mut w = World::new();
        assert_eq!(w.key(Key::Left), []);
        assert_eq!(w.dock.focus(), Focus::Play);
        assert_eq!(
            w.key(Key::Ok),
            [Effect::Dock(Do::Transport(Transport::Pause))]
        );
    }

    #[test]
    fn the_pointer_goes_to_the_layer_on_top() {
        // On the controls: a release on the pill opens Settings and closes them.
        let mut w = World::new();
        assert_eq!(w.pointer(Pointer::Move, pill(), &NO_TRACK), []);
        assert!(w.dock.visible());
        assert_eq!(w.click(pill(), &NO_TRACK), []);
        assert!(w.settings.is_open());
        assert!(!w.dock.visible());

        // With the hint up the same moves go to the hint.
        let mut w = World::new();
        w.show_hint();
        assert_eq!(w.pointer(Pointer::Move, pill(), &NO_TRACK), []);
        assert_eq!(w.click(pill(), &NO_TRACK), []);
        assert!(!w.settings.is_open() && !w.dock.visible());
        let not_now = spot(|x, y| restart_draw::hit(x, y, REST) == Some(restart::Button::NotNow));
        assert_eq!(w.click(not_now, &NO_TRACK), []);
        assert!(!w.hint.visible(), "Not now closed it");

        // Over Settings: Done closes it onto the controls.
        let mut w = World::new();
        w.settings.open(w.now);
        let below_done = (pill().0, controls::ROW_Y);
        assert_eq!(w.click(below_done, &TRACK), []);
        assert!(w.settings.is_open(), "the pill is behind Settings");
        assert_eq!(
            w.click(row(Row::Done), &TRACK),
            [Effect::Settings(Act::Closed)]
        );
        assert!(!w.settings.is_open());
        assert!(w.dock.visible() && w.dock.focus() == Focus::Settings);

        // A command of the controls.
        let mut w = World::new();
        w.pointer(Pointer::Move, play_button(), &TRACK);
        let effects = w.click(play_button(), &TRACK);
        assert_eq!(effects, [Effect::Dock(Do::Transport(Transport::Pause))]);
    }

    #[test]
    fn over_settings_the_pointer_focuses_and_presses_the_rows() {
        let mut w = World::new();
        w.settings.open(w.now);
        w.pointer(Pointer::Move, row(Row::Done), &TRACK);
        assert_eq!(w.settings.focus(), Row::Done);
        w.pointer(Pointer::Press, row(Row::Pin), &TRACK);
        assert_eq!(w.settings.focus(), Row::Pin);
        assert_eq!(w.settings.pressed(), Some(Row::Pin));
    }

    #[test]
    fn with_the_card_up_only_its_close_button_takes_the_pointer() {
        let mut w = World::new();
        w.settings.open(w.now);
        w.pointer(Pointer::Move, row(Row::About), &TRACK);
        assert_eq!(w.click(row(Row::About), &TRACK), []);
        assert!(w.settings.about_open());
        let close = spot(|x, y| sheet::about_hit(x, y) == Some(Row::Close));
        assert_eq!(w.click(close, &TRACK), []);
        assert!(!w.settings.about_open() && w.settings.is_open());
    }

    #[test]
    fn a_release_over_a_control_that_was_not_pressed_does_nothing() {
        let mut w = World::new();
        w.pointer(Pointer::Move, pill(), &NO_TRACK);
        assert_eq!(w.pointer(Pointer::Release, pill(), &NO_TRACK), []);
        assert!(!w.settings.is_open());
        w.settings.open(w.now);
        assert_eq!(w.pointer(Pointer::Release, row(Row::Done), &TRACK), []);
        assert!(w.settings.is_open());
        let mut w = World::new();
        w.show_hint();
        let not_now = spot(|x, y| restart_draw::hit(x, y, REST) == Some(restart::Button::NotNow));
        assert_eq!(w.pointer(Pointer::Release, not_now, &TRACK), []);
        assert!(w.hint.visible());
    }
}
