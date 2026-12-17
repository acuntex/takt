//! What the screen shows, as a pure function of what the daemon said.
//!
//! `Screen` takes the client's events and answers with a `View`; nothing here touches SDL or GL.

use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::bar::{Bar, Place};
use crate::client::Event;
use crate::music::{Facts, Music};
use crate::palette::Palette;
use crate::pixels::{self, Rgba};
use crate::plane::colours::{derive, Scene};
use crate::status::{Colors, State, Status};

/// How long a lost link must last before the screen says so.
const LOST_GUARD: std::time::Duration = std::time::Duration::from_secs(3);

/// Which empty screen Takt shows when there is no track.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Empty {
    /// The daemon has not answered yet, or has gone.
    Waiting,
    Connecting,
    Nothing,
    Error,
    /// The daemon has stayed silent: the screen asks for one restart (`restart::Hint`).
    Restart,
    /// "Not now" was chosen on the restart hint: waiting again, with a hint line that says why.
    Stalled,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Mode {
    Playing,
    Paused,
    /// The link is lost and a last track is known: it stays, dimmed.
    Offline,
    /// Takt's own background with the centre column of one `Empty`.
    Brand(Empty),
}

/// How the link to the daemon reads on the Server row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Link {
    Connected,
    Connecting,
    Unreachable,
}

/// What the loop asks of a mode. Each answer names every case, so a new one does not compile
/// until it has them all.
impl Mode {
    /// Whether there is a track to show and control.
    pub fn has_track(self) -> bool {
        match self {
            Mode::Playing | Mode::Paused => true,
            Mode::Offline | Mode::Brand(_) => false,
        }
    }

    /// Whether the daemon answers, as far as the screen knows.
    pub fn reachable(self) -> bool {
        match self {
            Mode::Playing
            | Mode::Paused
            | Mode::Brand(Empty::Connecting | Empty::Nothing | Empty::Error) => true,
            Mode::Offline | Mode::Brand(Empty::Waiting | Empty::Restart | Empty::Stalled) => false,
        }
    }

    pub fn link(self) -> Link {
        match self {
            Mode::Offline => Link::Unreachable,
            Mode::Brand(Empty::Connecting) => Link::Connecting,
            Mode::Playing
            | Mode::Paused
            | Mode::Brand(
                Empty::Waiting | Empty::Nothing | Empty::Error | Empty::Restart | Empty::Stalled,
            ) => Link::Connected,
        }
    }

    /// The empty screen before the first status has come.
    pub fn waiting(self) -> bool {
        match self {
            Mode::Brand(Empty::Waiting) => true,
            Mode::Playing
            | Mode::Paused
            | Mode::Offline
            | Mode::Brand(
                Empty::Connecting | Empty::Nothing | Empty::Error | Empty::Restart | Empty::Stalled,
            ) => false,
        }
    }
}

#[derive(Clone)]
pub enum Cover {
    Image(Arc<Rgba>),
    /// No usable artwork for this track: the drawn sleeve.
    Sleeve,
}

#[derive(Clone)]
pub struct View {
    pub mode: Mode,
    pub title: String,
    pub artist: String,
    /// Empty when the title already says it.
    pub album: String,
    /// 0 to 1.
    pub progress: f32,
    pub palette: Palette,
    /// The new screen's colours, held like `palette`.
    pub scene: Scene,
    pub cover: Cover,
    /// The artwork of a new title has not come yet and may still: nothing stands for its cover.
    pub awaiting: bool,
    /// Bumped when title, artist or album change: a new track.
    pub track: u64,
    /// Bumped when the shown cover changes.
    pub cover_id: u64,
    /// Where playback is now, for the dock; `None` without a track.
    pub position_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub playing: bool,
    /// Playback speed, 1 for normal.
    pub speed: f64,
    /// The Music Assistant server and this player's name, for the empty screens; empty if unknown.
    pub server: String,
    pub player: String,
    /// The TV audio delay the daemon reports, in milliseconds; 0 if unknown.
    pub output_delay_ms: u16,
    /// How strongly the screen reacts to the beat, as the daemon reports it.
    pub beat_reaction: crate::react::Intensity,
    /// The TV's volume (0 to 100) and mute state as the daemon last reported them.
    pub volume: Option<u8>,
    pub muted: bool,
    /// How many statuses have arrived; the volume chip tells a fresh report from a held one.
    pub status_seq: u64,
}

/// How long the old palette stays while the server sends an all-empty colour object: it does so for
/// about a second between two songs, and a song that really has no colors ends on the brand palette.
const COLOUR_HOLD: Duration = Duration::from_millis(2000);

/// How long a cover or a palette that comes under a title older than this waits for the next one,
/// whose it is likely to be; without a new title it then counts for the current one.
const EARLY_COVER: Duration = Duration::from_millis(1500);

/// How long the previous track's cover stays while the new track's art is awaited; after it the
/// sleeve shows until the art comes.
pub const ART_HOLD: Duration = Duration::from_millis(1500);

/// An image, or an artwork clear, that waits for its title.
struct Early {
    /// `None` for a clear.
    bytes: Option<Vec<u8>>,
    image: Option<Arc<Rgba>>,
    revision: u64,
    at: Instant,
    /// It followed a clear: the daemon binds it at once, though it may be the next title's.
    after_clear: bool,
}

pub struct Screen {
    online: bool,
    /// The beats and levels the daemon announced, waiting for their moment.
    viz: crate::viz::Queue,
    react: crate::react::Engine,
    /// The same beats and levels as facts for the new screen, and the place of the newest beat.
    music: Music,
    bar: Bar,
    facts: Option<(Facts, Option<Place>)>,
    status_seq: u64,
    status: Option<Status>,
    /// When `status` arrived, for the position between two statuses.
    at: Instant,
    /// The last real colours as Music Assistant sent them; `None` for none.
    colours: Option<Colors>,
    /// Colours that came before their title and since when they wait for it.
    early_colours: Option<(Option<Colors>, Instant)>,
    /// When the colour object last became all-empty; `None` while real colors (or none) show.
    empty_since: Option<Instant>,
    /// That empty object came with or right after the current title: its colours are still to come.
    colours_due: bool,
    /// The title has the cover of the one before it: the colours stay as well.
    same_cover: bool,
    /// The highest artwork revision seen so far, from a status or from bytes.
    latest: u64,
    /// An image counts for the current track only if its revision is above this.
    boundary: u64,
    bytes: Option<Vec<u8>>,
    image: Option<Arc<Rgba>>,
    early: Option<Early>,
    /// The revision of the image on the screen.
    image_rev: u64,
    /// When the current title began, to tell a track's own cover (right after its title) from one
    /// meant for the next.
    title_at: Instant,
    /// Bumped when the shown cover changes.
    cover_id: u64,
    /// The previous track's cover, kept for [`ART_HOLD`] from the new title while its art is
    /// awaited.
    held: Option<Arc<Rgba>>,
    /// Since when a title has been waiting for its art; `None` once it came.
    art_since: Option<Instant>,
    track: u64,
    /// The daemon reported `connecting` or `error` while a track was held.
    fault: bool,
    /// Since when the link has been lost: the daemon is unreachable or reports a fault.
    lost_since: Option<Instant>,
    /// The restart hint is up, or was closed with "Not now"; both from `restart::Hint`.
    restart: bool,
    not_now: bool,
}

impl Screen {
    pub fn new() -> Self {
        Self::starting(Instant::now())
    }

    /// A screen whose clocks start at `now`: the reaction engine, its gates and the title time.
    pub fn starting(now: Instant) -> Self {
        Self {
            online: false,
            viz: crate::viz::Queue::default(),
            react: crate::react::Engine::new(crate::react::Intensity::default(), now)
                .with_availability(now),
            music: Music::new(now),
            bar: Bar::new(),
            facts: None,
            status_seq: 0,
            status: None,
            at: now,
            colours: None,
            early_colours: None,
            empty_since: None,
            colours_due: false,
            same_cover: false,
            latest: 0,
            boundary: 0,
            bytes: None,
            image: None,
            early: None,
            image_rev: 0,
            title_at: now,
            cover_id: 0,
            track: 0,
            held: None,
            art_since: None,
            fault: false,
            lost_since: None,
            restart: false,
            not_now: false,
        }
    }

    /// Whether the daemon has answered, now or ever: a status is kept when the link drops.
    pub fn answered(&self) -> bool {
        self.online || self.status.is_some()
    }

    /// Whether the restart hint is up. Takes effect with the next `tick`.
    pub fn set_restart(&mut self, on: bool) {
        self.restart = on;
    }

    /// Whether the hint was closed with "Not now". Takes effect with the next `tick`.
    pub fn set_not_now(&mut self, on: bool) {
        self.not_now = on;
    }

    /// The empty screen of a daemon that has not answered.
    fn silent(&self) -> Mode {
        Mode::Brand(match (self.restart, self.not_now) {
            (true, _) => Empty::Restart,
            (false, true) => Empty::Stalled,
            (false, false) => Empty::Waiting,
        })
    }

