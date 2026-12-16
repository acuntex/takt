//! A still: one frame saved as a PNG instead of the running screen, for the pictures of the docs and
//! the comparisons. Read from these switches once at the start; without `TAKT_SHOT` the app runs as
//! on the TV.
//!
//! - `TAKT_SHOT=<path>`: save one frame there and end.
//! - `TAKT_SHOT_INTRO_MS=<ms>`: the intro at that time on a fixed clock, without waiting.
//! - `TAKT_SHOT_FLIGHT_MS=<ms>`: the intro's flight that long after the landing.
//! - `TAKT_SHOT_AT_MS=<ms>`: wait for a track change and show the frame that long into it.
//! - `TAKT_SHOT_MIN_MS=<ms>`: hold the still back that long; a change before it does not count.
//! - `TAKT_SHOT_AFTER_MS=<ms>`: the animations that far in (the empty screens fade in).
//! - `TAKT_SHOT_IDLE_S=<s>`: the screen that many seconds without input (idle after 30 or 15).
//! - `TAKT_SHOT_RESTART=ready|failed`: the restart hint at once.
//! - `TAKT_SHOT_SHAPES=1`: the sheet of flat shapes (`sheet_draw`) instead of the screen, to judge
//!   their edges.
//! - `TAKT_SHOT_CIRCLE=<share>`: shapes, text and a picture in two colours cut by the track change's
//!   circle (`sheet_draw::circle`), its radius that share of the full one, instead of the screen.
//! - `TAKT_DOCK=play|prev|next|settings|seek`: the dock with the focus there.
//! - `TAKT_POINTER=<x>,<y>`: the pointer there, as a hover would (with a track only).
//! - `TAKT_SETTINGS=pin|reveal|name|longname|delay|reaction|about|done|dim`: the Settings panel
//!   with the focus on that row; `reveal` shows a PIN, `name` and `longname` edit the name, `about`
//!   opens the card and `dim` shows the panel dimmed.
//! - `TAKT_VOLUME=<0-100>|muted`: the volume chip.
//! - `TAKT_SESSION=<dir>`: the screen at a moment of a recorded session (see `session`), without a
//!   daemon; the other `TAKT_SHOT_*`, `TAKT_DOCK`, `TAKT_POINTER`, `TAKT_SETTINGS` and `TAKT_VOLUME`
//!   switches have no effect.
//! - `TAKT_SESSION_AT=<s>`: that moment, in seconds from the recording's start.
//! - `TAKT_SESSION_TO=<s>`: a series up to that second (without it): `<name>-0000.png` and on,
//!   beside `TAKT_SHOT`. Without it there is one picture, at `TAKT_SHOT` itself.
//! - `TAKT_SESSION_FPS=<n>`: the series' frames a second, 30 without it.
//! - `TAKT_SESSION_FIGURE=1`: the new screen's figure alone on its stage instead of the screen.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::dock::{Do, Dock, Playing};
use crate::event::Key;
use crate::session::Span;
use crate::settings::{Row, Settings, FOCUS_ORDER};
use crate::{dock_draw, idle, restart, screen};

