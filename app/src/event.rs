//! Raw SDL event bytes to the little the app reacts to.
//!
//! webOS' SDL puts one extra 4-byte field before the payload of key events, so the offset of the
//! scancode follows the target and not the upstream headers. Mouse events keep the upstream layout.

/// Size of the `SDL_Event` union.
pub const EVENT_SIZE: usize = 56;

/// Byte offset of a key event's scancode in the SDL of the build target.
pub const SCANCODE_AT: usize = if cfg!(target_arch = "arm") { 20 } else { 16 };

const QUIT: u32 = 0x100;
const WINDOW: u32 = 0x200;
/// Where a window event names what happened; before any field that webOS may have added.
const WINDOW_EVENT_AT: usize = 12;
const KEY_DOWN: u32 = 0x300;
const TEXT_INPUT: u32 = 0x303;
/// Where a text input event's NUL-ended UTF-8 starts (after type, timestamp and window id). Not
/// measured on the TV yet: like the window event byte, it sits before anything webOS may add.
const TEXT_AT: usize = 12;
const TEXT_LEN: usize = 32;
const MOUSE_MOTION: u32 = 0x400;
const MOUSE_DOWN: u32 = 0x401;
const MOUSE_UP: u32 = 0x402;
/// Where a mouse button event names the button, and where the position follows. Measured on the
/// TV: the same as upstream, unlike the scancode of a key event.
const MOUSE_BUTTON_AT: usize = 16;
const MOUSE_X_AT: usize = 20;
const MOUSE_Y_AT: usize = 24;
const LEFT_BUTTON: u8 = 1;
const ESCAPE: i32 = 41;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Quit,
    Key(i32),
    /// Typed characters from the TV keyboard: UTF-8, NUL-ended unless it fills the buffer.
    Text([u8; TEXT_LEN]),
    Window(Window),
    /// The pointer moved to this point, in screen pixels.
    Motion {
        x: i32,
        y: i32,
    },
    /// The left button went down at this point.
    Press {
        x: i32,
        y: i32,
    },
    /// The left button went up at this point.
    Release {
        x: i32,
        y: i32,
    },
}

/// What the window manager did to the app's window, as far as the screen cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    /// Hidden or minimised: nothing is seen, so nothing needs drawing.
    Hidden,
    /// Shown, exposed or restored: draw again.
    Shown,
    /// The keyboard focus went elsewhere (Home, an overlay); the screen stays and keeps playing.
    FocusLost,
    FocusGained,
}

fn window(event: u8) -> Option<Window> {
    // SDL_WINDOWEVENT_*: 1 shown, 2 hidden, 3 exposed, 7 minimized, 9 restored, 12 focus gained,
    // 13 focus lost.
    match event {
        2 | 7 => Some(Window::Hidden),
        1 | 3 | 9 => Some(Window::Shown),
        12 => Some(Window::FocusGained),
        13 => Some(Window::FocusLost),
        _ => None,
    }
}

/// The typed text of a text input event; empty if it is not valid UTF-8.
pub fn text_of(buffer: &[u8; TEXT_LEN]) -> &str {
    let end = buffer.iter().position(|b| *b == 0).unwrap_or(TEXT_LEN);
    std::str::from_utf8(&buffer[..end]).unwrap_or("")
}

