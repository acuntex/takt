//! The screens without a track: what they say, where each piece stands below the plane, the slow
//! ring through the sky's dots and the dots that run behind a waiting title. Pure; the stage draws
//! it.

use super::layout::Layout;
use super::title;
use crate::draw::Rect;
use crate::screen::Empty;

/// The hint under the plane: its size, its first baseline below the plane and from one to the next.
/// It stands in the title's column.
pub const HINT_SIZE: i32 = 36;
pub const HINT_BELOW: f32 = 150.0;
pub const HINT_PITCH: f32 = 50.0;
/// The identity row: its size, how far below the hint's last line's pitch it lies, its dot and
/// where its words start.
pub const IDENTITY_SIZE: i32 = 28;
pub const IDENTITY_GAP: f32 = 14.0;
pub const IDENTITY_DOT: f32 = 9.0;
pub const IDENTITY_WORDS: f32 = 32.0;
/// The restart screen's body: under the cover's place, wider than the column.
pub const BODY_SIZE: i32 = 34;
pub const BODY_WIDTH: i32 = 700;
pub const BODY_PITCH: f32 = 48.0;
/// The restart hint's buttons: their top below the plane, their height, and each one's left edge
/// (from the title's) and width.
const BUTTONS_BELOW: f32 = 116.0;
const BUTTON_HEIGHT: f32 = 72.0;
const BUTTON_SPANS: [(f32, f32); 2] = [(0.0, 290.0), (330.0, 210.0)];
/// The note after a failed reboot.
pub const NOTE_SIZE: i32 = 28;
pub const NOTE_BELOW: f32 = 250.0;
pub const NOTE_PITCH: f32 = 40.0;
/// The ring's radius grows this fast from the figure's foot and starts again at [`RING_REACH`].
const RING_SPEED: f32 = 120.0;
const RING_REACH: f32 = 1500.0;
/// How much a dot on the ring grows, and how far inwards the growth fades out.
const RING_GROW: f32 = 4.0;
const RING_WIDTH: f32 = 90.0;
/// The three dots behind a waiting title: the lit one moves on this often (s). Radius lit and
/// unlit, from the title's end to the first and from one to the next, and above the plane.
const DOT_SECS: f32 = 0.4;
pub const DOT_LIT: f32 = 9.0;
pub const DOT_UNLIT: f32 = 6.0;
pub const DOT_AFTER: f32 = 24.0;
pub const DOT_PITCH: f32 = 28.0;
pub const DOT_ABOVE: f32 = 11.0;

/// The words of one empty screen.
#[derive(Debug, PartialEq, Eq)]
pub struct Words {
    pub title: &'static str,
    pub hint: String,
    /// "{player} · {server}", or what is known of it.
    pub identity: Option<String>,
    /// The three pulsing dots after the title.
    pub dots: bool,
    /// The identity dot is neon (connected) instead of sand.
    pub neon: bool,
    /// The slow ring runs through the sky's dots.
    pub ring: bool,
}

pub fn copy(kind: Empty, server: &str, player: &str) -> Words {
    let (title, hint, dots) = match kind {
        Empty::Waiting => ("WAITING FOR TAKT", "Starting up".to_owned(), true),
        Empty::Connecting => (
            "CONNECTING",
            if server.is_empty() {
                "Looking for Music Assistant".to_owned()
            } else {
                format!("Looking for Music Assistant at {server}")
            },
            true,
        ),
        Empty::Nothing => (
            "NOTHING PLAYING",
            "Start something from Music Assistant on your phone".to_owned(),
            false,
        ),
        Empty::Error => (
            "SOMETHING WENT WRONG",
            "Takt keeps trying. Check Music Assistant".to_owned(),
            false,
        ),
        Empty::Restart => (
            "TAKT NEEDS ONE RESTART",
            "The player is not running yet. Reboot the TV once to finish the installation; after \
             that Music Assistant can stream to Takt without opening this app."
                .to_owned(),
            false,
        ),
        Empty::Stalled => (
            "WAITING FOR TAKT",
            "Not running yet. Reboot the TV once to finish the installation".to_owned(),
            true,
        ),
    };
    let identity = match (player.is_empty(), server.is_empty()) {
        (true, true) => None,
        (false, true) => Some(player.to_owned()),
        (true, false) => Some(server.to_owned()),
        (false, false) => Some(format!("{player} · {server}")),
    };
    Words {
        title,
        hint,
        identity,
        dots,
        neon: kind == Empty::Nothing,
        ring: kind != Empty::Error,
    }
}

/// The ring's radius `seconds` after the stage began.
pub fn ring(seconds: f32) -> f32 {
    (seconds * RING_SPEED) % RING_REACH
}

/// How much a dot `distance` from the ring's centre grows while the ring has the radius `ring`:
/// all of it just inside the ring, less the further in, nothing outside.
pub fn swell(distance: f32, ring: f32) -> f32 {
    let behind = (ring - distance) / RING_WIDTH;
    if (0.0..1.0).contains(&behind) {
        RING_GROW * (1.0 - behind)
    } else {
        0.0
    }
}

