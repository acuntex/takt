//! Media keys to the daemon: `POST /api/transport` with the PIN the daemon shows on loopback.
//!
//! One worker thread, so a slow or dead daemon never stalls the render loop. The PIN is read again
//! for every command and a rejected command is dropped, never retried: the daemon counts wrong PINs.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::event::Key;
use crate::http;

const TIMEOUT: Duration = Duration::from_secs(2);
/// A held key repeats; the same command inside this window counts once.
const REPEAT: Duration = Duration::from_millis(300);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Transport {
    Play,
    Pause,
    Next,
    Prev,
}

impl Transport {
    /// The word the daemon's `/api/transport` takes.
    pub fn command(self) -> &'static str {
        match self {
            Transport::Play => "play",
            Transport::Pause => "pause",
            Transport::Next => "next",
            Transport::Prev => "prev",
        }
    }
}

pub fn media(key: Key) -> Option<Transport> {
    match key {
        Key::Play => Some(Transport::Play),
        Key::Pause => Some(Transport::Pause),
        Key::Next => Some(Transport::Next),
        Key::Prev => Some(Transport::Prev),
        _ => None,
    }
}

#[derive(Default)]
pub struct Debounce {
    last: [Option<Instant>; 4],
}

impl Debounce {
    pub fn allow(&mut self, transport: Transport, now: Instant) -> bool {
        let slot = &mut self.last[transport as usize];
        if slot.is_some_and(|at| now.saturating_duration_since(at) < REPEAT) {
            return false;
        }
        *slot = Some(now);
        true
    }
}

/// What the worker sends.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Transport(Transport),
    /// Jump to this position, in milliseconds.
    Seek(u64),
    /// Set the TV audio delay, in milliseconds (the daemon clamps it).
    Delay(u16),
    /// Rename the player; the daemon applies it after a restart.
    Name(String),
    /// How strongly the screen reacts to the beat; the daemon applies it at once.
    Reaction(crate::react::Intensity),
}

impl From<Transport> for Command {
    fn from(transport: Transport) -> Self {
        Command::Transport(transport)
    }
}

