//! A recorded session played on a clock of its own: the lines `scripts/viz/record.js` writes go
//! into a [`Screen`] at their own times, and the caller steps the clock. No thread, no GL call
//! and no `Instant::now()`: the same recording and steps give the same views every time.
//!
//! A recording is a directory with `events.jsonl`, one `{"t": <ms>, "name": ..., "data": ...}`
//! per line (`t` on any clock), and the covers beside it as `cover-<artwork_revision>.png` or
//! `.jpg`; a revision without a file has no cover.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bar::Place;
use crate::client::Event;
use crate::music::Facts;
use crate::plane::stage::Stage;
use crate::screen::{Screen, View};
use crate::status::Status;
use crate::{pixels, progress, viz};

/// One line of a recording; `t_ms` counts from its first line, `number` is its line in the file
/// (from 1), for the errors.
pub struct Line {
    pub t_ms: f64,
    pub name: String,
    pub data: serde_json::Value,
    pub number: usize,
}

/// The lines of a recording, in their order. A line that is no JSON object with a `t` and a
/// `name` is skipped. The only reader of the format.
pub fn lines(text: &str) -> Vec<Line> {
    let mut first = None;
    text.lines()
        .enumerate()
        .filter_map(|(i, line)| {
            let mut value: serde_json::Value = serde_json::from_str(line).ok()?;
            let t = value["t"].as_f64()?;
            let name = value["name"].as_str()?.to_owned();
            let first = *first.get_or_insert(t);
            Some(Line {
                t_ms: t - first,
                name,
                data: value["data"].take(),
                number: i + 1,
            })
        })
        .collect()
}

/// The longest step between two frames: the loop's 60 Hz.
const STEP_MS: f64 = 1000.0 / 60.0;
/// What a float of a few seconds may be off by.
const SLACK: f64 = 1e-9;

/// Which frames to draw, in seconds from the recording's start: `fps` frames a second from `from`
/// up to `to` (the frame at `to` is not one of them); one frame at `from` when `to` is `from`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Span {
    pub from: f64,
    pub to: f64,
    pub fps: u32,
}

impl Span {
    /// How many frames there are.
    pub fn frames(&self) -> u32 {
        if self.to <= self.from {
            return 1;
        }
        // A span shorter than one frame still has its first one.
        (((self.to - self.from) * f64::from(self.fps) - SLACK).ceil() as u32).max(1)
    }

    /// When frame `n` is, in ms from the recording's start.
    pub fn frame_ms(&self, n: u32) -> f64 {
        self.from * 1000.0 + f64::from(n) * 1000.0 / f64::from(self.fps)
    }

    /// Every step of the run in ms, from the recording's start, and the number of the frame to
    /// save at it. At least 60 steps a second; a step falls exactly on each frame.
    pub fn steps(&self) -> impl Iterator<Item = (f64, Option<u32>)> {
        let mut out = vec![(0.0, None)];
        let mut at = 0.0;
        for n in 0..self.frames() {
            let frame = self.frame_ms(n);
            let gap = frame - at;
            let parts = (gap / STEP_MS - SLACK).ceil().max(0.0) as u32;
            if parts == 0 {
                // A frame at the very start: the first step is it.
                if let Some(last) = out.last_mut() {
                    last.1 = Some(n);
                }
                continue;
            }
            for i in 1..parts {
                out.push((at + gap * f64::from(i) / f64::from(parts), None));
            }
            out.push((frame, Some(n)));
            at = frame;
        }
        out.into_iter()
    }

    /// Whether the span lies inside a recording of `seconds`.
    pub fn within(&self, seconds: f64) -> Result<(), String> {
        for (name, at) in [("TAKT_SESSION_AT", self.from), ("TAKT_SESSION_TO", self.to)] {
            if at > seconds {
                return Err(format!(
                    "{name}={at} lies past the recording's end at {seconds} s"
                ));
            }
        }
        Ok(())
    }
}

/// A recording on its way into a screen.
pub struct Player {
    base: Instant,
    /// The lines still to come.
    events: VecDeque<Line>,
    /// The time of the recording's last line.
    end_ms: f64,
    dir: PathBuf,
    screen: Screen,
    line: progress::Line,
    /// Whether the first status has come (it brings `Event::Online`).
    online: bool,
    /// The artwork revision of the last status.
    revision: Option<u64>,
}