pub fn decode(raw: &[u8; EVENT_SIZE], scancode_at: usize) -> Option<Input> {
    let word = |at: usize| [raw[at], raw[at + 1], raw[at + 2], raw[at + 3]];
    match u32::from_ne_bytes(word(0)) {
        QUIT => Some(Input::Quit),
        KEY_DOWN => Some(Input::Key(i32::from_ne_bytes(word(scancode_at)))),
        TEXT_INPUT => {
            let mut text = [0; TEXT_LEN];
            text.copy_from_slice(&raw[TEXT_AT..TEXT_AT + TEXT_LEN]);
            Some(Input::Text(text))
        }
        WINDOW => window(raw[WINDOW_EVENT_AT]).map(Input::Window),
        // Mouse events keep the upstream layout on the TV (measured): button at 16, then x and y,
        // whatever the key events do; only the key's scancode sits further out.
        MOUSE_MOTION => Some(Input::Motion {
            x: i32::from_ne_bytes(word(MOUSE_X_AT)),
            y: i32::from_ne_bytes(word(MOUSE_Y_AT)),
        }),
        MOUSE_DOWN if raw[MOUSE_BUTTON_AT] == LEFT_BUTTON => Some(Input::Press {
            x: i32::from_ne_bytes(word(MOUSE_X_AT)),
            y: i32::from_ne_bytes(word(MOUSE_Y_AT)),
        }),
        MOUSE_UP if raw[MOUSE_BUTTON_AT] == LEFT_BUTTON => Some(Input::Release {
            x: i32::from_ne_bytes(word(MOUSE_X_AT)),
            y: i32::from_ne_bytes(word(MOUSE_Y_AT)),
        }),
        _ => None,
    }
}

/// What a remote or keyboard key means to the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Ok,
    Back,
    Play,
    Pause,
    Next,
    Prev,
    /// Deletes the last typed character; only the TV keyboard or an attached one sends it.
    Backspace,
}

/// The webOS remote's scancodes, as measured on the TV, plus SDL's media keys for other remotes.
pub fn key(scancode: i32) -> Option<Key> {
    Some(match scancode {
        79 => Key::Right,
        80 => Key::Left,
        81 => Key::Down,
        82 => Key::Up,
        40 => Key::Ok,
        482 => Key::Back,
        450 => Key::Play,
        72 => Key::Pause,
        258 => Key::Next,
        259 => Key::Prev,
        42 => Key::Backspace,
        _ => return None,
    })
}

/// Whether an input counts as activity for the long pause's clock: `None` if not (media keys act
/// without waking the screen), `Some(true)` if, when it wakes a resting screen, it goes on to act
/// (an arrow opens the dock, pointer motion shows it), `Some(false)` if the waking input does
/// nothing else (OK, Back, a click).
pub fn wakes(input: Input) -> Option<bool> {
    match input {
        Input::Motion { .. } => Some(true),
        Input::Press { .. } | Input::Release { .. } => Some(false),
        Input::Key(code) => match key(code)? {
            Key::Left | Key::Right | Key::Up | Key::Down => Some(true),
            Key::Ok | Key::Back | Key::Backspace => Some(false),
            Key::Play | Key::Pause | Key::Next | Key::Prev => None,
        },
        Input::Text(_) => Some(false),
        Input::Quit | Input::Window(_) => None,
    }
}

/// Closing the window or Escape ends the app. Back is the dock's to route: it closes the dock
/// first and ends the app only when the dock is closed.
pub fn quits(input: Input) -> bool {
    matches!(input, Input::Quit | Input::Key(ESCAPE))
}

/// Whether `input` ends the splash: any key or a click (a key that quits still quits).
pub fn skips(input: Input) -> bool {
    matches!(input, Input::Key(_) | Input::Press { .. })
}