impl Command {
    fn name(&self) -> &'static str {
        match self {
            Command::Transport(transport) => transport.command(),
            Command::Seek(_) => "seek",
            Command::Delay(_) => "delay",
            Command::Name(_) => "name",
            Command::Reaction(_) => "reaction",
        }
    }

    /// Where the command goes.
    fn path(&self) -> &'static str {
        match self {
            Command::Delay(_) | Command::Name(_) | Command::Reaction(_) => "/api/config",
            _ => "/api/transport",
        }
    }

    /// The part of the request body after the PIN.
    fn body(&self) -> String {
        match self {
            Command::Transport(transport) => format!(r#""cmd":"{}""#, transport.command()),
            Command::Seek(position) => format!(r#""cmd":"seek","position_ms":{position}"#),
            Command::Delay(ms) => format!(r#""output_delay_ms":{ms}"#),
            Command::Reaction(level) => format!(r#""beat_reaction":"{}""#, level.name()),
            Command::Name(name) => format!(
                r#""player_name":{}"#,
                serde_json::to_string(name).unwrap_or_else(|_| "\"\"".to_owned())
            ),
        }
    }
}

pub struct Control {
    commands: Sender<Command>,
    debounce: Debounce,
}

impl Control {
    pub fn spawn(addr: String) -> Self {
        let (commands, received) = mpsc::channel::<Command>();
        std::thread::spawn(move || {
            for command in received {
                let name = command.name();
                if let Err(error) = run(&addr, command, TIMEOUT) {
                    eprintln!("takt-app: {name} failed: {error}");
                }
            }
        });
        Self {
            commands,
            debounce: Debounce::default(),
        }
    }

    /// Sends the key's command if it is a media key and not a repeat; never blocks.
    #[cfg(test)]
    pub fn press(&mut self, key: Key, now: Instant) {
        if let Some(transport) = media(key) {
            self.transport(transport, now);
        }
    }

    /// Sends a transport command unless it repeats one from the last 300 ms; never blocks.
    pub fn transport(&mut self, transport: Transport, now: Instant) {
        if self.debounce.allow(transport, now) {
            let _ = self.commands.send(Command::Transport(transport));
        }
    }

    /// Asks the daemon to set the TV audio delay; never blocks.
    pub fn set_delay(&mut self, ms: u16) {
        let _ = self.commands.send(Command::Delay(ms));
    }

    /// Asks the daemon to set the beat reaction; never blocks.
    pub fn set_reaction(&mut self, level: crate::react::Intensity) {
        let _ = self.commands.send(Command::Reaction(level));
    }

    /// Asks the daemon to rename the player; never blocks.
    pub fn set_name(&mut self, name: String) {
        let _ = self.commands.send(Command::Name(name));
    }

    /// Asks the daemon to jump to `position_ms`; never blocks.
    pub fn seek(&mut self, position_ms: u64) {
        let _ = self.commands.send(Command::Seek(position_ms));
    }
}

/// Asks the daemon for its PIN (it answers on loopback only). Errors never contain the PIN.
fn fetch_pin(addr: &str, timeout: Duration) -> Result<String, String> {
    let (head, body) = http::get(addr, "/api/pin", timeout)?;
    if head.status != 200 {
        return Err(format!("PIN request: status {}", head.status));
    }
    serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v["pin"].as_str().map(str::to_owned))
        .ok_or_else(|| "PIN request: no PIN in the answer".to_owned())
}

/// Reads the PIN on its own thread; the answer arrives on the returned channel, `None` on failure.
pub fn read_pin(addr: String) -> Receiver<Option<String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let pin = fetch_pin(&addr, TIMEOUT)
            .map_err(|error| eprintln!("takt-app: {error}"))
            .ok();
        let _ = tx.send(pin);
    });
    rx
}