/// What the `TAKT_*` switches ask for. Read once at the start.
pub struct Still {
    pub path: PathBuf,
    pub intro_ms: Option<f32>,
    pub flight_ms: Option<f32>,
    at_ms: Option<u64>,
    min_ms: u64,
    after_ms: u64,
    idle_s: Option<f32>,
    restart: Option<String>,
    shapes: bool,
    circle: Option<f32>,
    dock: Option<String>,
    pointer: Option<(f32, f32)>,
    settings: Option<String>,
    volume: Option<String>,
    /// `TAKT_SESSION`, `_AT`, `_TO` and `_FPS` as given.
    session: [Option<String>; 4],
    figure: bool,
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
/// How long a still of a change waits for one: a change in the fake daemon's cycle comes after a
/// few seconds.
const CHANGE_WAIT: Duration = Duration::from_secs(15);

impl Still {
    /// `None` without `TAKT_SHOT`. `get` gives a switch's value: the environment's, or a test's.
    pub fn read(get: impl Fn(&str) -> Option<String>) -> Option<Self> {
        let path = PathBuf::from(get("TAKT_SHOT")?);
        let number = |name: &str| get(name).and_then(|v| v.parse::<u64>().ok());
        let float = |name: &str| get(name).and_then(|v| v.parse::<f32>().ok());
        Some(Self {
            path,
            intro_ms: float("TAKT_SHOT_INTRO_MS"),
            flight_ms: float("TAKT_SHOT_FLIGHT_MS"),
            at_ms: number("TAKT_SHOT_AT_MS"),
            min_ms: number("TAKT_SHOT_MIN_MS").unwrap_or(0),
            after_ms: number("TAKT_SHOT_AFTER_MS").unwrap_or(0),
            idle_s: float("TAKT_SHOT_IDLE_S"),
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
            session: ["", "_AT", "_TO", "_FPS"].map(|part| get(&format!("TAKT_SESSION{part}"))),
            figure: get("TAKT_SESSION_FIGURE").is_some(),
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

    /// Whether a session shows the figure alone.
    pub fn figure(&self) -> bool {
        self.figure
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

    /// Whether the sheet of flat shapes is wanted instead of the screen.
    pub fn shapes(&self) -> bool {
        self.shapes
    }

    /// The share of the full radius, when the sheet of the colour circle is wanted.
    pub fn circle(&self) -> Option<f32> {
        self.circle
    }

    pub fn restart(&self) -> Option<restart::View> {
        self.restart.as_ref().map(|what| restart::View {
            focus: restart::Button::Reboot,
            held: None,
            pending: false,
            failed: what == "failed",
        })
    }

    /// Level and mute of the chip.
    pub fn volume(&self) -> Option<(u8, bool)> {
        self.volume.as_ref().map(|what| match what.parse::<u8>() {
            Ok(level) => (level.min(100), false),
            Err(_) => (30, what == "muted"),
        })
    }

    /// The time to draw, or `None` to wait on. `change` is when the running transition began.
    pub fn due(
        &self,
        now: Instant,
        began: Instant,
        heard: bool,
        change: Option<Instant>,
    ) -> Option<Instant> {
        // A still waits for what the daemon has to say, but not forever; with TAKT_SHOT_AT_MS it
        // waits for a track change and shows the frame that long into it.
        let waited = now.saturating_duration_since(began);
        let shot_min = Duration::from_millis(self.min_ms);
        let at = match self.at_ms {
            Some(ms) => change
                // TAKT_SHOT_MIN_MS skips the changes before it (the first screen's own).
                .filter(|since| since.saturating_duration_since(began) >= shot_min)
                .map(|since| since + Duration::from_millis(ms)),
            // TAKT_SHOT_MIN_MS keeps the shot back, e.g. until a lost link shows as offline.
            None => (heard && change.is_none() && waited >= shot_min).then_some(now),
        };
        let shot_wait = if self.at_ms.is_some() {
            CHANGE_WAIT
        } else {
            Duration::ZERO
        };
        let at =
            at.or_else(|| (waited >= SHOT_WAIT.max(shot_wait).max(shot_min)).then_some(now))?;
        // TAKT_SHOT_AFTER_MS shows the animations that far in (the empty screens fade in).
        Some(at + Duration::from_millis(self.after_ms))
    }

    /// Puts dock, Settings and idle into the wanted state; returns how far dock and Settings are open.
    pub fn pose(
        &self,
        at: Instant,
        view: &screen::View,
        playing: &Playing,
        dock: &mut Dock,
        settings: &mut Settings,
        idle: &mut idle::Idle,
    ) -> (f32, f32) {
        let mut dock_amount = 0.0;
        if let Some(focus) = &self.dock {
            show_dock_for_shot(dock, focus, playing, at);
            dock_amount = 1.0;
        }
        // TAKT_POINTER=x,y puts the pointer there, as a hover would.
        if let Some((x, y)) = self.pointer.filter(|_| playing.active) {
            dock.pointer_moved(dock_draw::hit(x, y), playing, at);
            dock_amount = 1.0;
        }
        // TAKT_SHOT_IDLE_S=n shows the screen n seconds without input (idle after 30 or 15).
        if let Some(secs) = self.idle_s {
            let began = at - Duration::from_secs_f32(secs);
            *idle = idle::Idle::new(began);
            idle.update(at, idle::Kind::of(view));
            // A still frame has no history: the block drifts for those seconds in 20 ms steps,
            // and the last one ends at the time of the still.
            let steps = (secs * 50.0).ceil() as u64;
            for step in 1..steps {
                idle.dance(began + Duration::from_millis(step * 20), 0.0, 0.5);
            }
            idle.dance(at, 0.0, 0.5);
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
        "prev" => dock.key(Key::Left, playing, now),
        "next" => dock.key(Key::Right, playing, now),
        "settings" => {
            dock.key(Key::Right, playing, now);
            dock.key(Key::Right, playing, now)
        }
        "seek" => dock.key(Key::Up, playing, now),
        _ => Do::Nothing,
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dock::Focus;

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
        idle: idle::Idle,
        amounts: (f32, f32),
    }

    fn posed(switches: &[(&str, &str)], playing: &Playing) -> Posed {
        let at = Instant::now() + Duration::from_secs(100);
        let view = crate::screen::Screen::new().view(at);
        let (mut dock, mut settings) = (Dock::new(), Settings::default());
        let mut idle = idle::Idle::new(at);
        let amounts = shot(switches).pose(at, &view, playing, &mut dock, &mut settings, &mut idle);
        Posed {
            at,
            dock,
            settings,
            idle,
            amounts,
        }
    }

    #[test]
    fn a_session_shows_the_figure_alone_only_when_asked() {
        assert!(!shot(&[("TAKT_SESSION", "dir")]).figure());
        assert!(shot(&[("TAKT_SESSION", "dir"), ("TAKT_SESSION_FIGURE", "1")]).figure());
    }

    #[test]
    fn without_a_path_there_is_no_still() {
        assert!(still(&[]).is_none());
        assert!(still(&[("TAKT_DOCK", "play"), ("TAKT_SHOT_AT_MS", "600")]).is_none());
        assert_eq!(shot(&[]).path, PathBuf::from("still.png"));
    }

    #[test]
    fn a_still_waits_for_the_artwork_but_not_for_ever() {
        let began = Instant::now();
        let plain = shot(&[]);
        assert_eq!(plain.due(ms(began, 2_900), began, false, None), None);
        assert_eq!(
            plain.due(ms(began, 3_000), began, false, None),
            Some(ms(began, 3_000))
        );
        assert_eq!(plain.due(began, began, true, None), Some(began));
        // Not while a transition runs: the still shows the settled screen.
        let t = ms(began, 50);
        assert_eq!(plain.due(ms(began, 100), began, true, Some(t)), None);
        let held = shot(&[("TAKT_SHOT_MIN_MS", "5000")]);
        assert_eq!(held.due(ms(began, 4_900), began, true, None), None);
        assert_eq!(
            held.due(ms(began, 5_000), began, true, None),
            Some(ms(began, 5_000))
        );
    }

    #[test]
    fn a_still_of_a_change_is_dated_from_its_start() {
        let began = Instant::now();
        let change = shot(&[("TAKT_SHOT_AT_MS", "600")]);
        let t = ms(began, 4_000);
        assert_eq!(
            change.due(ms(began, 4_100), began, true, Some(t)),
            Some(ms(t, 600))
        );
        // Without a change it waits, even with the artwork there, up to 15 s.
        assert_eq!(change.due(ms(began, 14_900), began, true, None), None);
        assert_eq!(
            change.due(ms(began, 15_000), began, true, None),
            Some(ms(began, 15_000))
        );
        // The first screen's own change, before TAKT_SHOT_MIN_MS, does not count.
        let later = shot(&[("TAKT_SHOT_AT_MS", "600"), ("TAKT_SHOT_MIN_MS", "2000")]);
        let early = ms(began, 1_000);
        assert_eq!(later.due(ms(began, 1_200), began, true, Some(early)), None);
        let t = ms(began, 2_000);
        assert_eq!(
            later.due(ms(began, 2_100), began, true, Some(t)),
            Some(ms(t, 600))
        );
    }

    #[test]
    fn the_time_after_is_added_to_any_still() {
        let began = Instant::now();
        let after = shot(&[("TAKT_SHOT_AFTER_MS", "300")]);
        assert_eq!(after.due(began, began, true, None), Some(ms(began, 300)));
        assert_eq!(
            after.due(ms(began, 3_000), began, false, None),
            Some(ms(began, 3_300))
        );
        let change = shot(&[("TAKT_SHOT_AT_MS", "600"), ("TAKT_SHOT_AFTER_MS", "300")]);
        let t = ms(began, 4_000);
        assert_eq!(
            change.due(ms(began, 4_100), began, true, Some(t)),
            Some(ms(t, 900))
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
    fn the_restart_hint_is_shown_ready_or_failed() {
        let hint = |what| shot(&[("TAKT_SHOT_RESTART", what)]).restart();
        let ready = hint("ready").expect("the hint");
        assert_eq!(ready.focus, restart::Button::Reboot);
        assert!(!ready.failed && !ready.pending);
        assert!(hint("failed").expect("the hint").failed);
        assert!(shot(&[]).restart().is_none());
    }

    #[test]
    fn a_still_without_input_is_idle_and_has_drifted() {
        let look = |secs| {
            let Posed { at, idle, .. } = posed(&[("TAKT_SHOT_IDLE_S", secs)], &track());
            let view = crate::screen::Screen::new().view(at);
            (idle.is_idle(), idle.look(at, idle::Kind::of(&view)))
        };
        assert!(!posed(&[], &track()).idle.is_idle());
        assert!(!look("5").0);
        let (idle, early) = look("40");
        assert!(idle);
        let (_, late) = look("60");
        assert_ne!((early.dx, early.dy), (late.dx, late.dy));
        // The same place as after 40 s of frames, 20 ms apart.
        let began = Instant::now();
        let view = crate::screen::Screen::new().view(began);
        let at = ms(began, 40_000);
        let mut run = idle::Idle::new(began);
        run.update(at, idle::Kind::of(&view));
        for step in 1..=2_000 {
            run.dance(ms(began, step * 20), 0.0, 0.5);
        }
        let want = run.look(at, idle::Kind::of(&view));
        let off = (early.dx - want.dx).hypot(early.dy - want.dy);
        assert!(off < 0.5, "{off} px beside the run of frames");
    }
}