    pub fn apply(&mut self, event: Event, now: Instant) {
        self.take_elapsed(now);
        match event {
            Event::Online => self.online = true,
            Event::Viz(batch) => {
                // A clear from a moment on voids only what is still to come; the effects of what
                // is playing now keep going.
                if batch.clear == Some(crate::viz::Clear::All) {
                    self.clear_music(now);
                }
                self.viz.apply(*batch);
            }
            Event::Offline => {
                self.online = false;
                self.viz.reset();
                self.clear_music(now);
                self.react.reset_calibration();
                self.music.reset_calibration();
                // A daemon that comes back counts its artwork revisions from the start.
                (self.latest, self.boundary) = (0, 0);
                self.early = None;
            }
            Event::Status(status) => {
                self.status_seq += 1;
                self.take_status(*status, now)
            }
            Event::Artwork {
                revision,
                image,
                decoded,
            } => self.take_artwork(revision, (image, decoded), now),
        }
        let lost = !self.online || self.fault;
        match (lost, self.lost_since) {
            (true, None) => self.lost_since = Some(now),
            (false, Some(_)) => self.lost_since = None,
            _ => {}
        }
    }

    /// What the music makes of the screen at `now`. `moving` is true while the layout moves the
    /// cover (a track change), when the nod gives way.
    pub fn react(&mut self, now: Instant, playing: bool, moving: bool) -> crate::react::Reaction {
        let wanted = self
            .status
            .as_ref()
            .map(|s| s.beat_reaction)
            .unwrap_or_default();
        if self.react.intensity() != wanted {
            self.react.set_intensity(wanted, now);
        }
        let frames = self.viz.take_due(now + crate::react::LEAD);
        self.music.push(frames.clone());
        let facts = self.music.step(now, playing, &self.viz);
        self.facts = Some((facts, self.bar.step(&facts)));
        self.react.push(frames);
        self.react.step(now, playing, moving)
    }

    /// What is known about the music since the last [`Self::react`], and the place of its newest
    /// beat in the bar.
    pub fn facts(&self) -> Option<(Facts, Option<Place>)> {
        self.facts
    }

    /// Nothing heard so far counts any more. The bar goes on: only a new title begins it anew.
    fn clear_music(&mut self, now: Instant) {
        self.react.clear(now);
        self.music.clear();
    }

    fn take_status(&mut self, status: Status, now: Instant) {
        // While a track is held, a daemon that says it is connecting or failing is a lost link,
        // not a new screen: the track stays, dimmed, once the flicker guard has run out.
        let held = self
            .status
            .as_ref()
            .is_some_and(|s| matches!(s.state, State::Playing | State::Paused));
        if held && matches!(status.state, State::Connecting | State::Error) {
            self.fault = true;
            return;
        }
        self.fault = false;
        // The frames announced ahead were dated for the time before the pause: after it they would
        // fire against the wrong moment. Until Music Assistant sends new ones the screen stays quiet.
        if self
            .status
            .as_ref()
            .is_some_and(|old| old.state == State::Playing)
            && status.state != State::Playing
        {
            self.viz.flush();
            self.clear_music(now);
        }
        let changed = self.status.as_ref().is_some_and(|old| {
            (&old.title, &old.artist, &old.album) != (&status.title, &status.artist, &status.album)
        });
        if changed {
            self.track += 1;
            self.clear_music(now);
            self.bar.clear();
            // Music Assistant may send the new cover just before the new title: it has waited.
            // Otherwise whatever revision is known so far belongs to the previous track: its cover
            // must not stay under the new title, and only a newer image counts.
            // A daemon that says which revision belongs to the metadata settles it: the cover on
            // the screen stays exactly when it is that one.
            let bound = status.artwork_bound_revision;
            let shown =
                self.image.is_some() && bound.is_some_and(|b| b != 0 && self.image_rev == b);
            // The image of an album is sent once: a new track with the same artwork url as the old
            // one is the same image, and the cover on the screen is already the right one.
            let same_image = status.artwork_url.is_some()
                && self.status.as_ref().and_then(|s| s.artwork_url.as_ref())
                    == status.artwork_url.as_ref();
            let waits = self.early.as_ref().filter(|e| e.image.is_some());
            let early = waits.is_some_and(|e| match bound {
                Some(bound) => bound != 0 && e.revision >= bound,
                None => !same_image,
            });
            let same_cover = same_image && !early && self.image.is_some();
            if std::mem::replace(&mut self.same_cover, same_cover) {
                // An empty object did not count under the last title: it counts from here.
                self.empty_since = None;
            }
            crate::log_line(&format!(
                "title changed: early {early} shown {shown} same_image {same_image} cover {} latest {} boundary {}",
                self.image.is_some(),
                self.latest,
                self.boundary
            ));
            if early {
                self.take_early();
            } else if !shown && !same_image {
                self.early = None;
                self.art_since = Some(now);
                // The bound image itself still counts when it comes (or comes again).
                self.boundary = match status.artwork_bound_revision {
                    Some(bound) if bound > 0 => bound - 1,
                    _ => self.latest,
                };
                // The old cover stays (without a new id) until the new art comes or the hold ends.
                if let Some(old) = self.image.take() {
                    self.held = Some(old);
                } else if !self.hold_on(now) {
                    // The hold of an earlier track has ended (the sleeve showed): that cover
                    // must not come back under this title.
                    self.held = None;
                }
                self.bytes = None;
            } else if self.image.is_none() {
                // The same image, which has not come yet: this title waits for it in its turn, but
                // only if the last one still did. The cover before both never comes back.
                if self.awaiting(now) {
                    self.art_since = Some(now);
                } else {
                    self.held = None;
                }
            }
        }
        if changed || self.status.is_none() {
            self.title_at = now;
        }
        let binds = status.artwork_bound_revision;
        if self
            .early
            .as_ref()
            .is_some_and(|e| !e.after_clear && binds == Some(e.revision))
        {
            self.take_early();
        }
        self.latest = self.latest.max(status.artwork_revision);
        self.take_colours(status.color, changed, now);
        // The daemon resends the same snapshot every second, with the position of its last
        // metadata update: only a changed base (position, duration, speed, state, revision or
        // track) restarts the local count, or the play-head would fall back each time.
        let rebase = changed
            || self.status.as_ref().is_none_or(|old| {
                (
                    old.progress_ms,
                    old.duration_ms,
                    old.playback_speed,
                    old.state,
                    old.metadata_revision,
                ) != (
                    status.progress_ms,
                    status.duration_ms,
                    status.playback_speed,
                    status.state,
                    status.metadata_revision,
                )
            });
        self.status = Some(status);
        if rebase {
            self.at = now;
        }
    }

    /// The colours of a status; `changed` says that it brought a new title.
    fn take_colours(&mut self, colours: Option<Colors>, changed: bool, now: Instant) {
        // A title this young has its own colours still to come.
        let own = self.title_is_young(now);
        if changed {
            if let Some((early, _)) = self.early_colours.take() {
                self.colours = early;
            }
        }
        if colours.as_ref().is_some_and(Colors::is_empty) {
            // It keeps the last colours; its count starts when it first came and the repeated
            // snapshot does not restart it.
            self.empty_since.get_or_insert(now);
            self.colours_due |= own;
            return;
        }
        let due = own || self.colours_due || self.colours_at(now).is_none();
        (self.empty_since, self.colours_due) = (None, false);
        if colours == self.colours || (colours.is_none() && self.same_cover) {
            self.early_colours = None;
        } else if due {
            (self.colours, self.early_colours) = (colours, None);
        } else if self.early_colours.is_none_or(|(early, _)| early != colours) {
            self.early_colours = Some((colours, now));
        }
    }

    fn title_is_young(&self, now: Instant) -> bool {
        now.saturating_duration_since(self.title_at) < EARLY_COVER
    }

    /// The image or clear that has waited for a title in vain by `now`.
    fn elapsed(&self, now: Instant) -> Option<&Early> {
        let waited = |e: &&Early| now.saturating_duration_since(e.at) >= EARLY_COVER;
        self.early.as_ref().filter(waited)
    }

    /// What has waited for a title in vain counts for the current one.
    fn take_elapsed(&mut self, now: Instant) {
        if self.elapsed(now).is_some() {
            self.take_early();
        }
        if let Some((colours, _)) = self
            .early_colours
            .filter(|(_, at)| now.saturating_duration_since(*at) >= EARLY_COVER)
        {
            (self.colours, self.early_colours) = (colours, None);
        }
    }

    fn take_early(&mut self) {
        if let Some(early) = self.early.take() {
            self.image_rev = early.revision;
            self.set_image(early.bytes, early.image);
        }
    }

    fn take_artwork(
        &mut self,
        revision: u64,
        (bytes, decoded): (Option<Vec<u8>>, Option<Arc<Rgba>>),
        now: Instant,
    ) {
        self.latest = self.latest.max(revision);
        if revision > self.boundary && bytes == self.bytes {
            // The same image again (an album's cover under a new url): it is the one on the screen,
            // now as this revision.
            self.image_rev = revision;
            self.early = None;
        }
        if revision <= self.boundary || bytes == self.bytes {
            crate::log_line(&format!(
                "artwork {revision} dropped: boundary {} same bytes {}",
                self.boundary,
                bytes == self.bytes
            ));
            return;
        }
        // The client decoded it on its own thread; decoding here is for events made without.
        let image = decoded.or_else(|| {
            bytes
                .as_deref()
                .and_then(|b| pixels::decode(b).ok())
                .map(Arc::new)
        });
        crate::log_line(&format!(
            "artwork {revision}: {} bytes, decoded {}",
            bytes.as_ref().map_or(0, Vec::len),
            image.is_some()
        ));
        let clear = self
            .early
            .as_ref()
            .filter(|e| e.after_clear || e.bytes.is_none());
        let bound = self
            .status
            .as_ref()
            .is_some_and(|s| s.artwork_bound_revision == Some(revision));
        if clear.is_some() || (self.image.is_some() && !bound && !self.title_is_young(now)) {
            self.early = Some(Early {
                at: clear.map_or(now, |e| e.at),
                after_clear: clear.is_some(),
                bytes,
                image,
                revision,
            });
            return;
        }
        self.image_rev = revision;
        self.set_image(bytes, image);
    }

