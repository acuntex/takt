//! A still: one frame saved as a PNG instead of the running screen, for the pictures of the docs and
//! the comparisons. Read from these switches once at the start; without `TAKT_SHOT` the app runs as
//! on the TV.
//!
//! - `TAKT_SHOT=<path>`: save one frame there and end.
//! - `TAKT_SHOT_SPLASH_MS=<ms>`: the splash at that time on a fixed clock, without waiting (it
//!   ends at 1800).
//! - `TAKT_SHOT_ICON=<side>`: the app icon of that side, drawn 4 times as large in the top left
//!   (`scripts/app-splash.py --square` makes the icon of it).
//! - `TAKT_SHOT_MIN_MS=<ms>`: hold the still back that long; a change before it does not count.
//! - `TAKT_SHOT_AFTER_MS=<ms>`: the animations that far in.
//! - `TAKT_SHOT_QUIET_S=<s>`: the screen that many seconds without input; a pause of 600 s or
//!   more rests dimmed.
//! - `TAKT_SHOT_RESTART=ready|rebooting|failed|stalled`: the restart hint at once, or the screen
//!   after its "Not now".
//! - `TAKT_SHOT_SHAPES=1`: the sheet of flat shapes (`sheet_draw`) instead of the screen, to judge
//!   their edges.
//! - `TAKT_SHOT_CIRCLE=<share>`: shapes, text and a picture in two colours cut by the track change's
//!   circle (`sheet_draw::circle`), its radius that share of the full one, instead of the screen.
//! - `TAKT_DOCK=play|prev|next|settings|seek|seek+<n>`: the controls with the focus there; `seek+<n>`
//!   steps the seek forward n times (10 s each).
//! - `TAKT_POINTER=<x>,<y>`: the pointer there, as a hover would (with a track only).
//! - `TAKT_SETTINGS=pin|reveal|name|longname|delay|reaction|about|done|dim`: the settings sheet
//!   with the focus on that row; `reveal` shows a PIN, `name` and `longname` edit the name, `about`
//!   opens About and `dim` shows the sheet dimmed.
//! - `TAKT_VOLUME=<0-100>|muted`: the volume chip.
//! - `TAKT_SENT=play|pause|next|prev`: the disc on the cover after that command.
//! - `TAKT_SESSION=<dir>`: the screen at a moment of a recorded session (see `session`), without a
//!   daemon; the other `TAKT_SHOT_*`, `TAKT_DOCK`, `TAKT_POINTER`, `TAKT_SETTINGS`, `TAKT_VOLUME`
//!   and `TAKT_SENT` switches have no effect.
//! - `TAKT_SESSION_AT=<s>`: that moment, in seconds from the recording's start.
//! - `TAKT_SESSION_TO=<s>`: a series up to that second (without it): `<name>-0000.png` and on,
//!   beside `TAKT_SHOT`. Without it there is one picture, at `TAKT_SHOT` itself.
//! - `TAKT_SESSION_FPS=<n>`: the series' frames a second, 30 without it.
//! - `TAKT_SESSION_SPLASH=1`: the splash starts at `TAKT_SESSION_AT`, as at the app's launch.
//! - `TAKT_SHOT=-` with a session: the frames go to stdout as raw RGBA, top row first.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::control::Transport;
use crate::dock::{Dock, Playing};
use crate::event::Key;
use crate::plane::controls;
use crate::plane::stage::Stage;
use crate::session::Span;
use crate::settings::{Row, Settings, FOCUS_ORDER};
use crate::{restart, screen};

/// How long before the still a `TAKT_SENT` command was sent: its disc stands at its full size.
const SENT_AGO_MS: u64 = 400;

/// What the `TAKT_*` switches ask for. Read once at the start.
pub struct Still {
    pub path: PathBuf,
    pub splash_ms: Option<f32>,
    pub icon: Option<f32>,
    min_ms: u64,
    after_ms: u64,
    quiet_s: Option<f32>,
    restart: Option<String>,
    shapes: bool,
    circle: Option<f32>,
    dock: Option<String>,
    pointer: Option<(f32, f32)>,
    settings: Option<String>,
    volume: Option<String>,
    sent: Option<String>,
    /// `TAKT_SESSION_SPLASH`.
    splash: bool,
    /// `TAKT_SESSION`, `_AT`, `_TO` and `_FPS` as given.
    session: [Option<String>; 4],
}

