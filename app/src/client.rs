//! Follows the daemon: status over SSE, artwork when its revision changes, and reconnecting.
//!
//! One thread does the blocking I/O and hands plain events to the render loop.

use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use crate::http::{self, Sse};
use crate::status::Status;
use crate::viz;

#[derive(Debug)]
pub enum Event {
    /// The first status after a connection was made.
    Online,
    /// The daemon cannot be reached or went quiet. Sent once per outage.
    Offline,
    Status(Box<Status>),
    /// An artwork fetch finished. `revision` is the one the daemon served the bytes under;
    /// `image` is `None` when it has no artwork.
    Artwork {
        revision: u64,
        image: Option<Vec<u8>>,
        /// The bytes decoded here, on the client's thread: decoding takes tens of milliseconds on
        /// the TV, which the drawing loop must not spend.
        decoded: Option<std::sync::Arc<crate::pixels::Rgba>>,
    },
    /// The beats, loudness and spectrum the daemon announces ahead of time.
    Viz(Box<viz::Batch>),
}

#[derive(Clone, Copy)]
struct Timing {
    /// The daemon sends a status every second; a stream silent for this long is dead.
    silence: Duration,
    retry: Duration,
}

/// Starts following the daemon at `addr` (host:port).
pub fn spawn(addr: String) -> Receiver<Event> {
    let timing = Timing {
        silence: Duration::from_secs(5),
        retry: Duration::from_secs(1),
    };
    spawn_with(addr, timing)
}

fn spawn_with(addr: String, timing: Timing) -> Receiver<Event> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || run(&addr, timing, &tx));
    rx
}

enum Ended {
    ReceiverGone,
    ConnectionLost,
}

fn run(addr: &str, timing: Timing, tx: &Sender<Event>) {
    let mut online = None;
    loop {
        if matches!(follow(addr, timing, tx, &mut online), Ended::ReceiverGone) {
            return;
        }
        if online != Some(false) {
            online = Some(false);
            if tx.send(Event::Offline).is_err() {
                return;
            }
        }
        std::thread::sleep(timing.retry);
    }
}

/// A whole event is lost on one unknown key: says so the first time only, so once per connection.
fn report_unread_viz(logged: &mut bool, error: &impl std::fmt::Display, log: impl FnOnce(&str)) {
    if !std::mem::replace(logged, true) {
        log(&format!(
            "a viz event was not understood and is dropped: {error}"
        ));
    }
}

/// One connection's worth of events. A new daemon may reuse an old revision number for another
/// image, so every connection fetches the artwork afresh.
fn follow(addr: &str, timing: Timing, tx: &Sender<Event>, online: &mut Option<bool>) -> Ended {
    let Ok((head, reader)) = http::open(addr, "/events", timing.silence) else {
        return Ended::ConnectionLost;
    };
    if head.status != 200 {
        return Ended::ConnectionLost;
    }
    let mut sse = Sse::new(reader);
    let mut fetched = None;
    let mut viz_error_logged = false;
    loop {
        let Ok(Some(event)) = sse.next() else {
            return Ended::ConnectionLost;
        };
        match event.name.as_deref() {
            Some("viz") => {
                match viz::Batch::parse(&event.data, Instant::now()) {
                    Ok(batch) => {
                        if tx.send(Event::Viz(Box::new(batch))).is_err() {
                            return Ended::ReceiverGone;
                        }
                    }
                    Err(error) => report_unread_viz(&mut viz_error_logged, &error, |line| {
                        eprintln!("[takt-app] {line}")
                    }),
                }
                continue;
            }
            // Other named events (`audio`) are not used.
            Some(_) => continue,
            None => {}
        }
        let Ok(status) = Status::parse(&event.data) else {
            continue;
        };
        if *online != Some(true) {
            *online = Some(true);
            if tx.send(Event::Online).is_err() {
                return Ended::ReceiverGone;
            }
        }
        let revision = status.artwork_revision;
        if tx.send(Event::Status(Box::new(status))).is_err() {
            return Ended::ReceiverGone;
        }
        if fetched != Some(revision) {
            if let Some(artwork) = fetch_artwork(addr, timing, revision) {
                if let Event::Artwork { revision, .. } = &artwork {
                    fetched = Some(*revision);
                }
                if tx.send(artwork).is_err() {
                    return Ended::ReceiverGone;
                }
            }
        }
    }
}