impl Player {
    /// Reads `<dir>/events.jsonl`; the recording's start is `base`.
    pub fn open(dir: &Path, base: Instant) -> Result<Self, String> {
        let path = dir.join("events.jsonl");
        let text = std::fs::read_to_string(&path)
            .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        Self::of(&text, dir, base)
    }

    /// The recording in `text`, with its covers in `dir`.
    fn of(text: &str, dir: &Path, base: Instant) -> Result<Self, String> {
        let events = lines(text);
        if events.is_empty() {
            return Err("the recording has no events".to_owned());
        }
        Ok(Self {
            base,
            end_ms: events.last().map_or(0.0, |e| e.t_ms),
            events: events.into(),
            dir: dir.to_owned(),
            screen: Screen::starting(base),
            line: progress::Line::default(),
            online: false,
            revision: None,
        })
    }

    /// How long the recording is: the time of its last line.
    pub fn seconds(&self) -> f64 {
        self.end_ms / 1000.0
    }

    /// The moment `ms` after the recording's start.
    pub fn at(&self, ms: f64) -> Instant {
        self.base + Duration::from_secs_f64(ms.max(0.0) / 1000.0)
    }

    /// Applies what is due by `now`, each line at its own time, and gives the view with its
    /// progress line.
    pub fn view(&mut self, now: Instant) -> Result<View, String> {
        while let Some(line) = self.events.pop_front() {
            let at = self.at(line.t_ms);
            if at > now {
                self.events.push_front(line);
                break;
            }
            match line.name.as_str() {
                "status" => {
                    let status: Status = serde_json::from_value(line.data.clone())
                        .map_err(|e| format!("line {}: unreadable status: {e}", line.number))?;
                    if !std::mem::replace(&mut self.online, true) {
                        self.screen.apply(Event::Online, at);
                    }
                    let revision = status.artwork_revision;
                    self.screen.apply(Event::Status(Box::new(status)), at);
                    if self.revision.replace(revision) != Some(revision) {
                        let artwork = cover(&self.dir, revision);
                        self.screen.apply(artwork, at);
                    }
                }
                "viz" => {
                    let batch = viz::Batch::parse(&line.data.to_string(), at)
                        .map_err(|e| format!("line {}: unreadable viz: {e}", line.number))?;
                    self.screen.apply(Event::Viz(Box::new(batch)), at);
                }
                _ => {}
            }
        }
        let mut view = self.screen.view(now);
        self.line.apply(&mut view, now);
        Ok(view)
    }

    /// Takes what is due of the music at `now`.
    pub fn listen(&mut self, now: Instant, playing: bool) {
        self.screen.listen(now, playing);
    }

    /// What is known about the music since the last `listen`, and the place of its newest beat.
    pub fn facts(&self) -> Option<(Facts, Option<Place>)> {
        self.screen.facts()
    }
}

/// A recording played into a screen and a stage, step by step.
pub struct Session {
    pub player: Player,
    pub plane: Stage,
    /// From when the stage is stepped; before that the recording is only read.
    begins_ms: f64,
}

impl Session {
    /// With `splash` the stage starts its splash at the span's first frame, as the app does at its
    /// launch into a song that already plays.
    pub fn new(player: Player, span: Span, splash: bool) -> Self {
        let begins_ms = if splash { span.from * 1000.0 } else { 0.0 };
        let start = player.at(begins_ms);
        let plane = if splash {
            Stage::with_splash(start)
        } else {
            // The drift counts from the recording's start, so a still is the same each time.
            Stage::new(start)
        };
        Self {
            player,
            plane,
            begins_ms,
        }
    }

    /// On to `ms` after the recording's start. `prepare` gets the stage before it is stepped, to
    /// put the view's pictures on it.
    pub fn advance(
        &mut self,
        ms: f64,
        prepare: impl FnOnce(&mut Stage, &View) -> Result<(), String>,
    ) -> Result<View, String> {
        let now = self.player.at(ms);
        let view = self.player.view(now)?;
        if ms >= self.begins_ms {
            prepare(&mut self.plane, &view)?;
        }
        self.player.listen(now, view.playing);
        if ms >= self.begins_ms {
            self.plane.step(now, &view, self.player.facts());
        }
        Ok(view)
    }
}