/// The names `TAKT_SETTINGS` takes for a row, and that row.
const ROWS: [(&str, Row); 8] = [
    ("pin", Row::Pin),
    ("reveal", Row::Pin),
    ("name", Row::Name),
    ("longname", Row::Name),
    ("delay", Row::Delay),
    ("reaction", Row::Reaction),
    ("about", Row::About),
    ("done", Row::Done),
];

/// How long a screenshot waits for the daemon's artwork before it takes what it has.
const SHOT_WAIT: Duration = Duration::from_secs(3);
impl Still {
    /// `None` without `TAKT_SHOT`. `get` gives a switch's value: the environment's, or a test's.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let path = PathBuf::from(get("TAKT_SHOT")?);
        let number = |name: &str| get(name).and_then(|v| v.parse::<u64>().ok());
        let float = |name: &str| get(name).and_then(|v| v.parse::<f32>().ok());
        Some(Self {
            path,
            splash_ms: float("TAKT_SHOT_SPLASH_MS"),
            icon: float("TAKT_SHOT_ICON"),
            min_ms: number("TAKT_SHOT_MIN_MS").unwrap_or(0),
            after_ms: number("TAKT_SHOT_AFTER_MS").unwrap_or(0),
            quiet_s: float("TAKT_SHOT_QUIET_S"),
            restart: get("TAKT_SHOT_RESTART"),
            shapes: get("TAKT_SHOT_SHAPES").is_some(),
            circle: float("TAKT_SHOT_CIRCLE"),
            dock: get("TAKT_DOCK"),
            pointer: get("TAKT_POINTER")
                .and_then(|v| v.split_once(',').map(|(x, y)| (x.to_owned(), y.to_owned())))
                .and_then(|(x, y)| {
                    Some((x.trim().parse::<f32>().ok()?, y.trim().parse::<f32>().ok()?))
                }),
            settings: get("TAKT_SETTINGS"),
            volume: get("TAKT_VOLUME"),
            sent: get("TAKT_SENT"),
            session: ["", "_AT", "_TO", "_FPS"].map(|part| get(&format!("TAKT_SESSION{part}"))),
            splash: get("TAKT_SESSION_SPLASH").is_some(),
        })
    }

    /// The recording and the frames to draw of it; `None` without `TAKT_SESSION`. A switch that
    /// is no number, a series that does not run forward or a frame rate of 0 is an error.
    pub fn session(&self) -> Result<Option<(PathBuf, Span)>, String> {
        let [dir, at, to, fps] = &self.session;
        let Some(dir) = dir else {
            return Ok(None);
        };
        let seconds = |name: &str, value: &Option<String>| match value {
            None => Ok(None),
            Some(v) => v
                .trim()
                .parse::<f64>()
                .ok()
                .filter(|s| s.is_finite() && *s >= 0.0)
                .map(Some)
                .ok_or_else(|| format!("{name}={v:?} is no number of seconds")),
        };
        let from = seconds("TAKT_SESSION_AT", at)?
            .ok_or("TAKT_SESSION_AT is missing: the second to draw")?;
        let to = match seconds("TAKT_SESSION_TO", to)? {
            None => from,
            Some(to) if to > from => to,
            Some(to) => {
                return Err(format!(
                    "TAKT_SESSION_TO={to} is not after TAKT_SESSION_AT={from}"
                ))
            }
        };
        let fps = match fps {
            None => 30,
            Some(v) => v
                .trim()
                .parse::<u32>()
                .ok()
                .filter(|fps| *fps > 0)
                .ok_or_else(|| format!("TAKT_SESSION_FPS={v:?} is no frame rate above 0"))?,
        };
        Ok(Some((PathBuf::from(dir), Span { from, to, fps })))
    }

    /// Where frame `n` of a session is saved: `TAKT_SHOT` for one still, `<name>-0000.png` and on
    /// beside it for a series.
    pub fn frame_path(&self, n: u32) -> PathBuf {
        if self.session[2].is_none() {
            return self.path.clone();
        }
        let stem = self.path.file_stem().unwrap_or_default().to_string_lossy();
        let ext = self
            .path
            .extension()
            .map_or("png".into(), |e| e.to_string_lossy());
        self.path.with_file_name(format!("{stem}-{n:04}.{ext}"))
    }

    /// Whether a session begins with the splash.
    pub fn splash(&self) -> bool {
        self.splash
    }

    /// Whether a session's frames go to stdout instead of files.
    pub fn piped(&self) -> bool {
        self.path.as_os_str() == "-"
    }

    /// Whether the sheet of flat shapes is wanted instead of the screen.
    pub fn shapes(&self) -> bool {
        self.shapes
    }

    /// The share of the full radius, when the sheet of the colour circle is wanted.
    pub fn circle(&self) -> Option<f32> {
        self.circle
    }

    pub fn restart(&self) -> Option<restart::View> {
        let what = self.restart.as_deref().filter(|what| *what != "stalled")?;
        Some(restart::View {
            focus: restart::Button::Reboot,
            held: None,
            pending: what == "rebooting",
            failed: what == "failed",
        })
    }

    /// Whether the screen after "Not now" is wanted.
    pub fn stalled(&self) -> bool {
        self.restart.as_deref() == Some("stalled")
    }

    /// Level and mute of the chip.
    pub fn volume(&self) -> Option<(u8, bool)> {
        self.volume.as_ref().map(|what| match what.parse::<u8>() {
            Ok(level) => (level.min(100), false),
            Err(_) => (30, what == "muted"),
        })
    }

    /// The time to draw, or `None` to wait on.
    pub fn due(&self, now: Instant, began: Instant, heard: bool) -> Option<Instant> {
        // A still waits for what the daemon has to say, but not forever; TAKT_SHOT_MIN_MS keeps it
        // back, e.g. until a lost link shows as offline.
        let waited = now.saturating_duration_since(began);
        let shot_min = Duration::from_millis(self.min_ms);
        let at = (heard && waited >= shot_min).then_some(now);
        let at = at.or_else(|| (waited >= SHOT_WAIT.max(shot_min)).then_some(now))?;
        // TAKT_SHOT_AFTER_MS shows the animations that far in.
        Some(at + Duration::from_millis(self.after_ms))
    }

    /// Puts dock, Settings and the stage's rest into the wanted state; returns how far dock and
    /// Settings are open.
    pub fn pose(
        &self,
        at: Instant,
        view: &screen::View,
        playing: &Playing,
        dock: &mut Dock,
        settings: &mut Settings,
        plane: &mut Stage,
    ) -> (f32, f32) {
        let mut dock_amount = 0.0;
        // TAKT_SENT=<command> shows its disc on the cover, at its full size.
        let sent = match self.sent.as_deref() {
            Some("play") => Some(Transport::Play),
            Some("pause") => Some(Transport::Pause),
            Some("next") => Some(Transport::Next),
            Some("prev") => Some(Transport::Prev),
            _ => None,
        };
        if let Some(transport) = sent.filter(|_| playing.active) {
            dock.sent(transport, at - Duration::from_millis(SENT_AGO_MS));
        }
        if let Some(focus) = &self.dock {
            show_dock_for_shot(dock, focus, playing, at);
            dock_amount = 1.0;
        }
        // TAKT_POINTER=x,y puts the pointer there, as a hover would.
        if let Some((x, y)) = self.pointer.filter(|_| playing.active) {
            dock.pointer_moved(controls::hit(x, y, plane.layout()), playing, at);
            dock_amount = 1.0;
        }
        // TAKT_SHOT_QUIET_S=n shows the screen n seconds without input.
        if let Some(secs) = self.quiet_s {
            plane.quiet_for(secs, view.mode);
        }
        if let Some(what) = &self.settings {
            settings.open(if what == "dim" {
                at - Duration::from_secs(70)
            } else {
                at
            });
            if what == "dim" {
                settings.update(at - Duration::from_secs(2));
            }
            // The focus walks down to the row, as the remote's Down would.
            if let Some((_, row)) = ROWS.iter().find(|(name, _)| name == what) {
                for _ in 0..FOCUS_ORDER.len() {
                    if settings.focus() == *row {
                        break;
                    }
                    settings.key_at(Key::Down, at);
                }
            }
            match what.as_str() {
                "reveal" => {
                    settings.key_at(Key::Ok, at);
                }
                "name" => {
                    settings.key_at(Key::Ok, at);
                    settings.type_text("s");
                }
                "longname" => {
                    settings.key_at(Key::Ok, at);
                    settings.type_text(&"W".repeat(40));
                }
                "about" => {
                    // The card has been up for a second.
                    settings.key_at(Key::Ok, at - Duration::from_secs(1));
                }
                _ => {}
            }
            if what == "reveal" {
                settings.pin_read("4821".to_owned());
            }
            dock.close();
            dock_amount = 0.0;
        }
        let behind = if settings.is_open() { 1.0 } else { 0.0 };
        (dock_amount, behind)
    }
}

