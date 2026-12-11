//! What the screen shows, as a pure function of what the daemon said.
//!
//! `Screen` takes the client's events and answers with a `View`; nothing here touches SDL or GL.

use std::rc::Rc;
use std::time::Instant;

use crate::client::Event;
use crate::palette::Palette;
use crate::pixels::{self, Rgba};
use crate::status::{State, Status};

/// Which empty screen Takt shows when there is no track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    /// The daemon has not answered yet, or has gone.
    Waiting,
    Connecting,
    Nothing,
    Error,
}

pub enum Mode {
    Playing,
    Paused,
    /// Takt's own background with the centre column of one `Empty`.
    Brand(Empty),
}

pub enum Cover {
    Image(Rc<Rgba>),
    /// No usable artwork for this track: the drawn sleeve.
    Sleeve,
}

pub struct View {
    pub mode: Mode,
    pub title: String,
    pub artist: String,
    /// Empty when the title already says it.
    pub album: String,
    /// 0 to 1.
    pub progress: f32,
    pub palette: Palette,
    pub cover: Cover,
    /// Changes whenever the scene has to be rebuilt; progress is not part of it.
    pub revision: u64,
    /// Bumped when title, artist or album change: a new track.
    pub track: u64,
    /// Bumped when the shown cover changes.
    pub cover_id: u64,
    /// Where playback is now, for the dock; `None` without a track.
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub playing: bool,
    /// The Music Assistant server and this player's name, for the empty screens; empty if unknown.
    pub server: String,
    pub player: String,
}

#[derive(PartialEq)]
struct Key {
    mode: u8,
    kind: Option<Empty>,
    server: String,
    player: String,
    title: String,
    artist: String,
    album: String,
    palette: Palette,
    cover: u64,
}

pub struct Screen {
    online: bool,
    status: Option<Status>,
    /// When `status` arrived, for the position between two statuses.
    at: Instant,
    palette: Palette,
    /// The highest artwork revision seen so far, from a status or from bytes.
    latest: u64,
    /// An image counts for the current track only if its revision is above this.
    boundary: u64,
    bytes: Option<Vec<u8>>,
    image: Option<Rc<Rgba>>,
    /// Bumped when the shown cover changes.
    cover_id: u64,
    track: u64,
    key: Option<Key>,
    revision: u64,
}

impl Screen {
    pub fn new() -> Self {
        Self {
            online: false,
            status: None,
            at: Instant::now(),
            palette: Palette::resolve(None),
            latest: 0,
            boundary: 0,
            bytes: None,
            image: None,
            cover_id: 0,
            track: 0,
            key: None,
            revision: 0,
        }
    }