    fn set_image(&mut self, bytes: Option<Vec<u8>>, image: Option<Arc<Rgba>>) {
        // Steps of two: the odd number between is the sleeve that follows an ended hold.
        if self.image.is_some() || image.is_some() {
            self.cover_id += 2;
        }
        if image.is_some() {
            (self.held, self.art_since) = (None, None);
        }
        self.early = None;
        self.bytes = bytes;
        self.image = image;
    }

    /// Whether the previous track's cover is still shown while the new art is awaited.
    fn hold_on(&self, now: Instant) -> bool {
        self.image.is_none()
            && self.held.is_some()
            && now.saturating_duration_since(self.title_at) < ART_HOLD
    }

    /// Whether a new title's art may still come in time.
    fn awaiting(&self, now: Instant) -> bool {
        self.art_since
            .is_some_and(|since| now.saturating_duration_since(since) < ART_HOLD)
    }

    /// The id of the cover shown: the held one keeps the old id, the sleeve after it has its own.
    fn shown_cover_id(&self, now: Instant) -> u64 {
        if self.elapsed(now).is_some() {
            self.cover_id + 2
        } else if self.image.is_none() && self.held.is_some() && !self.hold_on(now) {
            self.cover_id + 1
        } else {
            self.cover_id
        }
    }