/// One command: read the PIN, post. Errors name the step and the status, never the PIN.
fn run(addr: &str, command: impl Into<Command>, timeout: Duration) -> Result<(), String> {
    let command = command.into();
    let pin = fetch_pin(addr, timeout)?;
    let pin = serde_json::to_string(&pin).map_err(|e| e.to_string())?;
    let json = format!(r#"{{"pin":{pin},{}}}"#, command.body());
    let head = http::post(addr, command.path(), &json, timeout)?;
    if head.status != 200 {
        return Err(format!("{}: status {}", command.name(), head.status));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    const TIMEOUT: Duration = Duration::from_secs(2);

    /// A loopback daemon: `answer` gets each request text and returns status and body.
    fn daemon(
        answer: impl Fn(&str) -> (u16, String) + Send + 'static,
    ) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut buffer = [0; 2048];
                let n = stream.read(&mut buffer).unwrap_or(0);
                let request = String::from_utf8_lossy(&buffer[..n]).into_owned();
                let (status, body) = answer(&request);
                log.lock().unwrap().push(request);
                let _ = write!(
                    stream,
                    "HTTP/1.0 {status} X\r\nContent-Length: {}\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (addr, seen)
    }

    fn wait_for(seen: &Arc<Mutex<Vec<String>>>, n: usize) -> Vec<String> {
        for _ in 0..200 {
            if seen.lock().unwrap().len() >= n {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        seen.lock().unwrap().clone()
    }

    fn ok(request: &str) -> (u16, String) {
        if request.starts_with("GET /api/pin") {
            (200, r#"{"pin":"4711"}"#.to_owned())
        } else {
            (200, r#"{"ok":true}"#.to_owned())
        }
    }

    #[test]
    fn the_proof_keys_make_transport_and_others_do_not() {
        assert_eq!(media(Key::Play), Some(Transport::Play));
        assert_eq!(media(Key::Pause), Some(Transport::Pause));
        assert_eq!(media(Key::Next), Some(Transport::Next));
        assert_eq!(media(Key::Prev), Some(Transport::Prev));
        for key in [
            Key::Ok,
            Key::Back,
            Key::Left,
            Key::Right,
            Key::Up,
            Key::Down,
        ] {
            assert_eq!(media(key), None);
        }
    }

    #[test]
    fn a_delay_posts_to_the_config_with_a_fresh_pin() {
        let (addr, seen) = daemon(ok);
        let mut control = Control::spawn(addr);
        control.set_delay(120);
        let requests = wait_for(&seen, 2);
        assert!(requests[0].starts_with("GET /api/pin "), "{requests:?}");
        assert!(requests[1].starts_with("POST /api/config "), "{requests:?}");
        assert!(
            requests[1].contains(r#"{"pin":"4711","output_delay_ms":120}"#),
            "{requests:?}"
        );
    }

    #[test]
    fn a_beat_reaction_posts_its_name_to_the_config_with_a_fresh_pin() {
        use crate::react::Intensity;
        let (addr, seen) = daemon(ok);
        let mut control = Control::spawn(addr);
        control.set_reaction(Intensity::Lively);
        let requests = wait_for(&seen, 2);
        assert!(requests[1].starts_with("POST /api/config "), "{requests:?}");
        assert!(
            requests[1].contains(r#"{"pin":"4711","beat_reaction":"lively"}"#),
            "{requests:?}"
        );
        assert_eq!(Command::Reaction(Intensity::Off).name(), "reaction");
    }

    #[test]
    fn a_name_posts_to_the_config_escaped_with_a_fresh_pin() {
        let (addr, seen) = daemon(ok);
        let mut control = Control::spawn(addr);
        control.set_name("Den \"2\" \u{e4}".to_owned());
        let requests = wait_for(&seen, 2);
        assert!(requests[1].starts_with("POST /api/config "), "{requests:?}");
        assert!(
            requests[1].contains("{\"pin\":\"4711\",\"player_name\":\"Den \\\"2\\\" \u{e4}\"}"),
            "{requests:?}"
        );
    }

    #[test]
    fn a_seek_posts_its_target_with_a_fresh_pin() {
        let (addr, seen) = daemon(ok);
        let mut control = Control::spawn(addr);
        control.seek(70_000);
        control.seek(80_000);
        let requests = wait_for(&seen, 4);
        assert!(requests[0].starts_with("GET /api/pin "), "{requests:?}");
        assert!(
            requests[1].contains(r#"{"pin":"4711","cmd":"seek","position_ms":70000}"#),
            "{requests:?}"
        );
        assert!(requests[2].starts_with("GET /api/pin "), "{requests:?}");
        assert!(
            requests[3].contains(r#""position_ms":80000"#),
            "{requests:?}"
        );
    }

    #[test]
    fn a_transport_from_the_dock_is_debounced_like_a_key() {
        let (addr, seen) = daemon(ok);
        let mut control = Control::spawn(addr);
        let t0 = Instant::now();
        control.transport(Transport::Next, t0);
        control.transport(Transport::Next, t0 + Duration::from_millis(100));
        let requests = wait_for(&seen, 2);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(seen.lock().unwrap().len(), 2, "{requests:?}");
    }

    #[test]
    fn a_failed_command_is_named_for_the_log() {
        assert_eq!(Command::from(Transport::Next).name(), "next");
        assert_eq!(Command::Seek(5).name(), "seek");
        assert_eq!(Command::Delay(40).name(), "delay");
    }

    #[test]
    fn commands_are_the_daemons_words() {
        assert_eq!(Transport::Play.command(), "play");
        assert_eq!(Transport::Pause.command(), "pause");
        assert_eq!(Transport::Next.command(), "next");
        assert_eq!(Transport::Prev.command(), "prev");
    }

    #[test]
    fn a_repeat_within_300_ms_is_ignored_and_another_key_is_not() {
        let (mut debounce, t0) = (Debounce::default(), Instant::now());
        assert!(debounce.allow(Transport::Play, t0));
        assert!(!debounce.allow(Transport::Play, t0 + Duration::from_millis(299)));
        assert!(debounce.allow(Transport::Pause, t0 + Duration::from_millis(10)));
        assert!(debounce.allow(Transport::Play, t0 + Duration::from_millis(300)));
    }

    #[test]
    fn a_command_reads_the_pin_and_posts_it() {
        let (addr, seen) = daemon(ok);
        let mut control = Control::spawn(addr);
        control.press(Key::Pause, Instant::now());
        let requests = wait_for(&seen, 2);
        assert!(requests[0].starts_with("GET /api/pin "), "{requests:?}");
        assert!(
            requests[1].starts_with("POST /api/transport "),
            "{requests:?}"
        );
        assert!(
            requests[1].contains(r#"{"pin":"4711","cmd":"pause"}"#),
            "{requests:?}"
        );
        assert!(
            requests[1].contains("Content-Length: 28\r\n"),
            "{requests:?}"
        );
    }

    #[test]
    fn the_pin_is_read_again_for_every_command() {
        let (addr, seen) = daemon(ok);
        let mut control = Control::spawn(addr);
        let t0 = Instant::now();
        control.press(Key::Play, t0);
        control.press(Key::Next, t0);
        let requests = wait_for(&seen, 4);
        let pins = requests
            .iter()
            .filter(|r| r.starts_with("GET /api/pin"))
            .count();
        assert_eq!(pins, 2, "{requests:?}");
    }

    #[test]
    fn a_rejected_command_is_dropped_and_the_next_works() {
        let first = Arc::new(Mutex::new(true));
        let (addr, seen) = daemon(move |request| {
            if request.starts_with("POST") && std::mem::take(&mut *first.lock().unwrap()) {
                (403, r#"{"error":"missing or invalid PIN"}"#.to_owned())
            } else {
                ok(request)
            }
        });
        let mut control = Control::spawn(addr);
        let t0 = Instant::now();
        control.press(Key::Play, t0);
        control.press(Key::Pause, t0);
        let requests = wait_for(&seen, 4);
        let posts: Vec<_> = requests.iter().filter(|r| r.starts_with("POST")).collect();
        assert_eq!(posts.len(), 2, "no retry of the rejected one: {requests:?}");
        assert!(posts[1].contains(r#""cmd":"pause""#));
    }

    #[test]
    fn a_dead_daemon_does_not_stop_the_worker() {
        let free = TcpListener::bind("127.0.0.1:0").unwrap();
        let dead = free.local_addr().unwrap().to_string();
        drop(free);
        assert!(run(&dead, Transport::Play, TIMEOUT).is_err());
        let (addr, seen) = daemon(ok);
        assert!(run(&addr, Transport::Play, TIMEOUT).is_ok());
        assert_eq!(wait_for(&seen, 2).len(), 2);
    }

    #[test]
    fn garbage_instead_of_a_pin_is_an_error() {
        let (addr, _) = daemon(|_| (200, "not json".to_owned()));
        assert!(run(&addr, Transport::Play, TIMEOUT).is_err());
        let (addr, _) = daemon(|_| (429, "{}".to_owned()));
        assert!(run(&addr, Transport::Play, TIMEOUT).is_err());
    }

    #[test]
    fn errors_never_contain_the_pin() {
        let (addr, _) = daemon(|request| {
            if request.starts_with("GET") {
                (200, r#"{"pin":"4711"}"#.to_owned())
            } else {
                (403, r#"{"error":"bad 4711"}"#.to_owned())
            }
        });
        let error = run(&addr, Transport::Play, TIMEOUT).unwrap_err();
        assert!(!error.contains("4711"), "{error}");
    }
}