/// The artwork of `revision`: the bytes of `cover-<revision>.png` or `.jpg` in `dir`, decoded, or
/// none.
fn cover(dir: &Path, revision: u64) -> Event {
    let image = ["png", "jpg"]
        .iter()
        .find_map(|ext| std::fs::read(dir.join(format!("cover-{revision}.{ext}"))).ok());
    let decoded = image
        .as_deref()
        .and_then(|bytes| pixels::decode(bytes).ok())
        .map(Arc::new);
    Event::Artwork {
        revision,
        image,
        decoded,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::Source;
    use crate::screen::{Cover, Mode};
    use crate::status::Colors;
    use crate::still::Still;

    fn fixture() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/session")
    }

    fn base() -> Instant {
        Instant::now() + Duration::from_secs(10)
    }

    /// What a view shows, for comparing two.
    #[allow(clippy::type_complexity)]
    fn seen(
        view: &View,
    ) -> (
        u8,
        [String; 3],
        [u64; 2],
        f32,
        (Option<u64>, Option<u64>),
        bool,
        bool,
    ) {
        let mode = match view.mode {
            Mode::Playing => 0,
            Mode::Paused => 1,
            Mode::Offline => 2,
            Mode::Brand(kind) => 3 + kind as u8,
        };
        (
            mode,
            [view.title.clone(), view.artist.clone(), view.album.clone()],
            [view.track, view.cover_id],
            view.progress,
            (view.position_ms, view.duration_ms),
            view.playing,
            matches!(view.cover, Cover::Image(_)),
        )
    }

    fn switched(switches: &[(&str, &str)]) -> Result<Option<(PathBuf, Span)>, String> {
        let mut all = vec![("TAKT_SHOT", "moment.png")];
        all.extend_from_slice(switches);
        let all: Vec<(String, String)> = all
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        Still::read(|name| all.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()))
            .expect("a still")
            .session()
    }

    #[test]
    fn a_recording_starts_at_zero_wherever_its_clock_did() {
        let text = concat!(
            r#"{"t":81234.5,"name":"status","data":{"state":"idle"}}"#,
            "\n",
            r#"{"t":81300,"name":"viz","data":{}}"#,
            "\n"
        );
        let read = lines(text);
        assert_eq!(read.len(), 2);
        assert_eq!((read[0].t_ms, read[1].t_ms), (0.0, 65.5));
        assert_eq!((read[0].number, read[1].number), (1, 2));
        assert_eq!(read[1].name, "viz");
        assert_eq!(read[0].data["state"], "idle");
    }

    /// What the new screen hears of the fixture at `seconds`, stepped as a still does.
    fn heard(seconds: f64) -> (Facts, Option<Place>) {
        let base = base();
        let mut player = Player::open(&fixture(), base).expect("a player");
        let span = Span {
            from: seconds,
            to: seconds,
            fps: 50,
        };
        for (ms, _) in span.steps() {
            let now = player.at(ms);
            let view = player.view(now).expect("a view");
            player.listen(now, view.playing);
        }
        player.facts().expect("facts")
    }

    #[test]
    fn the_session_gives_the_facts_of_each_stage() {
        let (first_play, place) = heard(3.0);
        assert_eq!((first_play.source, place), (Source::Onsets, None));
        assert!(first_play.onsets[0].is_some(), "kicks before the lock");
        let (locked, place) = heard(8.0);
        assert_eq!(locked.source, Source::Pulse);
        assert!(place.is_some_and(|p| !p.known && p.count == 4));
        // The second title begins at 14 s with flagged ones: its bar is counted from there.
        let (title, place) = heard(14.3);
        assert_eq!(title.source, Source::Server);
        assert!(title.beats[1].is_none(), "nothing of the old title");
        assert!(place.is_some_and(|p| p.known && p.beat == 1 && p.metre.is_none()));
        let (known, place) = heard(21.0);
        assert!(known.downbeats && known.next.is_some());
        let place = place.expect("a place");
        assert_eq!((place.known, place.metre, place.w), (true, Some(4), 1.0));
    }

    #[test]
    fn the_scene_has_the_colours_of_the_playing_track() {
        let base = base();
        let mut player = Player::open(&fixture(), base).expect("a player");
        let view = player.view(player.at(3000.0)).expect("a view");
        // The first title's palette in the fixture.
        let colours = Colors {
            background_dark: Some([58, 16, 48]),
            background_light: Some([245, 232, 236]),
            primary: Some([194, 54, 122]),
            accent: Some([255, 122, 89]),
            on_dark: Some([255, 240, 230]),
            on_light: Some([30, 12, 24]),
        };
        use crate::plane::colours::derive;
        assert_eq!(view.scene, derive(Some(&colours)));
        assert_ne!(view.scene, derive(None));
    }

    #[test]
    fn unknown_events_are_skipped_and_a_broken_one_is_named() {
        let text = concat!(
            r#"{"t":5,"name":"audio","data":{"anything":1}}"#,
            "\n",
            "not json at all\n",
            r#"{"t":10,"name":"viz","data":{"loudness":[{"in_ms":0,"level":30000}]}}"#,
            "\n",
            r#"{"t":20,"name":"status","data":{"state":"playing","title":"Neon Harbour"}}"#,
            "\n",
            r#"{"t":40,"name":"status","data":{"state":"dancing"}}"#,
            "\n",
        );
        let base = base();
        let mut player = Player::of(text, &fixture(), base).expect("a player");
        assert!(
            (player.seconds() - 0.035).abs() < 1e-12,
            "{}",
            player.seconds()
        );
        let view = player.view(player.at(30.0)).expect("the first lines read");
        assert_eq!(view.title, "Neon Harbour");
        assert!(matches!(view.mode, Mode::Playing));
        let Err(error) = player.view(player.at(40.0)) else {
            panic!("a broken status")
        };
        assert!(error.contains("line 5"), "{error}");
        assert!(error.contains("status"), "{error}");

        let broken = r#"{"t":0,"name":"viz","data":{"clear":"some"}}"#;
        let mut player = Player::of(broken, &fixture(), base).expect("a player");
        let Err(error) = player.view(base) else {
            panic!("a broken viz")
        };
        assert!(error.contains("line 1") && error.contains("viz"), "{error}");
        assert!(
            Player::of("\n", &fixture(), base).is_err(),
            "nothing to play"
        );
    }

    #[test]
    fn a_moment_is_its_milliseconds_after_the_start() {
        let base = base();
        let player = Player::open(&fixture(), base).expect("the fixture");
        assert_eq!(player.at(2_000.0), base + Duration::from_millis(2_000));
        assert_eq!(player.at(-5.0), base, "never before the start");
    }

    #[test]
    fn the_first_status_puts_the_daemon_online() {
        let text = r#"{"t":0,"name":"status","data":{"state":"playing"}}"#;
        let mut player = Player::of(text, &fixture(), base()).expect("a player");
        // Long after the guard that hides a short loss of the daemon.
        let view = player.view(player.at(60_000.0)).expect("a status");
        assert!(matches!(view.mode, Mode::Playing));
    }

    #[test]
    fn every_frame_has_its_step() {
        for fps in [24, 25, 30, 50, 60] {
            let span = Span {
                from: 3.2,
                to: 4.2,
                fps,
            };
            let steps: Vec<_> = span.steps().collect();
            assert_eq!(steps[0].0, 0.0, "{fps}: from the start");
            let frames: Vec<_> = steps
                .iter()
                .filter_map(|(ms, n)| Some((*ms, (*n)?)))
                .collect();
            assert_eq!(frames.len(), fps as usize, "{fps}");
            for (k, (ms, n)) in frames.iter().enumerate() {
                assert_eq!(*n, k as u32, "{fps}");
                let want = 3200.0 + f64::from(*n) * 1000.0 / f64::from(fps);
                assert!((ms - want).abs() < 0.001, "{fps}: frame {n} at {ms}");
            }
            for pair in steps.windows(2) {
                let gap = pair[1].0 - pair[0].0;
                assert!(gap > 8.0 && gap <= 16.67, "{fps}: a step of {gap} ms");
            }
            assert_eq!(
                steps.last().map(|s| s.1),
                Some(Some(fps - 1)),
                "{fps}: ends on a frame"
            );
        }
    }

    #[test]
    fn a_single_still_is_one_frame_at_its_second() {
        let (dir, span) = switched(&[("TAKT_SESSION", "rec"), ("TAKT_SESSION_AT", "20.5")])
            .expect("a span")
            .expect("a session");
        assert_eq!(dir, PathBuf::from("rec"));
        assert_eq!(span.frames(), 1);
        let frames: Vec<_> = span.steps().filter(|(_, n)| n.is_some()).collect();
        assert_eq!(frames, vec![(20_500.0, Some(0))]);
        let at_start = Span {
            from: 0.0,
            to: 0.0,
            fps: 30,
        };
        assert_eq!(at_start.steps().collect::<Vec<_>>(), vec![(0.0, Some(0))]);
        // Thirty frames a second unless the switch says otherwise.
        let (_, series) = switched(&[
            ("TAKT_SESSION", "rec"),
            ("TAKT_SESSION_AT", "1"),
            ("TAKT_SESSION_TO", "2"),
        ])
        .expect("a span")
        .expect("a session");
        assert_eq!((series.fps, series.frames()), (30, 30));
        assert_eq!(switched(&[]), Ok(None), "no session without the switch");
    }

    #[test]
    fn a_span_shorter_than_one_frame_still_has_one() {
        let span = Span {
            from: 5.0,
            to: 5.000_000_000_001,
            fps: 30,
        };
        assert_eq!(span.frames(), 1);
    }

    #[test]
    fn a_span_outside_the_recording_is_an_error() {
        let session = |at: &str, to: Option<&str>, fps: Option<&str>| {
            let mut switches = vec![("TAKT_SESSION", "rec"), ("TAKT_SESSION_AT", at)];
            switches.extend(to.map(|to| ("TAKT_SESSION_TO", to)));
            switches.extend(fps.map(|fps| ("TAKT_SESSION_FPS", fps)));
            switched(&switches).map(|s| s.expect("a session").1)
        };
        let player = Player::open(&fixture(), base()).expect("the fixture");
        let seconds = player.seconds();
        assert_eq!(seconds, 28.0);
        assert!(session("28", None, None).unwrap().within(seconds).is_ok());
        let late = session("28.01", None, None).unwrap().within(seconds);
        assert!(late.is_err_and(|e| e.contains("TAKT_SESSION_AT")));
        assert!(session("27", Some("28"), None)
            .unwrap()
            .within(seconds)
            .is_ok());
        let long = session("27", Some("28.5"), None).unwrap().within(seconds);
        assert!(long.is_err_and(|e| e.contains("TAKT_SESSION_TO")));
        for (at, to, fps) in [
            ("5", Some("4"), None),
            ("5", Some("5"), None),
            ("5", Some("6"), Some("0")),
            ("5", Some("6"), Some("-2")),
            ("soon", None, None),
            ("-1", None, None),
            ("NaN", None, None),
            ("5", Some("later"), None),
        ] {
            assert!(session(at, to, fps).is_err(), "{at} {to:?} {fps:?}");
        }
        assert_eq!(session("5", Some("6"), Some("25")).unwrap().fps, 25);
        let missing = switched(&[("TAKT_SESSION", "rec")]);
        assert!(missing.is_err_and(|e| e.contains("TAKT_SESSION_AT")));
    }

    #[test]
    fn the_made_up_recording_holds_what_it_promises() {
        let mut player = Player::open(&fixture(), base()).expect("the fixture");
        let span = Span {
            from: 0.0,
            to: 24.0,
            fps: 60,
        };
        let (mut views, mut fired, mut last_id) = (Vec::new(), Vec::new(), None);
        for (ms, _) in span.steps() {
            let now = player.at(ms);
            let view = player.view(now).expect("a view");
            player.listen(now, view.playing);
            let facts = player.facts().expect("facts").0;
            if [5_000.0, 10_000.0, 13_900.0, 14_200.0].contains(&ms) {
                views.push((ms, view.title.clone(), view.cover_id, facts.source));
            }
            // A beat that is new: it sounded that long ago.
            let newest = facts.beats[0].filter(|beat| Some(beat.id) != last_id);
            if let (Some(beat), true) = (newest, (20_000.0..=24_000.0).contains(&ms)) {
                fired.push(ms - f64::from(beat.age) * 1000.0);
            }
            last_id = facts.beats[0].map(|beat| beat.id);
        }
        // At 5 s the first track, no beats from the server and a loose pulse.
        assert_eq!(
            (views[0].1.as_str(), views[0].3),
            ("Neon Harbour", Source::Onsets)
        );
        // At 10 s the locked pulse, still without beats.
        assert_eq!(
            (views[1].1.as_str(), views[1].3),
            ("Neon Harbour", Source::Pulse)
        );
        assert_eq!(views[2].1, "Neon Harbour");
        assert_eq!(views[3].1, "Salt and Static");
        assert_ne!(views[2].2, views[3].2, "another cover");
        for k in 0.. {
            let beat = 14_200.0 + 600.0 * f64::from(k);
            if beat > 23_500.0 {
                break;
            }
            if beat >= 20_500.0 {
                let near = fired.iter().any(|f| (f - beat).abs() <= 40.0);
                assert!(near, "the beat at {beat} ms: {fired:?}");
            }
        }
    }

    #[test]
    fn the_same_recording_plays_the_same_twice() {
        let base = base();
        let mut one = Player::open(&fixture(), base).expect("the fixture");
        let mut two = Player::open(&fixture(), base + Duration::from_millis(1_234)).expect("again");
        let span = Span {
            from: 28.0,
            to: 28.0,
            fps: 30,
        };
        let mut playing = false;
        for (ms, _) in span.steps() {
            let (a, b) = (one.at(ms), two.at(ms));
            let (view_a, view_b) = (one.view(a).expect("a view"), two.view(b).expect("a view"));
            assert_eq!(seen(&view_a), seen(&view_b), "{ms}");
            one.listen(a, view_a.playing);
            two.listen(b, view_b.playing);
            assert_eq!(one.facts(), two.facts(), "{ms}");
            playing |= view_a.playing;
        }
        assert!(playing, "something played");
    }

    /// Whether the stage of a session over 5 to 8 s still shows its splash after `ms`.
    fn splashing_at(splash: bool, ms: f64) -> bool {
        let player = Player::open(&fixture(), base()).expect("the fixture");
        let span = Span {
            from: 5.0,
            to: 8.0,
            fps: 30,
        };
        let mut session = Session::new(player, span, splash);
        for (at, _) in span.steps().take_while(|(at, _)| *at <= ms) {
            session.advance(at, |_, _| Ok(())).expect("a view");
        }
        session.plane.splashing()
    }

    #[test]
    fn a_session_with_splash_begins_it_at_its_first_frame() {
        assert!(splashing_at(true, 5_000.0), "not run through before it");
        assert!(splashing_at(true, 6_000.0));
        assert!(!splashing_at(true, 7_000.0), "over after 1.8 s");
        assert!(!splashing_at(false, 5_000.0));
    }

    #[test]
    fn pictures_are_prepared_only_while_the_stage_is_stepped() {
        for (splash, first_ms) in [(true, 5_000.0), (false, 0.0)] {
            let player = Player::open(&fixture(), base()).expect("the fixture");
            let span = Span {
                from: 5.0,
                to: 6.0,
                fps: 30,
            };
            let mut session = Session::new(player, span, splash);
            let (mut steps, mut prepared) = (Vec::new(), Vec::new());
            for (ms, _) in span.steps() {
                steps.push(ms);
                session
                    .advance(ms, |_, _| {
                        prepared.push(ms);
                        Ok(())
                    })
                    .expect("a view");
            }
            steps.retain(|ms| *ms >= first_ms);
            assert_eq!(prepared, steps, "splash {splash}");
        }
    }

    #[test]
    fn a_revision_without_a_cover_has_none() {
        let status = |t: u32, revision: u32| {
            format!(
                r#"{{"t":{t},"name":"status","data":{{"state":"playing","title":"Neon Harbour","artwork_revision":{revision}}}}}"#
            )
        };
        let text = [status(0, 7), status(1_000, 1)].join("\n");
        let base = base();
        let mut player = Player::of(&text, &fixture(), base).expect("a player");
        let view = player.view(base).expect("a view");
        assert!(matches!(view.cover, Cover::Sleeve), "no cover-7 beside it");
        let view = player.view(player.at(1_000.0)).expect("a view");
        assert!(matches!(view.cover, Cover::Image(_)), "cover-1.png");
    }
}