/// Whether the splash takes `input` for itself: every key and pointer event, so that none raises
/// a layer over it. The window's events and quitting pass.
pub fn splash_eats(input: Input) -> bool {
    !matches!(input, Input::Window(_) | Input::Quit)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Where the TV's SDL puts a key event's scancode.
    const SCANCODE_AT_TV: usize = 20;

    #[test]
    fn the_proof_scancodes_map_to_keys() {
        let keys = [
            (79, Key::Right),
            (80, Key::Left),
            (81, Key::Down),
            (82, Key::Up),
            (40, Key::Ok),
            (482, Key::Back),
            (450, Key::Play),
            (72, Key::Pause),
            (258, Key::Next),
            (259, Key::Prev),
        ];
        for (code, key) in keys {
            assert_eq!(super::key(code), Some(key), "{code}");
        }
        assert_eq!(super::key(4), None);
        assert_eq!(super::key(-1), None);
    }

    fn raw(kind: u32, field: Option<(usize, i32)>) -> [u8; EVENT_SIZE] {
        let mut raw = [0; EVENT_SIZE];
        raw[..4].copy_from_slice(&kind.to_ne_bytes());
        if let Some((at, value)) = field {
            raw[at..at + 4].copy_from_slice(&value.to_ne_bytes());
        }
        raw
    }

    #[test]
    fn typed_text_is_the_nul_ended_utf8_at_offset_12() {
        let mut bytes = raw(0x303, None);
        let text = "\u{e4}b".as_bytes();
        bytes[12..12 + text.len()].copy_from_slice(text);
        let Some(Input::Text(buffer)) = decode(&bytes, 20) else {
            panic!("no text input");
        };
        assert_eq!(text_of(&buffer), "\u{e4}b");
        let full = {
            let mut b = raw(0x303, None);
            b[12..44].fill(b'x');
            b
        };
        let Some(Input::Text(buffer)) = decode(&full, 20) else {
            panic!("no text input");
        };
        assert_eq!(text_of(&buffer).len(), 32, "no NUL: all 32 bytes");
        let mut broken = raw(0x303, None);
        broken[12] = 0xff;
        let Some(Input::Text(buffer)) = decode(&broken, 20) else {
            panic!("no text input");
        };
        assert_eq!(text_of(&buffer), "", "invalid UTF-8 is dropped");
    }

    #[test]
    fn backspace_is_a_key_and_text_does_not_wake_the_screen_by_itself() {
        assert_eq!(super::key(42), Some(Key::Backspace));
        assert_eq!(wakes(Input::Key(42)), Some(false));
        assert_eq!(wakes(Input::Text([0; 32])), Some(false));
    }

    #[test]
    fn webos_key_down_reads_the_scancode_at_20() {
        assert_eq!(
            decode(&raw(0x300, Some((20, 482))), 20),
            Some(Input::Key(482))
        );
    }

    #[test]
    fn upstream_key_down_reads_the_scancode_at_16() {
        assert_eq!(
            decode(&raw(0x300, Some((16, 41))), 16),
            Some(Input::Key(41))
        );
    }

    #[test]
    fn quit_event_is_quit() {
        assert_eq!(decode(&raw(0x100, None), 20), Some(Input::Quit));
    }

    #[test]
    fn key_up_and_other_events_are_ignored() {
        assert_eq!(decode(&raw(0x301, Some((20, 482))), 20), None);
        assert_eq!(decode(&raw(0x403, None), 20), None, "the wheel");
    }

    /// A mouse event in the layout the TV sends (measured): button at 16, x at 20, y at 24.
    fn pointer(kind: u32, x: i32, y: i32, button: u8) -> [u8; EVENT_SIZE] {
        let mut raw = raw(kind, Some((20, x)));
        raw[24..28].copy_from_slice(&y.to_ne_bytes());
        raw[16] = button;
        raw
    }

    /// The first 40 bytes of an event as the TV delivered it, hex.
    fn from_tv(hex: &str) -> [u8; EVENT_SIZE] {
        let mut raw = [0; EVENT_SIZE];
        for (at, byte) in raw.iter_mut().enumerate().take(hex.len() / 2) {
            *byte = u8::from_str_radix(&hex[at * 2..at * 2 + 2], 16).expect("hex");
        }
        raw
    }

    #[test]
    fn events_captured_on_the_tv_decode_to_the_pointer_position() {
        // Motion, press and release of the Magic Remote, as logged on the TV (ARM, scancode at 20).
        let motion = from_tv(
            "00040000aee0000001000000020000000000000\
            0ab000000ec030000ab000000ec03000038040000",
        );
        assert_eq!(
            decode(&motion, SCANCODE_AT_TV),
            Some(Input::Motion { x: 171, y: 1004 })
        );
        let press = from_tv("010400009e0e0100010000000200000001010100b403000043030000");
        assert_eq!(
            decode(&press, SCANCODE_AT_TV),
            Some(Input::Press { x: 948, y: 835 })
        );
        let release = from_tv("02040000180f0100010000000200000001000100b403000043030000");
        assert_eq!(
            decode(&release, SCANCODE_AT_TV),
            Some(Input::Release { x: 948, y: 835 })
        );
    }

    #[test]
    fn the_pointer_layout_does_not_depend_on_where_the_scancode_is() {
        for scancode_at in [16, 20] {
            assert_eq!(
                decode(&pointer(0x400, 960, 540, 0), scancode_at),
                Some(Input::Motion { x: 960, y: 540 })
            );
            assert_eq!(
                decode(&pointer(0x401, 100, 200, 1), scancode_at),
                Some(Input::Press { x: 100, y: 200 })
            );
        }
    }

    #[test]
    fn other_buttons_are_not_presses() {
        for button in [2, 3] {
            assert_eq!(decode(&pointer(0x401, 1, 1, button), 20), None);
        }
        assert_eq!(
            decode(&pointer(0x402, 3, 4, 1), 20),
            Some(Input::Release { x: 3, y: 4 })
        );
        assert_eq!(decode(&pointer(0x402, 1, 1, 3), 20), None);
    }

    #[test]
    fn which_inputs_wake_an_idle_screen() {
        assert_eq!(
            wakes(Input::Key(79)),
            Some(true),
            "an arrow also opens the dock"
        );
        assert_eq!(wakes(Input::Motion { x: 1, y: 1 }), Some(true));
        assert_eq!(wakes(Input::Key(40)), Some(false), "OK only wakes");
        assert_eq!(wakes(Input::Key(482)), Some(false), "Back only wakes");
        assert_eq!(wakes(Input::Press { x: 1, y: 1 }), Some(false));
        assert_eq!(
            wakes(Input::Key(450)),
            None,
            "media keys act without waking"
        );
        assert_eq!(wakes(Input::Key(9999)), None);
        assert_eq!(wakes(Input::Quit), None);
    }

    #[test]
    fn window_events_name_what_happened_to_the_window() {
        let window = |event: u8| {
            let mut raw = raw(0x200, None);
            raw[12] = event;
            decode(&raw, 20)
        };
        for (event, want) in [
            (2, Window::Hidden),
            (7, Window::Hidden),
            (1, Window::Shown),
            (3, Window::Shown),
            (9, Window::Shown),
            (12, Window::FocusGained),
            (13, Window::FocusLost),
        ] {
            assert_eq!(window(event), Some(Input::Window(want)), "{event}");
        }
        for ignored in [4, 5, 6, 8, 10, 11, 14] {
            assert_eq!(window(ignored), None, "{ignored}");
        }
    }

    #[test]
    fn back_escape_and_quit_end_the_app() {
        assert!(quits(Input::Quit));
        assert!(!quits(Input::Key(482)), "Back goes through the dock");
        assert!(quits(Input::Key(41)));
        assert!(!quits(Input::Key(40)));
    }

    #[test]
    fn a_key_or_a_click_skips_the_splash_and_nothing_else_does() {
        assert!(skips(Input::Key(0)) && skips(Input::Press { x: 1, y: 2 }));
        for other in [
            Input::Motion { x: 1, y: 2 },
            Input::Release { x: 1, y: 2 },
            Input::Text([0; TEXT_LEN]),
            Input::Window(Window::Shown),
            Input::Quit,
        ] {
            assert!(!skips(other));
        }
    }

    #[test]
    fn the_splash_takes_every_key_and_pointer_event_but_not_the_window_s() {
        for taken in [
            Input::Key(0),
            Input::Text([0; TEXT_LEN]),
            Input::Motion { x: 1, y: 2 },
            Input::Press { x: 1, y: 2 },
            Input::Release { x: 1, y: 2 },
        ] {
            assert!(splash_eats(taken), "{taken:?}");
        }
        for passed in [Input::Window(Window::Hidden), Input::Quit] {
            assert!(!splash_eats(passed), "{passed:?}");
        }
    }
}