    fn mode(&self, now: Instant) -> Mode {
        let Some(s) = &self.status else {
            return self.silent();
        };
        let track = match s.state {
            State::Playing => Some(Mode::Playing),
            State::Paused => Some(Mode::Paused),
            _ => None,
        };
        if let (Some(mode), Some(since)) = (track, self.lost_since) {
            let guard = now.saturating_duration_since(since) < LOST_GUARD;
            return if guard { mode } else { Mode::Offline };
        }
        if !self.online {
            return self.silent();
        }
        match s.state {
            State::Playing => Mode::Playing,
            State::Paused => Mode::Paused,
            State::Idle => Mode::Brand(Empty::Nothing),
            State::Connecting => Mode::Brand(Empty::Connecting),
            State::Error => Mode::Brand(Empty::Error),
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

    /// The colours on the screen: the last real ones, until an all-empty colour object has lasted
    /// [`COLOUR_HOLD`], then none. On the cover of the title before they stay.
    fn colours_at(&self, now: Instant) -> Option<Colors> {
        let since = |at: Instant| now.saturating_duration_since(at);
        if !self.same_cover && self.empty_since.is_some_and(|at| since(at) >= COLOUR_HOLD) {
            return None;
        }
        match self.early_colours {
            Some((early, at)) if since(at) >= EARLY_COVER => early,
            _ => self.colours,
        }
    }

    /// The position in milliseconds now: the last status plus the time since, while playing.
    fn position(&self, now: Instant) -> Option<u64> {
        // The position stops where the link was lost.
        let now = self.lost_since.map_or(now, |lost| lost.min(now));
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
        let colours = self.colours_at(now);
        let image = match self.elapsed(now) {
            Some(early) => &early.image,
            None => &self.image,
        };
        View {
            server,
            player,
            output_delay_ms: self.status.as_ref().map_or(0, |s| s.output_delay_ms),
            beat_reaction: self
                .status
                .as_ref()
                .map(|s| s.beat_reaction)
                .unwrap_or_default(),
            status_seq: self.status_seq,
            volume: self.status.as_ref().and_then(|s| s.volume),
            muted: self.status.as_ref().is_some_and(|s| s.muted),
            mode: self.mode(now),
            title,
            artist,
            album,
            progress: self.progress(now),
            palette: Palette::resolve(colours.as_ref()),
            scene: derive(colours.as_ref()),
            cover: match (image, &self.held) {
                (Some(image), _) => Cover::Image(Arc::clone(image)),
                (None, Some(held)) if self.hold_on(now) => Cover::Image(Arc::clone(held)),
                _ => Cover::Sleeve,
            },
            awaiting: self.awaiting(now),
            track: self.track,
            cover_id: self.shown_cover_id(now),
            position_ms: self.position(now).filter(|_| self.duration().is_some()),
            duration_ms: self.duration(),
            playing: self
                .status
                .as_ref()
                .is_some_and(|s| s.state == State::Playing)
                && self.lost_since.is_none(),
            speed: self
                .status
                .as_ref()
                .and_then(|s| s.playback_speed)
                .map_or(1.0, |v| f64::from(v) / 1000.0),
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
                decoded: None,
            },
            now,
        );
    }

    #[test]
    fn a_cover_the_client_decoded_is_not_decoded_again() {
        let now = Instant::now();
        let mut screen = Screen::new();
        feed(&mut screen, status("Harbour", 1), now);
        // Bytes that cannot be decoded: only the client's decoded picture can show.
        screen.apply(
            Event::Artwork {
                revision: 1,
                image: Some(b"not a picture".to_vec()),
                decoded: Some(Arc::new(pixels::decode(&png(9)).unwrap())),
            },
            now,
        );
        assert!(matches!(screen.view(now).cover, Cover::Image(_)));
    }

    #[test]
    fn a_new_title_starts_the_bar_anew_and_the_same_title_does_not() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 1), now);
        let one = |i: u32| i.is_multiple_of(3);
        for i in 0..12 {
            screen.bar.beat(one(i), Some(one(i + 1)));
        }
        screen.apply(Event::Status(Box::new(status("One", 2))), now);
        let place = screen.bar.beat(true, Some(false));
        assert_eq!((place.metre, place.w), (Some(3), 1.0));
        screen.apply(Event::Status(Box::new(status("Two", 2))), now);
        let place = screen.bar.beat(false, None);
        assert_eq!((place.beat, place.metre, place.known), (1, None, false));
    }

    /// The previous track's cover must not be on the screen under a new title: either it was
    /// replaced by the sleeve or it is only held for the art still to come.
    fn is_sleeve(screen: &Screen, now: Instant) -> bool {
        let view = screen.view(now);
        screen.hold_on(now) || matches!(view.cover, Cover::Sleeve)
    }

    #[test]
    fn the_old_cover_stays_while_the_new_art_is_awaited_and_the_sleeve_never_flashes() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let old = screen.view(now).cover_id;
        let change = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(status("Two", 7))), change);
        for ms in [0, 200, 1_499] {
            let at = change + Duration::from_millis(ms);
            let view = screen.view(at);
            assert!(screen.hold_on(at), "{ms} ms");
            assert!(matches!(view.cover, Cover::Image(_)), "{ms} ms");
            assert_eq!(
                view.cover_id, old,
                "no new cover id: the cover does not move"
            );
        }
        // The art arrives 400 ms later: a new image with a new id, no longer held.
        let late = change + Duration::from_millis(400);
        artwork(&mut screen, 8, Some(png(20)), late);
        let view = screen.view(late);
        assert!(!screen.hold_on(late) && matches!(view.cover, Cover::Image(_)));
        assert!(view.cover_id > old);
    }

    #[test]
    fn without_art_after_the_hold_the_sleeve_shows_and_the_art_comes_over_it() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let change = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(status("Two", 7))), change);
        let held = screen.view(change).cover_id;
        let at = change + ART_HOLD;
        let view = screen.view(at);
        assert!(matches!(view.cover, Cover::Sleeve) && !screen.hold_on(at));
        assert_ne!(view.cover_id, held, "the sleeve is a change of cover");
        let sleeve = view.cover_id;
        artwork(
            &mut screen,
            8,
            Some(png(20)),
            at + Duration::from_millis(600),
        );
        let view = screen.view(at + Duration::from_millis(600));
        assert!(matches!(view.cover, Cover::Image(_)));
        assert!(view.cover_id > sleeve && view.cover_id > held);
    }

    #[test]
    fn a_second_title_while_waiting_keeps_the_old_cover_and_restarts_the_hold() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let old = screen.view(now).cover_id;
        let first = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(status("Two", 7))), first);
        let second = first + Duration::from_millis(1_200);
        screen.apply(Event::Status(Box::new(status("Three", 7))), second);
        let view = screen.view(second + Duration::from_millis(1_000));
        assert!(screen.hold_on(second + Duration::from_millis(1_000)) && view.cover_id == old);
        // Art of the earlier title (revision 8 bound to nothing newer) does not count for it.
        let view = screen.view(second + ART_HOLD);
        assert!(matches!(view.cover, Cover::Sleeve));
    }

    #[test]
    fn a_cover_held_for_an_earlier_track_does_not_come_back_after_the_sleeve() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("A", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let b = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(status("B", 7))), b);
        let c = b + ART_HOLD + Duration::from_millis(500);
        assert!(matches!(screen.view(c).cover, Cover::Sleeve));
        screen.apply(Event::Status(Box::new(status("C", 7))), c);
        assert!(!screen.hold_on(c), "no hold: B's hold had ended");
        assert!(matches!(screen.view(c).cover, Cover::Sleeve));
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

    fn bound(mut s: Status, revision: u64) -> Status {
        s.artwork_bound_revision = Some(revision);
        s
    }

    #[test]
    fn the_cover_the_daemon_binds_to_a_title_stays_however_fast_the_titles_follow_each_other() {
        // Searching a song and pressing play: two title changes within a second, the cover of the
        // song that stays arrives between them. It was dropped at the second change and, being no
        // newer than the boundary then, never came back.
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, bound(status("One", 7), 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let change = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(bound(status("Two", 7), 0))), change);
        assert!(
            is_sleeve(&screen, change),
            "the old cover goes with the old track"
        );
        let cover = change + Duration::from_millis(200);
        screen.apply(Event::Status(Box::new(bound(status("Two", 8), 8))), cover);
        artwork(&mut screen, 8, Some(png(20)), cover);
        assert!(!is_sleeve(&screen, cover));
        let second = change + Duration::from_millis(500);
        screen.apply(
            Event::Status(Box::new(bound(status("Three", 8), 8))),
            second,
        );
        assert!(!is_sleeve(&screen, second), "bound to this title: it stays");
        // A title whose cover has not come: the held one goes, however fresh it is.
        let third = second + Duration::from_millis(300);
        screen.apply(Event::Status(Box::new(bound(status("Four", 8), 0))), third);
        assert!(is_sleeve(&screen, third));
        // Its cover comes later and shows although its revision is no newer than before.
        artwork(
            &mut screen,
            9,
            Some(png(30)),
            third + Duration::from_secs(1),
        );
        assert!(!is_sleeve(&screen, third + Duration::from_secs(1)));
    }

    #[test]
    fn the_same_cover_arriving_again_under_a_new_url_is_the_one_the_daemon_binds() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, bound(status("One", 1), 1), now);
        artwork(&mut screen, 1, Some(png(10)), now);
        // The same image comes again as revision 2 before the next title.
        let later = now + Duration::from_secs(200);
        artwork(&mut screen, 2, Some(png(10)), later);
        let change = later + Duration::from_secs(5);
        screen.apply(Event::Status(Box::new(bound(status("Two", 2), 2))), change);
        assert!(
            !is_sleeve(&screen, change),
            "revision 2 is the one on the screen"
        );
    }

    #[test]
    fn a_cover_that_arrives_just_before_the_new_title_stays_with_the_new_track() {
        // Music Assistant may send the new cover before the new metadata: the cover shows for a
        // moment under the old title and must not be thrown away when the title changes.
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let later = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(status("One", 8))), later);
        artwork(&mut screen, 8, Some(png(20)), later);
        assert!(!is_sleeve(&screen, later));
        let change = later + Duration::from_millis(300);
        screen.apply(Event::Status(Box::new(status("Two", 8))), change);
        assert!(!is_sleeve(&screen, change), "the new cover is kept");
        // The cover the new track really gets later replaces it.
        artwork(
            &mut screen,
            9,
            Some(png(30)),
            change + Duration::from_secs(1),
        );
        assert!(!is_sleeve(&screen, change + Duration::from_secs(1)));
    }

    #[test]
    fn a_new_track_with_the_same_artwork_url_keeps_the_cover() {
        // Music Assistant sends an album's image once: the next track of it comes with the same
        // revision and the same url, and the cover that is on the screen is the right one.
        let (mut screen, now) = (Screen::new(), Instant::now());
        let with_url = |title: &str, url: &str| Status {
            artwork_url: Some(url.to_owned()),
            ..status(title, 7)
        };
        feed(&mut screen, with_url("One", "album-a"), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let later = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(with_url("Two", "album-a"))), later);
        assert!(!is_sleeve(&screen, later), "same url: the cover stays");
        // Another album's url: the old cover goes until the new image comes.
        let next = later + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(with_url("Three", "album-b"))), next);
        assert!(
            is_sleeve(&screen, next),
            "a new url: the old cover must not stay"
        );
    }

    #[test]
    fn two_quick_skips_into_an_album_never_bring_the_old_cover_back() {
        let with_url = |title: &str, url: &str| Status {
            artwork_url: Some(url.to_owned()),
            ..status(title, 7)
        };
        // The second title comes while the album's art is awaited, or once its sleeve shows.
        for (gap, waits) in [(500, true), (3_000, false)] {
            let (mut screen, start) = (Screen::new(), Instant::now());
            feed(&mut screen, with_url("One", "album-a"), start);
            artwork(&mut screen, 7, Some(png(10)), start);
            let now = start + Duration::from_secs(60);
            screen.apply(Event::Status(Box::new(with_url("Two", "album-b"))), now);
            let third = now + Duration::from_millis(gap);
            screen.apply(Event::Status(Box::new(with_url("Three", "album-b"))), third);
            for ms in (0..3_000).step_by(20) {
                let view = screen.view(third + Duration::from_millis(ms));
                let awaited = waits && Duration::from_millis(ms) < ART_HOLD;
                assert_eq!(view.awaiting, awaited, "{ms} ms after, {gap}");
                assert!(
                    awaited || matches!(view.cover, Cover::Sleeve),
                    "the old cover is back {ms} ms after, {gap}"
                );
            }
            // The album's art still counts when it comes.
            let late = third + Duration::from_millis(3_000);
            artwork(&mut screen, 8, Some(png(20)), late);
            assert!(!is_sleeve(&screen, late));
        }
    }

    #[test]
    fn a_skip_right_after_a_tracks_own_cover_drops_that_cover() {
        // The cover comes a few ms after its own title; skipping on within 1.5 s must not carry it
        // over to the next track.
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        let cover = now + Duration::from_millis(50);
        artwork(&mut screen, 7, Some(png(10)), cover);
        let skip = now + Duration::from_millis(900);
        screen.apply(Event::Status(Box::new(status("Two", 7))), skip);
        assert!(is_sleeve(&screen, skip));
    }

    #[test]
    fn a_cover_exactly_one_early_window_old_is_not_early() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        let later = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(status("One", 8))), later);
        artwork(&mut screen, 8, Some(png(20)), later);
        let change = later + EARLY_COVER;
        screen.apply(Event::Status(Box::new(status("Two", 8))), change);
        assert!(
            is_sleeve(&screen, change),
            "at the limit the cover is dropped"
        );
    }

    #[test]
    fn the_first_status_stamps_the_time_of_its_title() {
        // The screen is built long before the first status: a cover that follows that title within
        // the window is the title's own and must go with a skip, whatever the screen's age.
        let (mut screen, now) = (Screen::new(), Instant::now());
        let first = now + Duration::from_secs(1000);
        feed(&mut screen, status("One", 7), first);
        artwork(
            &mut screen,
            7,
            Some(png(10)),
            first + Duration::from_millis(300),
        );
        let skip = first + Duration::from_millis(600);
        screen.apply(Event::Status(Box::new(status("Two", 7))), skip);
        assert!(is_sleeve(&screen, skip));
    }

    #[test]
    fn an_old_cover_is_dropped_when_the_title_changes_long_after_it() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let later = now + Duration::from_secs(200);
        screen.apply(Event::Status(Box::new(status("Two", 7))), later);
        assert!(is_sleeve(&screen, later));
    }

    #[test]
    fn a_new_track_without_new_artwork_shows_the_sleeve() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        // The title changes, the revision still names the old cover.
        let later = now + Duration::from_secs(10);
        screen.apply(Event::Status(Box::new(status("Two", 7))), later);
        assert!(is_sleeve(&screen, later));
        // A later frame of the same track that names no new image changes nothing.
        screen.apply(Event::Status(Box::new(status("Two", 7))), later);
        assert!(is_sleeve(&screen, later));
        assert_eq!(screen.view(later).title, "Two");
    }

    #[test]
    fn artwork_arriving_late_replaces_the_sleeve_without_a_new_track() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let later = now + Duration::from_secs(10);
        screen.apply(Event::Status(Box::new(status("Two", 7))), later);
        assert!(is_sleeve(&screen, later));
        let before = screen.view(later).cover_id;
        screen.apply(Event::Status(Box::new(status("Two", 9))), later);
        artwork(&mut screen, 9, Some(png(200)), later);
        let view = screen.view(later);
        assert!(matches!(view.cover, Cover::Image(_)));
        assert_ne!(view.cover_id, before);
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
        let before = screen.view(now).cover_id;
        screen.apply(Event::Status(Box::new(status("One", 8))), now);
        artwork(&mut screen, 8, Some(png(10)), now);
        assert_eq!(screen.view(now).cover_id, before);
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
        let later = now + Duration::from_secs(4);
        assert!(matches!(screen.view(later).mode, Mode::Offline));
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
        assert_eq!(
            kind(&screen, now),
            Empty::Waiting,
            "daemon gone, no last track"
        );
    }

    #[test]
    fn a_screen_with_the_restart_flag_and_no_daemon_shows_the_restart_brand() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        screen.set_restart(true);
        assert_eq!(kind(&screen, now), Empty::Restart);
        screen.set_restart(false);
        screen.set_not_now(true);
        assert_eq!(kind(&screen, now), Empty::Stalled);
        screen.set_not_now(false);
        assert_eq!(kind(&screen, now), Empty::Waiting);
    }

    #[test]
    fn the_flag_loses_to_a_status() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        screen.set_restart(true);
        screen.apply(Event::Online, now);
        feed(&mut screen, status("One", 0), now);
        assert!(matches!(screen.view(now).mode, Mode::Playing));
        let mut idle = status("", 0);
        idle.state = State::Idle;
        feed(&mut screen, idle, now);
        assert_eq!(kind(&screen, now), Empty::Nothing);
    }

    #[test]
    fn the_daemon_has_answered_once_it_was_online_or_sent_a_status() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        assert!(!screen.answered(), "nothing yet");
        screen.apply(Event::Online, now);
        assert!(screen.answered(), "online alone is an answer");
        screen.apply(Event::Offline, now);
        assert!(!screen.answered(), "no status was ever kept");
        feed(&mut screen, status("One", 0), now);
        screen.apply(Event::Offline, now);
        assert!(screen.answered(), "a kept status stays an answer");
    }

    fn mode_at(screen: &Screen, now: Instant, secs: f32) -> &'static str {
        match screen.view(now + Duration::from_secs_f32(secs)).mode {
            Mode::Playing => "playing",
            Mode::Paused => "paused",
            Mode::Offline => "offline",
            Mode::Brand(_) => "brand",
        }
    }

    #[test]
    fn a_lost_link_with_a_last_track_shows_offline_only_after_three_seconds() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 0), now);
        screen.apply(Event::Offline, now);
        assert_eq!(mode_at(&screen, now, 2.9), "playing", "the flicker guard");
        assert_eq!(mode_at(&screen, now, 3.0), "offline");
        let view = screen.view(now + Duration::from_secs(5));
        assert_eq!(view.title, "One", "the last track stays");
        assert!(!view.playing);
        screen.apply(Event::Online, now + Duration::from_secs(6));
        assert_eq!(mode_at(&screen, now, 6.0), "playing", "recovery is at once");
    }

    #[test]
    fn every_status_gets_the_next_sequence_number() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        assert_eq!(screen.view(now).status_seq, 0);
        feed(&mut screen, status("One", 0), now);
        assert_eq!(screen.view(now).status_seq, 1);
        feed(&mut screen, status("One", 0), now);
        assert_eq!(screen.view(now).status_seq, 2);
    }

    #[test]
    fn a_zero_length_counts_as_no_length() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut s = status("One", 0);
        (s.duration_ms, s.progress_ms) = (Some(0), Some(5));
        feed(&mut screen, s, now);
        let view = screen.view(now);
        assert_eq!((view.duration_ms, view.position_ms), (None, None));
        assert_eq!(view.progress, 0.0);
    }

    #[test]
    fn a_lost_link_while_paused_keeps_the_paused_look_through_the_guard() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut paused = status("One", 0);
        paused.state = State::Paused;
        feed(&mut screen, paused, now);
        screen.apply(Event::Offline, now);
        assert_eq!(mode_at(&screen, now, 2.9), "paused");
        assert_eq!(mode_at(&screen, now, 3.0), "offline");
    }

    #[test]
    fn the_daemon_reporting_connecting_or_error_after_a_track_is_offline_too() {
        for state in [State::Connecting, State::Error] {
            let (mut screen, now) = (Screen::new(), Instant::now());
            feed(&mut screen, status("One", 0), now);
            let mut s = status("", 0);
            s.state = state;
            s.title = None;
            screen.apply(Event::Status(Box::new(s)), now);
            assert_eq!(mode_at(&screen, now, 1.0), "playing", "{state:?}: guard");
            assert_eq!(mode_at(&screen, now, 3.5), "offline", "{state:?}");
            assert_eq!(screen.view(now).title, "One");
            feed(&mut screen, status("One", 0), now + Duration::from_secs(4));
            assert_eq!(mode_at(&screen, now, 4.0), "playing");
        }
    }

    #[test]
    fn the_cover_stays_when_the_grace_runs_out() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 3), now);
        artwork(&mut screen, 3, Some(png(10)), now);
        screen.apply(Event::Offline, now);
        let later = now + Duration::from_secs(3);
        assert!(!is_sleeve(&screen, later), "the cover stays while offline");
    }

    #[test]
    fn a_resent_unchanged_status_keeps_the_play_head_going() {
        // The daemon resends the same snapshot every second; the position is the one of the last
        // metadata update, so it must not become the new base each time.
        let (mut screen, now) = (Screen::new(), Instant::now());
        let at = |s: &Screen, ms: u64| s.view(now + Duration::from_millis(ms)).position_ms;
        feed(&mut screen, status("One", 0), now);
        for second in 1..=3 {
            let later = now + Duration::from_secs(second);
            screen.apply(Event::Status(Box::new(status("One", 0))), later);
        }
        assert_eq!(at(&screen, 3_500), Some(13_500));
    }

    #[test]
    fn a_new_base_from_the_daemon_moves_the_play_head() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 0), now);
        let at = |s: &Screen, ms: u64| s.view(now + Duration::from_millis(ms)).position_ms;
        let later = now + Duration::from_secs(5);
        // A seek to a new position.
        let mut seek = status("One", 0);
        seek.progress_ms = Some(90_000);
        screen.apply(Event::Status(Box::new(seek)), later);
        assert_eq!(at(&screen, 6_000), Some(91_000));
        // A seek back to the same number is told by the metadata revision.
        let mut again = status("One", 0);
        again.progress_ms = Some(90_000);
        again.metadata_revision = 1;
        screen.apply(Event::Status(Box::new(again)), now + Duration::from_secs(8));
        assert_eq!(at(&screen, 8_500), Some(90_500));
        // Pausing and resuming at the same number re-bases too.
        let mut paused = status("One", 0);
        paused.progress_ms = Some(90_000);
        paused.metadata_revision = 1;
        paused.state = State::Paused;
        screen.apply(
            Event::Status(Box::new(paused)),
            now + Duration::from_secs(9),
        );
        let mut resumed = status("One", 0);
        resumed.progress_ms = Some(90_000);
        resumed.metadata_revision = 1;
        screen.apply(
            Event::Status(Box::new(resumed)),
            now + Duration::from_secs(20),
        );
        assert_eq!(at(&screen, 20_250), Some(90_250));
    }

    #[test]
    fn the_position_stops_while_the_link_is_lost() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 0), now);
        screen.apply(Event::Offline, now + Duration::from_secs(2));
        let at = |s: u64| screen.view(now + Duration::from_secs(s)).position_ms;
        assert_eq!(at(2), Some(12_000));
        assert_eq!(at(20), Some(12_000));
    }

    #[test]
    fn an_idle_daemon_with_a_gone_link_is_waiting_at_once() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut idle = status("", 0);
        idle.state = State::Idle;
        feed(&mut screen, idle, now);
        screen.apply(Event::Offline, now);
        assert_eq!(kind(&screen, now), Empty::Waiting);
    }

    #[test]
    fn the_view_carries_the_reported_output_delay() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        assert_eq!(screen.view(now).output_delay_ms, 0);
        let mut s = status("One", 1);
        s.output_delay_ms = 120;
        feed(&mut screen, s.clone(), now);
        assert_eq!(screen.view(now).output_delay_ms, 120);
        s.output_delay_ms = 130;
        feed(&mut screen, s, now);
        assert_eq!(screen.view(now).output_delay_ms, 130);
    }

    #[test]
    fn the_identity_comes_from_the_status() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut s = status("", 0);
        s.state = State::Connecting;
        s.server = "192.0.2.10:8927".to_owned();
        s.player_name = "Living Room".to_owned();
        feed(&mut screen, s.clone(), now);
        let view = screen.view(now);
        assert_eq!(view.server, "192.0.2.10:8927");
        assert_eq!(view.player, "Living Room");
        s.server = "192.0.2.11:8927".to_owned();
        feed(&mut screen, s, now);
        assert_eq!(screen.view(now).server, "192.0.2.11:8927");
    }

    #[test]
    fn the_last_identity_stays_while_the_daemon_is_gone() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let mut s = status("One", 0);
        s.server = "192.0.2.10:8927".to_owned();
        s.player_name = "Living Room".to_owned();
        feed(&mut screen, s.clone(), now);
        s.player_name = "Kitchen".to_owned();
        feed(&mut screen, s, now);
        screen.apply(Event::Offline, now);
        let view = screen.view(now + Duration::from_secs(4));
        assert!(matches!(view.mode, Mode::Offline));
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

    fn colours(title: &str, dark: [u8; 3]) -> Status {
        let mut s = status(title, 0);
        s.color = Some(Colors {
            background_dark: Some(dark),
            ..Colors::default()
        });
        s
    }

    #[test]
    fn empty_colours_between_songs_hold_the_old_palette() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let brand = screen.view(now).palette;
        feed(&mut screen, colours("One", [10, 40, 20]), now);
        let one = screen.view(now).palette;
        assert_ne!(one, brand);
        // The server sends an all-empty colour object for about a second between two songs.
        let mut gap = status("Two", 0);
        gap.color = Some(Colors::default());
        let later = now + Duration::from_millis(1000);
        feed(&mut screen, gap, later);
        assert_eq!(screen.view(later).palette, one);
        feed(
            &mut screen,
            colours("Two", [60, 20, 40]),
            later + Duration::from_millis(1000),
        );
        let two = screen.view(later + Duration::from_millis(1000)).palette;
        assert_ne!(two, one);
        assert_ne!(two, brand);
    }

    #[test]
    fn the_scene_colours_hold_over_an_empty_colour_object() {
        use crate::plane::colours::derive;
        let (mut screen, now) = (Screen::new(), Instant::now());
        let one = colours("One", [10, 40, 20]);
        feed(&mut screen, one.clone(), now);
        let held = derive(one.color.as_ref());
        assert_eq!(screen.view(now).scene, held);
        let mut gap = status("One", 0);
        gap.color = Some(Colors::default());
        feed(&mut screen, gap, now);
        let end = now + COLOUR_HOLD;
        assert_eq!(
            screen.view(end - Duration::from_millis(1)).scene,
            held,
            "no brand flash between two songs"
        );
        assert_eq!(screen.view(end).scene, derive(None));
    }

    #[test]
    fn a_new_palette_changes_the_scene_at_once() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, colours("One", [10, 40, 20]), now);
        let one = screen.view(now).scene;
        let two = colours("Two", [60, 20, 40]);
        feed(&mut screen, two.clone(), now);
        assert_ne!(screen.view(now).scene, one);
        assert_eq!(
            screen.view(now).scene,
            crate::plane::colours::derive(two.color.as_ref())
        );
    }

    #[test]
    fn empty_colours_end_on_the_brand_palette_after_the_hold() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let brand = screen.view(now).palette;
        feed(&mut screen, colours("One", [10, 40, 20]), now);
        let mut gap = status("One", 0);
        gap.color = Some(Colors::default());
        feed(&mut screen, gap.clone(), now);
        // The repeated snapshot does not restart the hold.
        let end = now + Duration::from_millis(2000);
        feed(&mut screen, gap, end - Duration::from_millis(500));
        assert_ne!(screen.view(end - Duration::from_millis(1)).palette, brand);
        assert_eq!(screen.view(end).palette, brand);
    }

    #[test]
    fn no_colours_at_all_return_to_the_brand_palette_at_once() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        let brand = screen.view(now).palette;
        feed(&mut screen, colours("One", [10, 40, 20]), now);
        let mut stopped = status("One", 0);
        stopped.color = None;
        feed(&mut screen, stopped, now);
        assert_eq!(screen.view(now).palette, brand);
    }

    /// A viz event announcing a steady beat every 500 ms from 400 ms on, `count` beats.
    fn steady_beats(now: Instant, count: u64) -> Event {
        let beats: Vec<String> = (0..count)
            .map(|k| format!(r#"{{"in_ms":{},"downbeat":false}}"#, 400 + 500 * k))
            .collect();
        let json = format!(r#"{{"beats":[{}]}}"#, beats.join(","));
        Event::Viz(Box::new(crate::viz::Batch::parse(&json, now).expect("viz")))
    }

    #[test]
    fn announced_beats_reach_the_cover_and_a_lost_link_forgets_them() {
        let now = Instant::now();
        let after = |ms: u64| now + Duration::from_millis(ms);
        let mut screen = Screen::new();
        screen.apply(steady_beats(now, 6), now);
        let (mut early, mut dip, mut pop) = (0.0_f32, 0.0_f32, 0.0_f32);
        for ms in (0..=3_000).step_by(20) {
            let nod = screen.react(after(ms), true, false).nod;
            if ms <= 300 {
                early = early.max(nod.abs());
            }
            // The sixth beat is the second that counts (the fifth is the first, the fourth
            // enters): it nods at half strength.
            if (2_800..=2_870).contains(&ms) {
                dip = dip.min(nod);
            }
            if (2_900..=2_960).contains(&ms) {
                pop = pop.max(nod);
            }
        }
        assert!(early < 0.01, "not yet: {early}");
        assert!(dip < 0.0, "the dip before it: {dip}");
        assert!(pop > 0.15, "the pop after it: {pop}");

        let mut screen = Screen::new();
        screen.apply(steady_beats(now, 6), now);
        screen.apply(Event::Offline, now);
        let mut seen = 0.0_f32;
        for ms in (0..=3_000).step_by(20) {
            seen = seen.max(screen.react(after(ms), true, false).nod.abs());
        }
        assert!(seen < 0.01, "forgotten: {seen}");
    }

    #[test]
    fn a_clear_from_a_moment_on_leaves_the_running_effects_alone() {
        let now = Instant::now();
        let after = |ms: u64| now + Duration::from_millis(ms);
        let mut screen = Screen::new();
        let loud = r#"{"loudness":[{"in_ms":0,"level":50000}]}"#;
        let mut level = 0.0;
        for ms in (0..=4_000).step_by(30) {
            let batch = crate::viz::Batch::parse(loud, after(ms)).unwrap();
            screen.apply(Event::Viz(Box::new(batch)), after(ms));
            level = screen.react(after(ms), true, false).loudness;
        }
        assert!(level > 0.3, "{level}");
        let from =
            crate::viz::Batch::parse(r#"{"clear":{"from_in_ms":600}}"#, after(4_000)).unwrap();
        screen.apply(Event::Viz(Box::new(from)), after(4_000));
        // The data keeps coming: 1.5 s on, the effects are still where they were. A cleared
        // engine would be falling over 1.8 s, and have to qualify again.
        let mut kept = 0.0;
        for ms in (4_030..=5_500).step_by(30) {
            let batch = crate::viz::Batch::parse(loud, after(ms)).unwrap();
            screen.apply(Event::Viz(Box::new(batch)), after(ms));
            kept = screen.react(after(ms), true, false).loudness;
        }
        assert!(kept > 0.9 * level, "kept {kept} of {level}");
        let all = crate::viz::Batch::parse(r#"{"clear":"all"}"#, after(5_600)).unwrap();
        screen.apply(Event::Viz(Box::new(all)), after(5_600));
        let gone = screen.react(after(9_000), true, false).loudness;
        assert!(gone < 0.1, "{gone}");
    }

    #[test]
    fn a_pause_voids_the_frames_announced_ahead_and_a_resume_starts_clean() {
        let now = Instant::now();
        let after = |ms: u64| now + Duration::from_millis(ms);
        let mut screen = Screen::new();
        feed(&mut screen, status("One", 0), now);
        // Twelve beats are announced up to six seconds ahead.
        screen.apply(steady_beats(now, 12), now);
        for ms in (0..=1_000).step_by(20) {
            screen.react(after(ms), true, false);
        }
        let mut paused = status("One", 0);
        paused.state = State::Paused;
        screen.apply(Event::Status(Box::new(paused)), after(1_000));
        for ms in (1_000..=1_500).step_by(20) {
            screen.react(after(ms), false, false);
        }
        // The same track plays on after a short pause: the daemon sends fresh frames, the old
        // ones (dated for the time before the pause) must not fire.
        screen.apply(Event::Status(Box::new(status("One", 0))), after(1_500));
        let (mut nod, mut ring) = (0.0_f32, 0.0_f32);
        for ms in (1_500..=7_000).step_by(20) {
            let r = screen.react(after(ms), true, false);
            nod = nod.max(r.nod.abs());
            ring = ring.max(r.ring);
        }
        assert!(nod < 0.05 && ring < 0.05, "stale beats fired: {nod} {ring}");
    }

    #[test]
    fn a_status_update_while_playing_keeps_the_frames_announced_ahead() {
        let now = Instant::now();
        let after = |ms: u64| now + Duration::from_millis(ms);
        let mut screen = Screen::new();
        feed(&mut screen, status("One", 0), now);
        screen.apply(steady_beats(now, 12), now);
        // The daemon repeats the status of the playing track (position, volume): nothing is voided.
        screen.apply(Event::Status(Box::new(status("One", 0))), after(500));
        let mut nod = 0.0_f32;
        for ms in (0..=5_000).step_by(20) {
            nod = nod.max(screen.react(after(ms), true, false).nod);
        }
        assert!(nod > 0.1, "the beats were voided: {nod}");
    }

    #[test]
    fn the_reported_beat_reaction_sets_how_far_the_cover_nods() {
        use crate::react::Intensity;
        let now = Instant::now();
        let after = |ms: u64| now + Duration::from_millis(ms);
        let nod_with = |level: &str| {
            let mut screen = Screen::new();
            let json = format!(r#"{{"state":"playing","beat_reaction":"{level}"}}"#);
            screen.apply(Event::Status(Box::new(Status::parse(&json).unwrap())), now);
            screen.apply(steady_beats(now, 9), now);
            // Walk through the beats so the followers and the gain glide get their time.
            let mut nod = 0.0;
            for ms in (0..=4_800).step_by(20) {
                nod = screen.react(after(ms), true, false).nod.max(nod);
            }
            (nod, screen.view(now).beat_reaction)
        };
        let (off, off_view) = nod_with("off");
        let (subtle, _) = nod_with("subtle");
        let (lively, lively_view) = nod_with("lively");
        assert_eq!((off_view, lively_view), (Intensity::Off, Intensity::Lively));
        assert!(off < 0.01, "off does not nod: {off}");
        assert!(subtle > 0.05 && subtle < lively, "{subtle} < {lively}");
        assert_eq!(
            Screen::new().view(now).beat_reaction,
            Intensity::Lively,
            "no status yet"
        );
    }

    #[test]
    fn a_title_bound_to_a_later_cover_counts_only_that_one_and_newer() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        screen.apply(Event::Status(Box::new(bound(status("Two", 7), 9))), now);
        assert_eq!(screen.boundary, 8);
    }

    #[test]
    fn a_bound_revision_without_an_image_on_the_screen_is_not_an_early_cover() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        // Bytes that are no image: the revision is known, nothing shows.
        artwork(&mut screen, 7, Some(vec![1, 2, 3]), now);
        screen.apply(Event::Status(Box::new(bound(status("Two", 7), 7))), now);
        assert_eq!((screen.boundary, screen.bytes.is_some()), (6, false));
    }

    #[test]
    fn the_same_bytes_at_the_boundary_do_not_move_the_images_revision() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        screen.bytes = Some(vec![1]);
        (screen.boundary, screen.image_rev) = (5, 3);
        artwork(&mut screen, 5, Some(vec![1]), now);
        assert_eq!(screen.image_rev, 3);
    }

    #[test]
    fn the_sleeve_after_a_held_cover_has_the_next_id_and_the_speed_is_a_factor() {
        let (mut screen, now) = (Screen::new(), Instant::now());
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let change = now + Duration::from_secs(200);
        let next = Status {
            playback_speed: Some(1500),
            ..status("Two", 7)
        };
        screen.apply(Event::Status(Box::new(next)), change);
        let held = screen.view(change);
        assert_eq!(held.speed, 1.5);
        let sleeve = screen.view(change + ART_HOLD + Duration::from_millis(1));
        assert_eq!(sleeve.cover_id, held.cover_id + 1);
    }

    /// Milliseconds after the first title, long after it.
    fn late(now: Instant, ms: u64) -> Instant {
        now + Duration::from_secs(200) + Duration::from_millis(ms)
    }

    /// A screen with the title "One" and its cover, revision 7.
    fn with_cover(now: Instant) -> Screen {
        let mut screen = Screen::starting(now);
        feed(&mut screen, status("One", 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        screen
    }

    const EARLY_MS: u64 = EARLY_COVER.as_millis() as u64;

    #[test]
    fn an_early_cover_waits_for_its_title() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        let old = screen.view(now).cover_id;
        artwork(&mut screen, 8, Some(png(20)), late(now, 0));
        for ms in [0, 299, EARLY_MS - 1] {
            assert_eq!(screen.view(late(now, ms)).cover_id, old, "{ms} ms");
        }
        screen.apply(Event::Status(Box::new(status("Two", 8))), late(now, 300));
        let view = screen.view(late(now, 300));
        assert!(view.cover_id > old && !view.awaiting);
        assert!(matches!(view.cover, Cover::Image(_)));
        // Once taken it does not come a second time.
        let after = screen.view(late(now, 2 * EARLY_MS));
        assert_eq!(after.cover_id, view.cover_id);
    }

    #[test]
    fn an_early_cover_without_a_title_replaces_the_old_one() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        let old = screen.view(now);
        artwork(&mut screen, 8, Some(png(20)), late(now, 0));
        let view = screen.view(late(now, EARLY_MS));
        assert!(view.cover_id > old.cover_id);
        assert!(matches!(view.cover, Cover::Image(image) if image.data[0] == 20));
        assert_eq!(view.track, old.track);
        // The next event takes it over under the same id.
        screen.apply(
            Event::Status(Box::new(status("One", 8))),
            late(now, EARLY_MS + 10),
        );
        let after = screen.view(late(now, EARLY_MS + 10));
        assert_eq!(after.cover_id, view.cover_id);
        assert!(matches!(after.cover, Cover::Image(image) if image.data[0] == 20));
    }

    #[test]
    fn a_cover_is_early_from_exactly_one_window_after_the_title() {
        for (ms, waits) in [(EARLY_MS - 1, false), (EARLY_MS, true)] {
            let now = Instant::now();
            let mut screen = Screen::starting(now);
            feed(&mut screen, status("One", 7), now);
            artwork(&mut screen, 7, Some(png(10)), now);
            let old = screen.view(now).cover_id;
            let at = now + Duration::from_millis(ms);
            artwork(&mut screen, 8, Some(png(20)), at);
            assert_eq!(screen.view(at).cover_id == old, waits, "{ms} ms");
        }
    }

    #[test]
    fn an_early_cover_is_not_that_of_a_title_without_artwork() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        artwork(&mut screen, 8, Some(png(20)), late(now, 0));
        screen.apply(
            Event::Status(Box::new(bound(status("Two", 8), 0))),
            late(now, 100),
        );
        assert!(screen.view(late(now, 100)).awaiting);
        let view = screen.view(late(now, 100) + ART_HOLD);
        assert!(matches!(view.cover, Cover::Sleeve));
    }

    #[test]
    fn what_has_waited_in_vain_belongs_to_the_old_title() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        artwork(&mut screen, 8, Some(png(20)), late(now, 0));
        screen.apply(Event::Status(Box::new(status("One", 8))), late(now, 3_000));
        artwork(&mut screen, 9, Some(png(30)), late(now, 5_000));
        // The third cover keeps its id as the next event takes it over.
        let shown = screen.view(late(now, 8_000));
        assert!(matches!(&shown.cover, Cover::Image(image) if image.data[0] == 30));
        screen.apply(Event::Status(Box::new(status("Two", 9))), late(now, 8_000));
        let view = screen.view(late(now, 8_000));
        assert!(view.awaiting && view.cover_id == shown.cover_id);
        let view = screen.view(late(now, 8_000) + ART_HOLD);
        assert!(matches!(view.cover, Cover::Sleeve), "not the new title's");
    }

    #[test]
    fn an_early_clear_waits_too() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        let old = screen.view(now).cover_id;
        artwork(&mut screen, 8, None, late(now, 0));
        let view = screen.view(late(now, EARLY_MS - 1));
        assert!(matches!(view.cover, Cover::Image(_)) && view.cover_id == old);
        let view = screen.view(late(now, EARLY_MS));
        assert!(matches!(view.cover, Cover::Sleeve) && view.cover_id != old);
    }

    #[test]
    fn a_title_after_an_early_clear_awaits_its_art() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        artwork(&mut screen, 8, None, late(now, 0));
        screen.apply(Event::Status(Box::new(status("Two", 8))), late(now, 100));
        assert!(screen.view(late(now, 100)).awaiting);
        assert!(screen.view(late(now, EARLY_MS + 50)).awaiting);
    }

    #[test]
    fn an_image_after_an_early_clear_waits_with_it() {
        // After a clear the daemon binds the next image at once, though it may be the next title's.
        for binds in [false, true] {
            let now = Instant::now();
            let mut screen = with_cover(now);
            let old = screen.view(now).cover_id;
            artwork(&mut screen, 8, None, late(now, 0));
            let next = match binds {
                true => bound(status("One", 9), 9),
                false => status("One", 9),
            };
            screen.apply(Event::Status(Box::new(next.clone())), late(now, 200));
            artwork(&mut screen, 9, Some(png(20)), late(now, 200));
            screen.apply(Event::Status(Box::new(next)), late(now, 300));
            let view = screen.view(late(now, EARLY_MS - 1));
            assert_eq!(view.cover_id, old, "binds {binds}");
            // It waits with the clear's clock, not with its own.
            let view = screen.view(late(now, EARLY_MS));
            assert!(view.cover_id > old && matches!(view.cover, Cover::Image(_)));
        }
    }

    #[test]
    fn the_same_image_again_ends_an_early_clear() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        let old = screen.view(now).cover_id;
        artwork(&mut screen, 8, None, late(now, 0));
        artwork(&mut screen, 9, Some(png(10)), late(now, 200));
        let view = screen.view(late(now, EARLY_MS));
        assert!(view.cover_id == old && matches!(view.cover, Cover::Image(_)));
    }

    #[test]
    fn the_bound_image_counts_at_once() {
        for status_first in [true, false] {
            let now = Instant::now();
            let mut screen = with_cover(now);
            let old = screen.view(now).cover_id;
            let binds = Event::Status(Box::new(bound(status("One", 8), 8)));
            if status_first {
                screen.apply(binds, late(now, 0));
                artwork(&mut screen, 8, Some(png(20)), late(now, 0));
            } else {
                artwork(&mut screen, 8, Some(png(20)), late(now, 0));
                assert_eq!(screen.view(late(now, 0)).cover_id, old);
                screen.apply(binds, late(now, 0));
            }
            assert!(screen.view(late(now, 0)).cover_id > old, "{status_first}");
        }
    }

    #[test]
    fn an_early_cover_older_than_the_bound_one_is_dropped() {
        let now = Instant::now();
        let mut screen = with_cover(now);
        let old = screen.view(now).cover_id;
        artwork(&mut screen, 8, Some(png(20)), late(now, 0));
        screen.apply(
            Event::Status(Box::new(bound(status("Two", 8), 9))),
            late(now, 100),
        );
        let view = screen.view(late(now, 100));
        assert!(view.awaiting && view.cover_id == old);
        let view = screen.view(late(now, 100) + ART_HOLD);
        assert!(matches!(view.cover, Cover::Sleeve), "it does not come back");
    }

    #[test]
    fn an_early_cover_waits_on_when_the_title_keeps_the_shown_one() {
        let now = Instant::now();
        let mut screen = Screen::starting(now);
        feed(&mut screen, bound(status("One", 7), 7), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        let old = screen.view(now).cover_id;
        screen.apply(
            Event::Status(Box::new(bound(status("Two", 7), 7))),
            late(now, 0),
        );
        let view = screen.view(late(now, 0));
        assert!(view.cover_id == old && !view.awaiting);
    }

    #[test]
    fn a_title_awaits_its_art_also_after_a_sleeve() {
        let now = Instant::now();
        let mut screen = Screen::starting(now);
        feed(&mut screen, status("One", 7), now);
        assert!(!screen.view(now).awaiting, "the first track");
        for title in ["Two", "Three"] {
            let at = late(now, if title == "Two" { 0 } else { 9_000 });
            screen.apply(Event::Status(Box::new(status(title, 7))), at);
            assert!(screen.view(at).awaiting);
            assert!(
                screen
                    .view(at + ART_HOLD - Duration::from_millis(1))
                    .awaiting
            );
            let after = screen.view(at + ART_HOLD);
            assert!(!after.awaiting && matches!(after.cover, Cover::Sleeve));
        }
        let at = late(now, 20_000);
        screen.apply(Event::Status(Box::new(status("Four", 8))), at);
        artwork(&mut screen, 8, Some(png(20)), at);
        assert!(!screen.view(at).awaiting, "it has come");
    }

    const GREEN: [u8; 3] = [10, 40, 20];
    const WINE: [u8; 3] = [60, 20, 40];

    fn scene_of(status: &Status) -> Scene {
        crate::plane::colours::derive(status.color.as_ref())
    }

    /// `title` with an all-empty colour object, or with none at all.
    fn no_colours(title: &str, object: bool) -> Status {
        Status {
            color: object.then(Colors::default),
            ..status(title, 0)
        }
    }

    #[test]
    fn an_early_palette_waits_for_its_title() {
        let (one, wine) = (colours("One", GREEN), colours("One", WINE));
        for early in [wine, no_colours("One", false)] {
            let now = Instant::now();
            let mut screen = Screen::starting(now);
            feed(&mut screen, one.clone(), now);
            for ms in [0, 1_000] {
                // The snapshot comes again and does not start the wait anew.
                screen.apply(Event::Status(Box::new(early.clone())), late(now, ms));
            }
            let seen = |screen: &Screen, ms| screen.view(late(now, ms)).scene;
            assert_eq!(seen(&screen, EARLY_MS - 1), scene_of(&one));
            assert_eq!(seen(&screen, EARLY_MS), scene_of(&early), "no title came");
            let two = Status {
                title: Some("Two".to_owned()),
                ..early.clone()
            };
            screen.apply(Event::Status(Box::new(two)), late(now, 1_200));
            assert_eq!(seen(&screen, 1_200), scene_of(&early), "its title came");
        }
    }

    #[test]
    fn an_early_palette_is_its_title_s_also_when_that_says_empty() {
        let now = Instant::now();
        let mut screen = Screen::starting(now);
        feed(&mut screen, colours("One", GREEN), now);
        let early = colours("One", WINE);
        screen.apply(Event::Status(Box::new(early.clone())), late(now, 0));
        screen.apply(
            Event::Status(Box::new(no_colours("Two", true))),
            late(now, 100),
        );
        assert_eq!(screen.view(late(now, 100)).scene, scene_of(&early));
    }

    #[test]
    fn a_late_palette_after_an_empty_object_counts_at_once() {
        let now = Instant::now();
        let mut screen = Screen::starting(now);
        feed(&mut screen, colours("One", GREEN), now);
        for ms in [0, 1_600] {
            let gap = Event::Status(Box::new(no_colours("Two", true)));
            screen.apply(gap, late(now, ms));
        }
        let two = colours("Two", WINE);
        let at = late(now, 1_700);
        screen.apply(Event::Status(Box::new(two.clone())), at);
        assert_eq!(screen.view(at).scene, scene_of(&two));
        // Over the fallback too.
        let gap = Event::Status(Box::new(no_colours("Two", true)));
        screen.apply(gap, late(now, 10_000));
        let three = colours("Two", GREEN);
        let at = late(now, 12_000);
        screen.apply(Event::Status(Box::new(three.clone())), at);
        assert_eq!(screen.view(at).scene, scene_of(&three));
    }

    #[test]
    fn a_palette_after_a_gap_at_the_end_of_a_title_waits_for_the_next() {
        let now = Instant::now();
        let mut screen = Screen::starting(now);
        let one = colours("One", GREEN);
        feed(&mut screen, one.clone(), now);
        let gap = Event::Status(Box::new(no_colours("One", true)));
        screen.apply(gap, late(now, 0));
        let early = Event::Status(Box::new(colours("One", WINE)));
        screen.apply(early, late(now, 500));
        assert_eq!(screen.view(late(now, 500)).scene, scene_of(&one));
    }

    #[test]
    fn the_same_cover_keeps_its_colours_without_a_palette() {
        for object in [true, false] {
            let now = Instant::now();
            let url = |mut s: Status, url: &str| {
                s.artwork_url = Some(url.to_owned());
                s.artwork_revision = 7;
                Event::Status(Box::new(s))
            };
            let mut screen = Screen::starting(now);
            let one = colours("One", GREEN);
            screen.apply(Event::Online, now);
            screen.apply(url(one.clone(), "a"), now);
            artwork(&mut screen, 7, Some(png(10)), now);
            let same = screen.view(now).cover_id;
            screen.apply(url(no_colours("Two", object), "a"), late(now, 0));
            let view = screen.view(late(now, 10_000));
            assert_eq!((view.scene, view.cover_id), (scene_of(&one), same));
            assert!(!view.awaiting);
            // Another album: its own hold, from its own title.
            let next = late(now, 10_000);
            screen.apply(url(no_colours("Three", true), "b"), next);
            let before = screen.view(next + COLOUR_HOLD - Duration::from_millis(1));
            assert_eq!(before.scene, scene_of(&one));
            let end = screen.view(next + COLOUR_HOLD);
            assert_eq!(end.scene, scene_of(&no_colours("", false)));
        }
    }

    #[test]
    fn a_palette_that_differs_counts_at_once_on_the_same_cover() {
        let now = Instant::now();
        let mut screen = Screen::starting(now);
        let with = |mut s: Status| {
            s.artwork_url = Some("a".to_owned());
            s
        };
        feed(&mut screen, with(colours("One", GREEN)), now);
        artwork(&mut screen, 7, Some(png(10)), now);
        feed(&mut screen, with(no_colours("Two", true)), late(now, 0));
        let two = with(colours("Two", WINE));
        feed(&mut screen, two.clone(), late(now, 400));
        assert_eq!(screen.view(late(now, 400)).scene, scene_of(&two));
    }

    #[test]
    fn two_screens_started_at_different_times_react_alike() {
        // Beats every 500 ms, a loudness and a spectrum every 50 ms, all announced at once.
        let beats: Vec<String> = (0..10)
            .map(|k| format!(r#"{{"in_ms":{},"downbeat":{}}}"#, 400 + 500 * k, k % 4 == 0))
            .collect();
        let (mut loud, mut bins) = (Vec::new(), Vec::new());
        for k in 0..100 {
            let level = 30_000 + (k * 4_000) % 20_000;
            loud.push(format!(r#"{{"in_ms":{},"level":{level}}}"#, 50 * k));
            bins.push(format!(
                r#"{{"in_ms":{},"bins":[{}]}}"#,
                50 * k,
                [level; 16].map(|b| b.to_string()).join(",")
            ));
        }
        let json = format!(
            r#"{{"stream":{{"beat":true,"downbeats":true,"loudness":true,"f_peak":false,"peak":false,"spectrum":16}},"beats":[{}],"loudness":[{}],"spectrum":[{}]}}"#,
            beats.join(","),
            loud.join(","),
            bins.join(",")
        );
        let run = |base: Instant| {
            let at = |ms: u64| base + Duration::from_millis(ms);
            let mut screen = Screen::starting(base);
            feed(&mut screen, status("Harbour", 1), at(0));
            let batch = crate::viz::Batch::parse(&json, at(0)).expect("viz");
            screen.apply(Event::Viz(Box::new(batch)), at(0));
            (0..=5_000)
                .step_by(16)
                .map(|ms| {
                    let view = screen.view(at(ms));
                    let reaction = screen.react(at(ms), view.playing, false);
                    (ms, reaction, view.position_ms)
                })
                .collect::<Vec<_>>()
        };
        let base = Instant::now();
        let (one, two) = (run(base), run(base + Duration::from_millis(1_234)));
        assert!(one.iter().any(|(_, r, _)| r.ring > 0.1), "the beats show");
        for (a, b) in one.iter().zip(&two) {
            assert_eq!(a, b);
        }
    }

    #[test]
    fn every_mode_answers_every_question() {
        use Empty::{Connecting, Error, Nothing, Restart, Stalled, Waiting};
        use Link::{Connected, Unreachable};
        // (mode, has a track, reachable, the server row, waiting for the first status)
        let table = [
            (Mode::Playing, true, true, Connected, false),
            (Mode::Paused, true, true, Connected, false),
            (Mode::Offline, false, false, Unreachable, false),
            (Mode::Brand(Waiting), false, false, Connected, true),
            (
                Mode::Brand(Connecting),
                false,
                true,
                Link::Connecting,
                false,
            ),
            (Mode::Brand(Nothing), false, true, Connected, false),
            (Mode::Brand(Error), false, true, Connected, false),
            (Mode::Brand(Restart), false, false, Connected, false),
            (Mode::Brand(Stalled), false, false, Connected, false),
        ];
        for (mode, track, reachable, link, waiting) in table {
            assert_eq!(mode.has_track(), track, "{mode:?}");
            assert_eq!(mode.reachable(), reachable, "{mode:?}");
            assert_eq!(mode.link(), link, "{mode:?}");
            assert_eq!(mode.waiting(), waiting, "{mode:?}");
        }
    }
}