/// `None` when the fetch failed; the next status tries again.
fn fetch_artwork(addr: &str, timing: Timing, revision: u64) -> Option<Event> {
    let (head, body) = http::get(addr, "/api/artwork", timing.silence).ok()?;
    match head.status {
        200 => Some(Event::Artwork {
            revision: head.revision().unwrap_or(revision),
            decoded: crate::pixels::decode(&body).ok().map(std::sync::Arc::new),
            image: Some(body),
        }),
        404 => Some(Event::Artwork {
            revision,
            image: None,
            decoded: None,
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::State;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    const FAST: Timing = Timing {
        silence: Duration::from_millis(300),
        retry: Duration::from_millis(50),
    };
    const SSE_HEAD: &[u8] = b"HTTP/1.0 200 OK\r\nContent-Type: text/event-stream\r\n\r\n";

    fn status(state: &str, revision: u64) -> Vec<u8> {
        format!("data: {{\"state\":\"{state}\",\"artwork_revision\":{revision}}}\n\n").into_bytes()
    }

    /// A fake daemon: `handler(path, connection number, stream)` runs per connection.
    fn daemon(handler: impl Fn(&str, usize, TcpStream) + Send + Sync + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap().to_string();
        let handler = Arc::new(handler);
        std::thread::spawn(move || {
            for (n, stream) in listener.incoming().flatten().enumerate() {
                let handler = handler.clone();
                std::thread::spawn(move || {
                    let mut request = [0; 512];
                    let read = (&stream).read(&mut request).unwrap_or(0);
                    let text = String::from_utf8_lossy(&request[..read]).into_owned();
                    let path = text.split_whitespace().nth(1).unwrap_or("").to_owned();
                    handler(&path, n, stream);
                });
            }
        });
        addr
    }

    fn hold() {
        std::thread::sleep(Duration::from_secs(3));
    }

    /// Collects events until `done` says enough, or fails after ten seconds in all (a client that
    /// reconnects forever would otherwise keep a wrong run alive).
    fn collect(rx: &Receiver<Event>, done: impl Fn(&[Event]) -> bool) -> Vec<Event> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut seen = Vec::new();
        while !done(&seen) {
            let left = deadline.saturating_duration_since(Instant::now());
            assert!(!left.is_zero(), "events in time, saw {} so far", seen.len());
            seen.push(rx.recv_timeout(left).expect("event in time"));
        }
        seen
    }

    fn statuses(events: &[Event]) -> Vec<State> {
        events
            .iter()
            .filter_map(|e| match e {
                Event::Status(s) => Some(s.state),
                _ => None,
            })
            .collect()
    }

    fn no_artwork(path: &str, mut stream: TcpStream) -> bool {
        if path == "/api/artwork" {
            let _ = stream.write_all(b"HTTP/1.0 404 Not Found\r\nContent-Length: 0\r\n\r\n");
            return true;
        }
        false
    }

    #[test]
    fn a_viz_event_that_cannot_be_read_is_reported_once() {
        let (mut logged, mut lines) = (false, Vec::new());
        for error in ["no such key", "another"] {
            report_unread_viz(&mut logged, &error, |line| lines.push(line.to_owned()));
        }
        assert_eq!(
            lines,
            ["a viz event was not understood and is dropped: no such key"]
        );
    }

    #[test]
    fn status_events_arrive_and_audio_events_are_skipped() {
        let addr = daemon(|path, _, mut stream| {
            if path == "/events" {
                let _ = stream.write_all(SSE_HEAD);
                let _ = stream.write_all(&status("playing", 0));
                let _ = stream.write_all(b"event: audio\ndata: {\"level\":0.5}\n\n");
                let _ = stream.write_all(&status("paused", 0));
                hold();
            } else {
                no_artwork(path, stream);
            }
        });
        let events = collect(&spawn_with(addr, FAST), |e| statuses(e).len() == 2);
        assert!(matches!(events[0], Event::Online));
        assert_eq!(statuses(&events), [State::Playing, State::Paused]);
    }

    #[test]
    fn viz_events_arrive_dated_and_a_broken_one_is_skipped() {
        let addr = daemon(|path, _, mut stream| {
            if path == "/events" {
                let _ = stream.write_all(SSE_HEAD);
                let _ = stream.write_all(b"event: viz\ndata: not json\n\n");
                let _ = stream.write_all(
                    b"event: viz\ndata: {\"beats\":[{\"in_ms\":100,\"downbeat\":true}]}\n\n",
                );
                let _ = stream.write_all(&status("playing", 0));
                hold();
            } else {
                no_artwork(path, stream);
            }
        });
        let before = Instant::now();
        let events = collect(&spawn_with(addr, FAST), |e| statuses(e).len() == 1);
        let batches: Vec<&viz::Batch> = events
            .iter()
            .filter_map(|e| match e {
                Event::Viz(batch) => Some(&**batch),
                _ => None,
            })
            .collect();
        assert_eq!(batches.len(), 1, "the broken one is skipped");
        let beat = &batches[0].frames[0];
        assert_eq!(beat.data, viz::Data::Beat { downbeat: true });
        assert!(beat.at >= before + Duration::from_millis(100));
    }

    #[test]
    fn artwork_is_fetched_when_the_revision_changes_and_labelled_by_etag() {
        let fetches = Arc::new(AtomicUsize::new(0));
        let counted = fetches.clone();
        let addr = daemon(move |path, _, mut stream| {
            if path == "/events" {
                let _ = stream.write_all(SSE_HEAD);
                let _ = stream.write_all(&status("playing", 3));
                let _ = stream.write_all(&status("playing", 4));
                hold();
            } else {
                counted.fetch_add(1, Ordering::SeqCst);
                let _ = stream
                    .write_all(b"HTTP/1.0 200 OK\r\nETag: \"4\"\r\nContent-Length: 3\r\n\r\nimg");
            }
        });
        let events = collect(&spawn_with(addr, FAST), |e| statuses(e).len() == 2);
        let artwork: Vec<_> = events
            .iter()
            .filter_map(|e| match e {
                Event::Artwork {
                    revision, image, ..
                } => Some((*revision, image.clone())),
                _ => None,
            })
            .collect();
        assert_eq!(artwork, [(4, Some(b"img".to_vec()))]);
        assert_eq!(fetches.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_404_artwork_is_none() {
        let addr = daemon(|path, _, mut stream| {
            if path == "/events" {
                let _ = stream.write_all(SSE_HEAD);
                let _ = stream.write_all(&status("idle", 5));
                hold();
            } else {
                no_artwork(path, stream);
            }
        });
        let events = collect(&spawn_with(addr, FAST), |e| {
            e.iter().any(|e| matches!(e, Event::Artwork { .. }))
        });
        assert!(matches!(
            events.last(),
            Some(Event::Artwork {
                revision: 5,
                image: None,
                ..
            })
        ));
    }

    #[test]
    fn the_client_reconnects_after_the_server_drops_it() {
        let addr = daemon(|path, n, mut stream| {
            if path == "/events" {
                let _ = stream.write_all(SSE_HEAD);
                let _ = stream.write_all(&status(if n == 0 { "playing" } else { "paused" }, 0));
                if n > 0 {
                    hold();
                }
            } else {
                no_artwork(path, stream);
            }
        });
        let events = collect(&spawn_with(addr, FAST), |e| statuses(e).len() == 2);
        let shape: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                Event::Online => Some("online"),
                Event::Offline => Some("offline"),
                Event::Status(_) => Some("status"),
                Event::Artwork { .. } | Event::Viz(_) => None,
            })
            .collect();
        assert_eq!(shape, ["online", "status", "offline", "online", "status"]);
    }

    #[test]
    fn an_unreachable_daemon_is_offline_once() {
        let dead = TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap();
        let rx = spawn_with(dead.to_string(), FAST);
        assert!(matches!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok(Event::Offline)
        ));
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err());
    }

    #[test]
    fn a_silent_stream_is_dropped_after_the_timeout() {
        let addr = daemon(|path, n, mut stream| {
            if path == "/events" {
                let _ = stream.write_all(SSE_HEAD);
                let _ = stream.write_all(&status("playing", 0));
                if n == 0 {
                    hold(); // alive but silent
                } else {
                    std::thread::sleep(Duration::from_secs(3));
                }
            } else {
                no_artwork(path, stream);
            }
        });
        let events = collect(&spawn_with(addr, FAST), |e| statuses(e).len() == 2);
        assert!(events.iter().any(|e| matches!(e, Event::Offline)));
    }
}
