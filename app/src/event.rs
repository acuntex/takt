//! Raw SDL event bytes to the little the app reacts to.
//!
//! webOS' SDL puts one extra 4-byte field before the payload of key events, so the offset of the
//! scancode follows the target and not the upstream headers.

/// Size of the `SDL_Event` union.
pub const EVENT_SIZE: usize = 56;

/// Byte offset of a key event's scancode in the SDL of the build target.
pub const SCANCODE_AT: usize = if cfg!(target_arch = "arm") { 20 } else { 16 };

const QUIT: u32 = 0x100;
const KEY_DOWN: u32 = 0x300;
const ESCAPE: i32 = 41;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Quit,
    Key(i32),
}

pub fn decode(raw: &[u8; EVENT_SIZE], scancode_at: usize) -> Option<Input> {
    let word = |at: usize| [raw[at], raw[at + 1], raw[at + 2], raw[at + 3]];
    match u32::from_ne_bytes(word(0)) {
        QUIT => Some(Input::Quit),
        KEY_DOWN => Some(Input::Key(i32::from_ne_bytes(word(scancode_at)))),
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
        _ => return None,
    })
}

/// Closing the window or Escape ends the app. Back is the dock's to route: it closes the dock
/// first and ends the app only when the dock is closed.
pub fn quits(input: Input) -> bool {
    matches!(input, Input::Quit | Input::Key(ESCAPE))
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(decode(&raw(0x400, None), 20), None);
    }

    #[test]
    fn back_escape_and_quit_end_the_app() {
        assert!(quits(Input::Quit));
        assert!(!quits(Input::Key(482)), "Back goes through the dock");
        assert!(quits(Input::Key(41)));
        assert!(!quits(Input::Key(40)));
    }
}