/// Opens the dock with the focus on `focus` for a screenshot.
fn show_dock_for_shot(dock: &mut Dock, focus: &str, playing: &Playing, now: Instant) {
    // A stray pointer event at start may have raised it already: start from a hidden dock.
    dock.close();
    dock.key(Key::Down, playing, now);
    match focus {
        "prev" => {
            dock.key(Key::Left, playing, now);
        }
        "next" => {
            dock.key(Key::Right, playing, now);
        }
        "settings" => {
            dock.key(Key::Right, playing, now);
            dock.key(Key::Right, playing, now);
        }
        seek if seek.starts_with("seek") => {
            dock.key(Key::Up, playing, now);
            let steps = seek
                .strip_prefix("seek+")
                .and_then(|n| n.parse().ok())
                .unwrap_or(0);
            for _ in 0..steps {
                dock.key(Key::Right, playing, now);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::Focus;
    use crate::plane::stage::Stage;
    use crate::screen::Mode;

    fn still(switches: &[(&str, &str)]) -> Option<Still> {
        let switches: Vec<(String, String)> = switches
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Still::read(move |name| {
            switches
                .iter()
                .find(|(k, _)| k == name)
                .map(|(_, v)| v.clone())
        })
    }

    fn shot(switches: &[(&str, &str)]) -> Still {
        let mut all = vec![("TAKT_SHOT", "still.png")];
        all.extend_from_slice(switches);
        still(&all).expect("a still")
    }

    fn ms(at: Instant, ms: u64) -> Instant {
        at + Duration::from_millis(ms)
    }

    fn track() -> Playing {
        Playing {
            active: true,
            playing: true,
            position_ms: Some(10_000),
            duration_ms: Some(200_000),
        }
    }

    /// What a posed still leaves behind, and when it is drawn.
    struct Posed {
        at: Instant,
        dock: Dock,
        settings: Settings,
        plane: Stage,
        amounts: (f32, f32),
    }

    fn posed(switches: &[(&str, &str)], playing: &Playing) -> Posed {
        posed_in(
            switches,
            playing,
            crate::screen::Screen::new().view(Instant::now()).mode,
        )
    }

    fn posed_in(switches: &[(&str, &str)], playing: &Playing, mode: Mode) -> Posed {
        let at = Instant::now() + Duration::from_secs(100);
        let mut view = crate::screen::Screen::new().view(at);
        view.mode = mode;
        let (mut dock, mut settings) = (Dock::new(), Settings::default());
        let mut plane = Stage::new(at);
        let amounts = shot(switches).pose(at, &view, playing, &mut dock, &mut settings, &mut plane);
        Posed {
            at,
            dock,
            settings,
            plane,
            amounts,
        }
    }

    #[test]
    fn without_a_path_there_is_no_still() {
        assert!(still(&[]).is_none());
        assert!(still(&[("TAKT_DOCK", "play"), ("TAKT_SHOT_MIN_MS", "600")]).is_none());
        assert_eq!(shot(&[]).path, PathBuf::from("still.png"));
    }

    #[test]
    fn a_still_waits_for_the_artwork_but_not_for_ever() {
        let began = Instant::now();
        let plain = shot(&[]);
        assert_eq!(plain.due(ms(began, 2_900), began, false), None);
        assert_eq!(
            plain.due(ms(began, 3_000), began, false),
            Some(ms(began, 3_000))
        );
        assert_eq!(plain.due(began, began, true), Some(began));
        let held = shot(&[("TAKT_SHOT_MIN_MS", "5000")]);
        assert_eq!(held.due(ms(began, 4_900), began, true), None);
        assert_eq!(
            held.due(ms(began, 5_000), began, true),
            Some(ms(began, 5_000))
        );
    }

    #[test]
    fn the_time_after_is_added_to_any_still() {
        let began = Instant::now();
        let after = shot(&[("TAKT_SHOT_AFTER_MS", "300")]);
        assert_eq!(after.due(began, began, true), Some(ms(began, 300)));
        assert_eq!(
            after.due(ms(began, 3_000), began, false),
            Some(ms(began, 3_300))
        );
    }

    #[test]
    fn settings_focuses_the_row_it_names() {
        for (name, row) in [
            ("pin", Row::Pin),
            ("delay", Row::Delay),
            ("reaction", Row::Reaction),
            ("about", Row::About),
            ("done", Row::Done),
        ] {
            let Posed { settings, .. } = posed(&[("TAKT_SETTINGS", name)], &track());
            assert!(settings.is_open(), "{name}");
            assert_eq!(settings.focus(), row, "{name}");
        }
        let Posed { settings, .. } = posed(&[("TAKT_SETTINGS", "name")], &track());
        assert_eq!(settings.focus(), Row::Name);
        assert!(settings.draft().is_some_and(|d| d.ends_with('s')));
        let Posed { settings, .. } = posed(&[("TAKT_SETTINGS", "longname")], &track());
        assert!(settings.draft().is_some_and(|d| d.ends_with('W')));
        let Posed { at, settings, .. } = posed(&[("TAKT_SETTINGS", "about")], &track());
        assert!(settings.about_open());
        assert_eq!(settings.about_amount(at), 1.0, "the card has come in");
    }

    #[test]
    fn every_row_of_the_focus_order_has_a_name() {
        for row in FOCUS_ORDER {
            let named = ROWS.iter().find(|(_, r)| *r == row);
            let (name, _) = named.unwrap_or_else(|| panic!("{row:?} has no name"));
            let Posed { settings, .. } = posed(&[("TAKT_SETTINGS", name)], &track());
            assert_eq!(settings.focus(), row, "{name}");
        }
    }

    #[test]
    fn reveal_shows_a_pin_and_dim_is_dimmed() {
        let Posed { settings, .. } = posed(&[("TAKT_SETTINGS", "reveal")], &track());
        assert_eq!(settings.shown_pin(), Some("4821"));
        let Posed { at, settings, .. } = posed(&[("TAKT_SETTINGS", "dim")], &track());
        assert!(settings.dim(at) > 0.0);
    }

    #[test]
    fn settings_closes_the_dock() {
        let Posed { dock, amounts, .. } =
            posed(&[("TAKT_DOCK", "play"), ("TAKT_SETTINGS", "pin")], &track());
        assert_eq!(amounts, (0.0, 1.0));
        assert!(!dock.visible());
    }

    #[test]
    fn a_sent_still_shows_its_command_and_raises_nothing() {
        let Posed { dock, at, .. } = posed(&[("TAKT_SENT", "next")], &track());
        let (transport, since) = dock.last_sent().expect("sent");
        assert_eq!(transport, Transport::Next);
        let age = at.saturating_duration_since(since).as_secs_f32() * 1000.0;
        assert_eq!(
            crate::plane::controls::shown(age, crate::plane::controls::DISC_MS),
            1.0
        );
        assert!(!dock.visible());
        for (name, sent) in [
            ("play", Transport::Play),
            ("pause", Transport::Pause),
            ("prev", Transport::Prev),
        ] {
            let Posed { dock, .. } = posed(&[("TAKT_SENT", name)], &track());
            assert_eq!(dock.last_sent().map(|(t, _)| t), Some(sent), "{name}");
        }
    }

    #[test]
    fn a_seek_still_steps_as_far_as_it_names() {
        let Posed { dock, .. } = posed(&[("TAKT_DOCK", "seek+3")], &track());
        assert_eq!(dock.focus(), Focus::Seek);
        assert_eq!(dock.seek_target(), Some(40_000));
        let Posed { dock, .. } = posed(&[("TAKT_DOCK", "seek")], &track());
        assert_eq!(dock.seek_target(), None);
    }

    #[test]
    fn the_dock_has_the_focus_it_names() {
        for (name, focus) in [
            ("play", Focus::Play),
            ("prev", Focus::Prev),
            ("next", Focus::Next),
            ("settings", Focus::Settings),
            ("seek", Focus::Seek),
        ] {
            let Posed { dock, amounts, .. } = posed(&[("TAKT_DOCK", name)], &track());
            assert_eq!(dock.focus(), focus, "{name}");
            assert_eq!(amounts, (1.0, 0.0), "{name}");
        }
        let Posed { dock, amounts, .. } = posed(&[("TAKT_POINTER", "960, 900")], &track());
        assert!(dock.visible());
        assert_eq!(amounts, (1.0, 0.0));
        let nothing = Playing {
            active: false,
            ..track()
        };
        let Posed { dock, amounts, .. } = posed(&[("TAKT_POINTER", "960, 900")], &nothing);
        assert!(!dock.visible());
        assert_eq!(amounts, (0.0, 0.0));
    }

    #[test]
    fn a_series_is_numbered_beside_the_still_and_one_still_is_the_still() {
        let one = shot(&[("TAKT_SESSION", "rec"), ("TAKT_SESSION_AT", "3")]);
        assert_eq!(one.frame_path(0), PathBuf::from("still.png"));
        let series = still(&[
            ("TAKT_SHOT", "out/moment.png"),
            ("TAKT_SESSION", "rec"),
            ("TAKT_SESSION_AT", "3"),
            ("TAKT_SESSION_TO", "4"),
        ])
        .expect("a still");
        assert_eq!(series.frame_path(0), PathBuf::from("out/moment-0000.png"));
        assert_eq!(series.frame_path(149), PathBuf::from("out/moment-0149.png"));
    }

    #[test]
    fn a_session_may_start_with_the_splash_and_pipe_its_frames() {
        let plain = shot(&[]);
        assert!(!plain.splash() && !plain.piped());
        assert!(shot(&[("TAKT_SESSION_SPLASH", "1")]).splash());
        assert!(still(&[("TAKT_SHOT", "-")]).expect("a still").piped());
    }

    #[test]
    fn the_shape_sheet_is_asked_for_by_its_switch() {
        assert!(shot(&[("TAKT_SHOT_SHAPES", "1")]).shapes());
        assert!(!shot(&[]).shapes());
    }

    #[test]
    fn the_circle_sheet_is_asked_for_with_its_share() {
        assert_eq!(shot(&[("TAKT_SHOT_CIRCLE", "0.5")]).circle(), Some(0.5));
        assert_eq!(shot(&[("TAKT_SHOT_CIRCLE", "1")]).circle(), Some(1.0));
        assert_eq!(shot(&[("TAKT_SHOT_CIRCLE", "half")]).circle(), None);
        assert_eq!(shot(&[]).circle(), None);
    }

    #[test]
    fn the_chip_takes_a_level_or_muted() {
        let chip = |what| shot(&[("TAKT_VOLUME", what)]).volume();
        assert_eq!(chip("42"), Some((42, false)));
        assert_eq!(chip("250"), Some((100, false)));
        assert_eq!(chip("muted"), Some((30, true)));
        assert_eq!(shot(&[]).volume(), None);
    }

    #[test]
    fn after_not_now_is_asked_for_without_a_hint() {
        let stalled = shot(&[("TAKT_SHOT_RESTART", "stalled")]);
        assert!(stalled.stalled() && stalled.restart().is_none());
        assert!(!shot(&[("TAKT_SHOT_RESTART", "ready")]).stalled());
        let rebooting = shot(&[("TAKT_SHOT_RESTART", "rebooting")]).restart();
        assert!(rebooting.is_some_and(|v| v.pending && !v.failed));
    }

    #[test]
    fn the_restart_hint_is_shown_ready_or_failed() {
        let hint = |what| shot(&[("TAKT_SHOT_RESTART", what)]).restart();
        let ready = hint("ready").expect("the hint");
        assert_eq!(ready.focus, restart::Button::Reboot);
        assert!(!ready.failed && !ready.pending);
        assert!(hint("failed").expect("the hint").failed);
        assert!(shot(&[]).restart().is_none());
    }

    #[test]
    fn a_still_without_input_on_a_pause_is_asleep() {
        use crate::plane::dim::LONG_PAUSE;
        let asleep =
            |switches: &[(&str, &str)], mode| posed_in(switches, &track(), mode).plane.asleep();
        let ten = LONG_PAUSE.to_string();
        assert!(asleep(&[("TAKT_SHOT_QUIET_S", &ten)], Mode::Paused));
        assert!(!asleep(&[("TAKT_SHOT_QUIET_S", "5")], Mode::Paused));
        assert!(!asleep(&[], Mode::Paused));
        assert!(!asleep(&[("TAKT_SHOT_QUIET_S", &ten)], Mode::Playing));
    }
}