/// Which of the three running dots is lit `seconds` after the stage began.
pub fn lit_dot(seconds: f32) -> usize {
    (seconds / DOT_SECS) as usize % 3
}

/// The restart hint's two buttons where the stage stands.
pub fn buttons(layout: Layout) -> [Rect; 2] {
    BUTTON_SPANS.map(|(left, w)| Rect {
        x: layout.x(title::X) + left,
        y: layout.plane() + BUTTONS_BELOW,
        w,
        h: BUTTON_HEIGHT,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_has_its_words() {
        let c = copy(Empty::Connecting, "192.0.2.10:8927", "Living Room");
        assert_eq!(c.title, "CONNECTING");
        assert_eq!(c.hint, "Looking for Music Assistant at 192.0.2.10:8927");
        assert_eq!(c.identity.as_deref(), Some("Living Room · 192.0.2.10:8927"));
        assert!(c.dots && !c.neon);
        let c = copy(Empty::Nothing, "192.0.2.10:8927", "Living Room");
        assert_eq!(c.title, "NOTHING PLAYING");
        assert_eq!(c.hint, "Start something from Music Assistant on your phone");
        assert!(!c.dots && c.neon);
        let c = copy(Empty::Waiting, "", "");
        assert_eq!((c.title, c.dots), ("WAITING FOR TAKT", true));
        let c = copy(Empty::Error, "", "");
        assert_eq!((c.title, c.dots), ("SOMETHING WENT WRONG", false));
    }

    #[test]
    fn missing_identity_parts_are_left_out() {
        assert_eq!(copy(Empty::Nothing, "", "").identity, None);
        assert_eq!(
            copy(Empty::Nothing, "", "Living Room").identity.as_deref(),
            Some("Living Room")
        );
        let c = copy(Empty::Connecting, "", "Living Room");
        assert_eq!(c.hint, "Looking for Music Assistant");
        assert_eq!(
            copy(Empty::Nothing, "192.0.2.10:8927", "")
                .identity
                .as_deref(),
            Some("192.0.2.10:8927")
        );
    }

    #[test]
    fn restart_copy_has_the_title_and_the_body_of_the_design() {
        let c = copy(Empty::Restart, "", "");
        assert_eq!(c.title, "TAKT NEEDS ONE RESTART");
        assert_eq!(
            c.hint,
            "The player is not running yet. Reboot the TV once to finish the installation; after \
             that Music Assistant can stream to Takt without opening this app."
        );
        assert!(!c.dots && c.identity.is_none());
    }

    #[test]
    fn waiting_after_not_now_says_not_running_yet() {
        let c = copy(Empty::Stalled, "", "");
        assert_eq!(c.title, "WAITING FOR TAKT");
        assert_eq!(
            c.hint,
            "Not running yet. Reboot the TV once to finish the installation"
        );
        assert!(c.dots);
    }

    #[test]
    fn only_the_error_screen_has_no_ring() {
        for kind in [
            Empty::Waiting,
            Empty::Connecting,
            Empty::Nothing,
            Empty::Restart,
            Empty::Stalled,
        ] {
            assert!(copy(kind, "", "").ring, "{kind:?}");
        }
        assert!(!copy(Empty::Error, "", "").ring);
    }

    #[test]
    fn the_ring_grows_and_starts_again() {
        assert_eq!(ring(0.0), 0.0);
        assert_eq!(ring(1.0), RING_SPEED);
        assert_eq!(ring(RING_REACH / RING_SPEED), 0.0);
        // The design's ripple: a sharp outer edge at the ring's radius, fading inwards over 90 px.
        assert_eq!(swell(400.0, 400.0), 4.0);
        assert_eq!(swell(355.0, 400.0), 2.0);
        assert_eq!(swell(400.5, 400.0), 0.0, "nothing ahead of the ring");
        assert_eq!(swell(310.0, 400.0), 0.0, "nothing further behind it");
    }

    #[test]
    fn the_lit_dot_runs_round_the_three() {
        let at = |s: f32| lit_dot(s);
        assert_eq!([0.0, 1.1, 2.1, 3.1].map(|n| at(n * DOT_SECS)), [0, 1, 2, 0]);
    }

    #[test]
    fn the_buttons_stand_apart_under_the_title_and_drift_with_the_stage() {
        let [a, b] = buttons(Layout { dx: 0.0, dy: 0.0 });
        assert_eq!(a.x, title::X);
        assert!(a.x + a.w < b.x, "apart");
        assert_eq!((a.y, a.h), (b.y, b.h));
        assert!(a.y > crate::plane::layout::PLANE, "below the plane");
        let [c, d] = buttons(Layout {
            dx: 32.0,
            dy: -12.0,
        });
        assert_eq!((c.x, c.y), (a.x + 32.0, a.y - 12.0));
        assert_eq!((d.x, d.y), (b.x + 32.0, b.y - 12.0));
    }
}