    pub fn apply(&mut self, event: Event, now: Instant) {
        match event {
            Event::Online => self.online = true,
            Event::Offline => {
                self.online = false;
                // A daemon that comes back counts its artwork revisions from the start.
                (self.latest, self.boundary) = (0, 0);
                self.set_image(None, None);
            }
            Event::Status(status) => self.take_status(*status, now),
            Event::Artwork { revision, image } => self.take_artwork(revision, image),
        }
        let key = self.key();
        if self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.revision += 1;
        }
    }

    fn take_status(&mut self, status: Status, now: Instant) {
        let changed = self.status.as_ref().is_some_and(|old| {
            (&old.title, &old.artist, &old.album) != (&status.title, &status.artist, &status.album)
        });
        if changed {
            // Whatever revision is known so far belongs to the previous track: its cover must not
            // stay under the new title, and only a newer image counts.
            self.track += 1;
            self.boundary = self.latest;
            self.set_image(None, None);
        }
        self.latest = self.latest.max(status.artwork_revision);
        self.palette = Palette::resolve(status.color.as_ref());
        self.status = Some(status);
        self.at = now;
    }

    fn take_artwork(&mut self, revision: u64, bytes: Option<Vec<u8>>) {
        self.latest = self.latest.max(revision);
        if revision <= self.boundary || bytes == self.bytes {
            return;
        }
        let image = bytes
            .as_deref()
            .and_then(|b| pixels::decode(b).ok())
            .map(Rc::new);
        self.set_image(bytes, image);
    }

    fn set_image(&mut self, bytes: Option<Vec<u8>>, image: Option<Rc<Rgba>>) {
        if self.image.is_some() || image.is_some() {
            self.cover_id += 1;
        }
        self.bytes = bytes;
        self.image = image;
    }

    fn mode(&self) -> Mode {
        match (&self.status, self.online) {
            (None, _) | (_, false) => Mode::Brand(Empty::Waiting),
            (Some(s), true) => match s.state {
                State::Playing => Mode::Playing,
                State::Paused => Mode::Paused,
                State::Idle => Mode::Brand(Empty::Nothing),
                State::Connecting => Mode::Brand(Empty::Connecting),
                State::Error => Mode::Brand(Empty::Error),
            },
        }
    }

    /// The server and the player name from the status, trimmed; empty when unknown.
    fn identity(&self) -> (String, String) {
        self.status.as_ref().map_or_else(Default::default, |s| {
            (s.server.trim().to_owned(), s.player_name.trim().to_owned())
        })
    }

    fn texts(&self) -> (String, String, String) {
        let Some(s) = &self.status else {
            return Default::default();
        };
        let clean = |v: &Option<String>| v.as_deref().unwrap_or("").trim().to_owned();
        let title = match clean(&s.title) {
            t if t.is_empty() => "Unknown title".to_owned(),
            t => t,
        };
        let album = clean(&s.album);
        let album = if album.is_empty() || title.to_lowercase().contains(&album.to_lowercase()) {
            String::new()
        } else {
            album
        };
        (title, clean(&s.artist), album)
    }

    fn key(&self) -> Key {
        let (title, artist, album) = self.texts();
        let (mode, kind) = match self.mode() {
            Mode::Playing => (0, None),
            Mode::Paused => (1, None),
            Mode::Brand(kind) => (2, Some(kind)),
        };
        // Only the empty screens show who and where; a rename while playing is no rebuild.
        let (server, player) = match kind {
            Some(_) => self.identity(),
            None => Default::default(),
        };
        Key {
            mode,
            kind,
            server,
            player,
            title,
            artist,
            album,
            palette: self.palette,
            cover: self.cover_id,
        }
    }

    /// The position in milliseconds now: the last status plus the time since, while playing.
    fn position(&self, now: Instant) -> Option<u64> {
        let s = self.status.as_ref()?;
        let mut position = s.progress_ms? as f64;
        if s.state == State::Playing {
            let elapsed = now.saturating_duration_since(self.at).as_secs_f64() * 1000.0;
            position += elapsed * f64::from(s.playback_speed.unwrap_or(1000)) / 1000.0;
        }
        Some(position as u64)
    }

    fn duration(&self) -> Option<u64> {
        self.status.as_ref()?.duration_ms.filter(|ms| *ms > 0)
    }

    fn progress(&self, now: Instant) -> f32 {
        match (self.position(now), self.duration()) {
            (Some(position), Some(duration)) => {
                (position as f64 / duration as f64).clamp(0.0, 1.0) as f32
            }
            _ => 0.0,
        }
    }

    pub fn view(&self, now: Instant) -> View {
        let (title, artist, album) = self.texts();
        let (server, player) = self.identity();
        View {
            server,
            player,
            mode: self.mode(),
            title,
            artist,
            album,
            progress: self.progress(now),
            palette: self.palette,
            cover: match &self.image {
                Some(image) => Cover::Image(Rc::clone(image)),
                None => Cover::Sleeve,
            },
            revision: self.revision,
            track: self.track,
            cover_id: self.cover_id,
            position_ms: self.position(now).filter(|_| self.duration().is_some()),
            duration_ms: self.duration(),
            playing: self
                .status
                .as_ref()
                .is_some_and(|s| s.state == State::Playing)
                && self.online,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::{Colors, State, Status};
    use std::time::Duration;

    fn png(shade: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbaImage::from_pixel(8, 8, image::Rgba([shade, 0, 0, 255]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    fn status(title: &str, revision: u64) -> Status {
        Status {
            state: State::Playing,
            title: Some(title.to_owned()),
            artist: Some("Mara Vell".to_owned()),
            album: Some("Harbour Lights".to_owned()),
            artwork_revision: revision,
            duration_ms: Some(200_000),
            progress_ms: Some(10_000),
            playback_speed: Some(1000),
            ..Status::default()
        }
    }

    fn feed(screen: &mut Screen, status: Status, now: Instant) {
        screen.apply(Event::Online, now);
        screen.apply(Event::Status(Box::new(status)), now);
    }

    fn artwork(screen: &mut Screen, revision: u64, bytes: Option<Vec<u8>>, now: Instant) {
        screen.apply(
            Event::Artwork {
                revision,
                image: bytes,
            },
            now,
        );
    }

    fn is_sleeve(screen: &Screen, now: Instant) -> bool {
        matches!(screen.view(now).cover, Cover::Sleeve)
    }

    #[test]
    fn the_view_tells_the_dock_where_playback_is() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let view = screen.view(now);
        assert_eq!(
            (view.position_ms, view.duration_ms, view.playing),
            (None, None, false)
        );
        feed(&mut screen, status("One", 7), now);
        let view = screen.view(now + Duration::from_secs(5));
        assert_eq!(
            view.position_ms,
            Some(15_000),
            "moves on between two statuses"
        );
        assert_eq!(view.duration_ms, Some(200_000));
        assert!(view.playing);
        let mut paused = status("One", 7);
        paused.state = State::Paused;
        feed(&mut screen, paused, now);
        let view = screen.view(now + Duration::from_secs(5));
        assert_eq!(view.position_ms, Some(10_000));
        assert!(!view.playing);
    }

    #[test]
    fn the_first_track_accepts_the_current_image() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        assert!(is_sleeve(&screen, now));
        artwork(&mut screen, 7, Some(png(10)), now);
        assert!(!is_sleeve(&screen, now));
    }

    #[test]
    fn a_new_track_without_new_artwork_shows_the_sleeve() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        // The title changes, the revision still names the old cover.
        screen.apply(Event::Status(Box::new(status("Two", 7))), now);
        assert!(is_sleeve(&screen, now));
        // A later frame of the same track that names no new image changes nothing.
        screen.apply(Event::Status(Box::new(status("Two", 7))), now);
        assert!(is_sleeve(&screen, now));
        assert_eq!(screen.view(now).title, "Two");
    }

    #[test]
    fn artwork_arriving_late_replaces_the_sleeve_without_a_new_track() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        screen.apply(Event::Status(Box::new(status("Two", 7))), now);
        assert!(is_sleeve(&screen, now));
        let before = screen.view(now).revision;
        screen.apply(Event::Status(Box::new(status("Two", 9))), now);
        artwork(&mut screen, 9, Some(png(200)), now);
        let view = screen.view(now);
        assert!(matches!(view.cover, Cover::Image(_)));
        assert!(view.revision > before);
        assert_eq!(view.title, "Two");
    }

    #[test]
    fn a_title_and_its_artwork_in_the_same_frame_show_the_new_cover() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        screen.apply(Event::Status(Box::new(status("Two", 8))), now);
        artwork(&mut screen, 8, Some(png(99)), now);
        assert!(!is_sleeve(&screen, now));
    }

    #[test]
    fn the_same_bytes_under_a_new_revision_are_not_a_new_cover() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let before = screen.view(now).revision;
        screen.apply(Event::Status(Box::new(status("One", 8))), now);
        artwork(&mut screen, 8, Some(png(10)), now);
        assert_eq!(screen.view(now).revision, before);
        assert!(!is_sleeve(&screen, now));
    }

    #[test]
    fn a_restarted_daemon_may_reuse_old_revisions() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        screen.apply(Event::Status(Box::new(status("Two", 8))), now);
        artwork(&mut screen, 8, Some(png(20)), now);
        screen.apply(Event::Offline, now);
        // The new daemon counts from the start again: same track, then a new one.
        feed(&mut screen, status("Two", 1), now);
        artwork(&mut screen, 1, Some(png(30)), now);
        assert!(!is_sleeve(&screen, now));
        screen.apply(Event::Status(Box::new(status("Three", 2))), now);
        artwork(&mut screen, 2, Some(png(40)), now);
        assert!(!is_sleeve(&screen, now));
    }

    #[test]
    fn the_view_tells_a_new_track_from_a_new_cover() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        let first = screen.view(now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let with_cover = screen.view(now);
        assert_eq!(with_cover.track, first.track);
        assert!(with_cover.cover_id > first.cover_id);
        screen.apply(Event::Status(Box::new(status("Two", 7))), now);
        let next = screen.view(now);
        assert!(next.track > with_cover.track);
        // Pausing changes neither.
        let mut paused = status("Two", 7);
        paused.state = State::Paused;
        screen.apply(Event::Status(Box::new(paused)), now);
        let after = screen.view(now);
        assert_eq!((after.track, after.cover_id), (next.track, next.cover_id));
    }

    #[test]
    fn a_broken_image_keeps_the_sleeve() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 3), now);
        artwork(&mut screen, 3, Some(b"not an image".to_vec()), now);
        assert!(is_sleeve(&screen, now));
    }

    #[test]
    fn progress_is_clamped_and_never_nan() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut s = status("One", 0);
        s.progress_ms = Some(999_999);
        feed(&mut screen, s, now);
        assert_eq!(screen.view(now).progress, 1.0);
        for (duration, progress, speed) in [
            (None, Some(5), Some(1000)),
            (Some(0), Some(5), Some(1000)),
            (Some(100), None, None),
            (Some(100), Some(50), Some(0)),
        ] {
            let mut s = status("One", 0);
            (s.duration_ms, s.progress_ms, s.playback_speed) = (duration, progress, speed);
            feed(&mut screen, s, now);
            let p = screen.view(now + Duration::from_secs(5)).progress;
            assert!(
                (0.0..=1.0).contains(&p),
                "{duration:?} {progress:?} {speed:?}"
            );
        }
    }

    #[test]
    fn progress_advances_with_speed_while_playing_and_stands_while_paused() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 0), now);
        let later = now + Duration::from_secs(10);
        assert!((screen.view(later).progress - 0.1).abs() < 1e-3);
        let mut s = status("One", 0);
        s.state = State::Paused;
        feed(&mut screen, s, now);
        assert!((screen.view(later).progress - 0.05).abs() < 1e-3);
    }

    #[test]
    fn offline_and_idle_give_the_brand_line() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        assert!(matches!(screen.view(now).mode, Mode::Brand(_)));
        feed(&mut screen, status("One", 0), now);
        assert!(matches!(screen.view(now).mode, Mode::Playing));
        screen.apply(Event::Offline, now);
        assert!(matches!(screen.view(now).mode, Mode::Brand(_)));
        let mut idle = status("", 0);
        idle.state = State::Idle;
        feed(&mut screen, idle, now);
        assert!(matches!(screen.view(now).mode, Mode::Brand(_)));
    }

    fn kind(screen: &Screen, now: Instant) -> Empty {
        match screen.view(now).mode {
            Mode::Brand(kind) => kind,
            _ => panic!("not a brand screen"),
        }
    }

    #[test]
    fn the_brand_screen_has_a_kind_per_state() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        assert_eq!(kind(&screen, now), Empty::Waiting, "no status yet");
        for (state, want) in [
            (State::Connecting, Empty::Connecting),
            (State::Idle, Empty::Nothing),
            (State::Error, Empty::Error),
        ] {
            let mut s = status("", 0);
            s.state = state;
            feed(&mut screen, s, now);
            assert_eq!(kind(&screen, now), want, "{state:?}");
        }
        screen.apply(Event::Offline, now);
        assert_eq!(kind(&screen, now), Empty::Waiting, "daemon gone");
    }

    #[test]
    fn the_identity_comes_from_the_status_and_changes_the_revision() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut s = status("", 0);
        s.state = State::Connecting;
        s.server = "192.0.2.10:8927".to_owned();
        s.player_name = "Living Room".to_owned();
        feed(&mut screen, s.clone(), now);
        let view = screen.view(now);
        assert_eq!(view.server, "192.0.2.10:8927");
        assert_eq!(view.player, "Living Room");
        let revision = view.revision;
        feed(&mut screen, s.clone(), now);
        assert_eq!(
            screen.view(now).revision,
            revision,
            "the same identity is no change"
        );
        s.server = "192.0.2.11:8927".to_owned();
        feed(&mut screen, s, now);
        assert_ne!(screen.view(now).revision, revision);
    }

    #[test]
    fn the_last_identity_stays_while_the_daemon_is_gone_and_a_rename_while_playing_is_no_rebuild() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut s = status("One", 0);
        s.server = "192.0.2.10:8927".to_owned();
        s.player_name = "Living Room".to_owned();
        feed(&mut screen, s.clone(), now);
        let revision = screen.view(now).revision;
        s.player_name = "Kitchen".to_owned();
        feed(&mut screen, s, now);
        assert_eq!(screen.view(now).revision, revision, "playing: no rebuild");
        screen.apply(Event::Offline, now);
        let view = screen.view(now);
        assert_eq!(kind(&screen, now), Empty::Waiting);
        assert_eq!(
            (view.server.as_str(), view.player.as_str()),
            ("192.0.2.10:8927", "Kitchen")
        );
    }

    #[test]
    fn a_missing_title_is_unknown_and_a_repeated_album_is_hidden() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut s = status("", 0);
        s.title = None;
        feed(&mut screen, s, now);
        assert_eq!(screen.view(now).title, "Unknown title");
        let mut s = status("Harbour Lights (Live)", 0);
        s.album = Some("harbour lights".to_owned());
        feed(&mut screen, s, now);
        assert_eq!(screen.view(now).album, "");
    }

    #[test]
    fn the_palette_follows_the_status() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let brand = screen.view(now).palette;
        let mut s = status("One", 0);
        s.color = Some(Colors {
            background_dark: Some([10, 40, 20]),
            ..Colors::default()
        });
        feed(&mut screen, s, now);
        assert_ne!(screen.view(now).palette, brand);
    }
}
