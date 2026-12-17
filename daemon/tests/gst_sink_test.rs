//! Integration tests for the client-facing audio sink.
//!
//! `GstSink` implements `syncspin_client::Sink` over the same decoder/player children that
//! `process_test.rs` covers; the real `gst-launch-1.0` and `pacat` are replaced by the fake
//! scripts under `tests/fixtures/` so these tests stay hermetic.
//!
//! The fake scripts read process-global environment variables, so the tests here are
//! serialized behind one mutex and each one uses its own temp directory.

#![allow(dead_code)]

#[path = "../src/onset.rs"]
mod onset;
#[path = "../src/sink/mod.rs"]
mod sink;
#[path = "../src/viz.rs"]
mod viz;

#[path = "../src/visual.rs"]
mod visual;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use sink::gst::{GstSink, GstSinkHandle, StreamFormat};
use syncspin_client::{AudioFrame, Codec, Sink as ClientSink};

/// Serializes tests that mutate process-global environment variables.
static SERIAL: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

/// Distinguishes the per-test temp directories (all tests share one process).
static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(name)
}

/// Whether a process with `pid` currently exists (a reaped process has no `/proc` entry).
fn alive(pid: u32) -> bool {
    Path::new(&format!("/proc/{pid}")).exists()
}

/// Polls until `path` exists and its bytes start with `prefix`, or `timeout` elapses.
async fn file_starts_with(path: &Path, prefix: &[u8], timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(bytes) = std::fs::read(path) {
            if bytes.starts_with(prefix) {
                return true;
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Polls until `path` holds a PID, returning it.
async fn read_pid_file(path: &Path, timeout: Duration) -> Option<u32> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(contents) = std::fs::read_to_string(path) {
            if let Ok(pid) = contents.trim().parse::<u32>() {
                return Some(pid);
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Polls until `path` holds a PID other than `previous`, returning it.
async fn read_new_pid(path: &Path, previous: u32, timeout: Duration) -> Option<u32> {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if let Ok(contents) = std::fs::read_to_string(path) {
            if let Ok(pid) = contents.trim().parse::<u32>() {
                if pid != previous {
                    return Some(pid);
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Polls until `pid` is dead (no `/proc` entry), or `timeout` elapses.
async fn dead_within(pid: u32, timeout: Duration) -> bool {
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        if !alive(pid) {
            return true;
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Unique temp dir plus the environment the fake scripts read.
struct TestEnv {
    tmp: PathBuf,
    gst_pid_file: PathBuf,
    gst_stdin: PathBuf,
    pacat_pid_file: PathBuf,
}

impl TestEnv {
    fn prepare() -> Self {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = std::env::temp_dir().join(format!("sendspin-gst-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&tmp).expect("create temp dir");
        let env = Self {
            gst_pid_file: tmp.join("gst.pid"),
            gst_stdin: tmp.join("gst.stdin"),
            pacat_pid_file: tmp.join("pacat.pid"),
            tmp,
        };
        std::env::set_var("FAKE_GST_PID_FILE", &env.gst_pid_file);
        std::env::set_var("FAKE_GST_STDIN_FILE", &env.gst_stdin);
        std::env::set_var("FAKE_PACAT_PID_FILE", &env.pacat_pid_file);
        std::env::set_var("FAKE_PACAT_OUT_FILE", env.tmp.join("pacat.out"));
        std::env::set_var("FAKE_GST_MODE", "stdin");
        std::env::set_var("FAKE_PACAT_MODE", "idle");
        env
    }

    fn cleanup(&self) {
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

/// An encoded FLAC stream with the codec header Music Assistant sends.
fn flac_format() -> StreamFormat {
    StreamFormat {
        codec: Codec::Flac,
        sample_rate: 48_000,
        channels: 2,
        bit_depth: 16,
        codec_header: Some(b"fLaC\x80\x00\x00\x22".to_vec()),
    }
}

fn start() -> (GstSink, GstSinkHandle) {
    GstSink::start_with_binaries(
        &fixture("fake-gst.sh"),
        &fixture("fake-pacat.sh"),
        None,
        Arc::new(AtomicU64::new(0)),
    )
    .expect("start sink")
}

#[tokio::test]
async fn a_shared_output_delay_applies_live_and_zero_reports_none() {
    // No stream is opened, so this only covers the value the client polls: it must follow the
    // shared atomic between two state reports, and zero must stay the protocol's "no delay".
    let delay = Arc::new(AtomicU64::new(0));
    let (sink, handle) = GstSink::start_with_binaries(
        &fixture("fake-gst.sh"),
        &fixture("fake-pacat.sh"),
        None,
        Arc::clone(&delay),
    )
    .expect("start sink");

    assert_eq!(sink.output_delay(), None);
    delay.store(120, Ordering::Relaxed);
    assert_eq!(sink.output_delay(), Some(Duration::from_millis(120)));
    delay.store(500, Ordering::Relaxed);
    assert_eq!(sink.output_delay(), Some(Duration::from_millis(500)));
    delay.store(0, Ordering::Relaxed);
    assert_eq!(sink.output_delay(), None);

    handle.stop().await.expect("stop the idle pipeline");
}

#[tokio::test]
async fn open_primes_the_decoder_with_the_codec_header_before_every_frame() {
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    let (mut sink, handle) = start();

    sink.open_stream(flac_format())
        .expect("open the flac stream");
    sink.write(
        AudioFrame::Encoded {
            codec: Codec::Flac,
            data: b"frame-1",
        },
        std::time::Instant::now(),
    )
    .expect("write the first frame");
    sink.write(
        AudioFrame::Encoded {
            codec: Codec::Flac,
            data: b"frame-2",
        },
        std::time::Instant::now(),
    )
    .expect("write the second frame");

    // The header must precede the frames, and the frames keep their wire order.
    assert!(
        file_starts_with(
            &env.gst_stdin,
            b"fLaC\x80\x00\x00\x22frame-1frame-2",
            Duration::from_secs(5)
        )
        .await,
        "the decoder received the codec header first, then the frames in order"
    );
    assert_eq!(
        sink.pre_port_delay(),
        Duration::from_millis(700),
        "pacat's 500 ms target buffer plus the slack that absorbs scheduling jitter"
    );
    assert_eq!(
        sink.output_delay(),
        None,
        "no delay beyond the audio port: the bridge is the host's own buffering, which the \
         protocol does not ask for in output_delay_ms"
    );

    handle.stop().await.expect("stop the pipeline");
    env.cleanup();
}

#[tokio::test]
async fn flush_is_a_barrier_that_keeps_the_children_alive() {
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    let (mut sink, handle) = start();
    sink.open_stream(flac_format())
        .expect("open the flac stream");

    let gst_pid = read_pid_file(&env.gst_pid_file, Duration::from_secs(2))
        .await
        .expect("decoder recorded its pid");
    let pacat_pid = read_pid_file(&env.pacat_pid_file, Duration::from_secs(2))
        .await
        .expect("player recorded its pid");

    // The client flushes on every stream boundary. It only empties the daemon's bridge; a pause
    // stops the children instead (see the next test), because `pacat` has no flush API.
    sink.flush().expect("flush the sink");

    assert!(alive(gst_pid), "a flush must not restart the decoder");
    assert!(alive(pacat_pid), "a flush must not restart the player");

    handle.stop().await.expect("stop the pipeline");
    env.cleanup();
}

#[tokio::test]
async fn a_seek_restart_replaces_the_children_and_reprimes_the_header() {
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    let (mut sink, handle) = start();
    sink.open_stream(flac_format())
        .expect("open the flac stream");
    let old_gst = read_pid_file(&env.gst_pid_file, Duration::from_secs(2))
        .await
        .expect("decoder recorded its pid");
    assert!(file_starts_with(&env.gst_stdin, b"fLaC", Duration::from_secs(5)).await);

    handle.restart().await.expect("restart after a seek");

    // The restarted decoder truncates its stdin file and is primed again with the header.
    assert!(
        file_starts_with(
            &env.gst_stdin,
            b"fLaC\x80\x00\x00\x22",
            Duration::from_secs(5)
        )
        .await,
        "the restarted decoder was re-primed with the cached header"
    );
    let new_gst = read_new_pid(&env.gst_pid_file, old_gst, Duration::from_secs(2))
        .await
        .expect("restarted decoder recorded a new pid");
    assert!(alive(new_gst), "the restarted decoder is alive");
    assert!(
        dead_within(old_gst, Duration::from_secs(5)).await,
        "the old decoder was reaped"
    );

    handle.stop().await.expect("stop the pipeline");
    env.cleanup();
}

#[tokio::test]
async fn stopping_the_sink_kills_both_children_and_open_starts_them_again() {
    // This is the pause path: `stream/end` stops the sink (which discards the buffered audio)
    // and the next `stream/start` opens a fresh pipeline.
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    let (mut sink, handle) = start();
    sink.open_stream(flac_format())
        .expect("open the flac stream");

    let gst_pid = read_pid_file(&env.gst_pid_file, Duration::from_secs(2))
        .await
        .expect("decoder recorded its pid");
    let pacat_pid = read_pid_file(&env.pacat_pid_file, Duration::from_secs(2))
        .await
        .expect("player recorded its pid");

    handle.stop().await.expect("stop the pipeline");
    assert!(
        dead_within(gst_pid, Duration::from_secs(5)).await,
        "the decoder was stopped and reaped"
    );
    assert!(
        dead_within(pacat_pid, Duration::from_secs(5)).await,
        "the player was stopped and reaped"
    );

    // A disconnect and the next stream must be able to start a fresh pipeline.
    sink.open_stream(flac_format())
        .expect("re-open after a stop");
    let restarted_gst = read_new_pid(&env.gst_pid_file, gst_pid, Duration::from_secs(2))
        .await
        .expect("reopened decoder recorded a pid");
    assert!(alive(restarted_gst), "the reopened decoder is alive");

    handle.stop().await.expect("stop the pipeline again");
    env.cleanup();
}

#[tokio::test]
async fn raw_pcm_and_foreign_codecs_are_rejected() {
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    let (mut sink, handle) = start();

    let error = sink
        .write(AudioFrame::Pcm(&[0, 0, 0, 0]), std::time::Instant::now())
        .expect_err("a passthrough sink cannot play raw PCM");
    assert!(format!("{error:#}").contains("raw PCM"));

    let error = sink
        .open_stream(StreamFormat {
            codec: Codec::Opus,
            sample_rate: 48_000,
            channels: 2,
            bit_depth: 16,
            codec_header: None,
        })
        .expect_err("the gst pipeline decodes FLAC only");
    assert!(format!("{error:#}").contains("FLAC only"));

    handle.stop().await.expect("stop the empty pipeline");
    env.cleanup();
}

fn out_len(env: &TestEnv) -> u64 {
    std::fs::metadata(env.tmp.join("pacat.out"))
        .map(|meta| meta.len())
        .unwrap_or(0)
}

#[tokio::test]
async fn flush_waits_for_the_player_and_drops_the_backlog() {
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    let gate = env.tmp.join("pacat.gate");
    std::env::set_var("FAKE_PACAT_GATE_FILE", &gate);
    std::env::set_var("FAKE_PACAT_MODE", "gated");
    std::env::set_var("FAKE_GST_MODE", "burst");
    std::env::set_var("FAKE_GST_BURST_BYTES", "365000");
    let (mut sink, handle) = start();
    sink.open_stream(flac_format()).expect("open the stream");
    // The player is held: the pipe fills, one write is in flight and the bridge fills behind it. The
    // burst (365 000 B) exceeds pipe + chunk + bridge (about 168 000 B), so the decoder still holds
    // bytes that a flush must not let through.
    tokio::time::sleep(Duration::from_millis(500)).await;

    // The flush must wait for that in-flight write, which only the gate lets finish.
    let flusher = std::thread::spawn(move || {
        sink.flush().expect("flush");
        sink
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let returned_early = flusher.is_finished();
    // Open the gate before judging, so a failure here does not leave the flush and the children hung.
    std::fs::write(&gate, b"go").expect("open the gate");
    assert!(
        !returned_early,
        "the flush returned before the player took its write"
    );

    // Poll instead of joining under a timeout: a join would keep the runtime from shutting down if
    // the flush never wakes, and the test would hang instead of failing.
    let finished = tokio::time::Instant::now() + Duration::from_secs(5);
    while !flusher.is_finished() {
        assert!(
            tokio::time::Instant::now() < finished,
            "the flush finished after the gate opened"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let sink = flusher.join().expect("flush thread");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(
        out_len(&env) < 365_000,
        "the backlog present at the flush was dropped, so not every byte of the burst arrived ({})",
        out_len(&env)
    );

    drop(sink);
    handle.stop().await.expect("stop the pipeline");
    env.cleanup();
}

#[tokio::test]
async fn the_sink_reports_the_players_underruns_after_the_next_command() {
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    std::env::set_var("FAKE_PACAT_MODE", "cat");
    std::env::set_var("FAKE_GST_MODE", "burst");
    std::env::set_var("FAKE_GST_BURST_BYTES", "20000");
    let (mut sink, handle) = start();
    assert_eq!(sink.underruns(), 0);
    sink.open_stream(flac_format()).expect("open the stream");

    // The burst reaches the player and the bridge then stays dry: one underrun. The count is
    // published to the handles after each command, so a cheap command refreshes it.
    // Let the burst reach the player before any command: a flush resets the dry-spell bookkeeping.
    let arrived = tokio::time::Instant::now() + Duration::from_secs(5);
    while out_len(&env) < 20_000 && tokio::time::Instant::now() < arrived {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while sink.underruns() == 0 && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
        sink.flush().expect("flush");
    }
    assert_eq!(sink.underruns(), 1);

    handle.stop().await.expect("stop the pipeline");
    env.cleanup();
}

/// The codec header [`flac_format`] announces, as a freshly opened player receives it.
const HEADER: &[u8] = b"fLaC\x80\x00\x00\x22";

/// Runs a sink whose fake decoder echoes its input: writes one frame, reports the `skips`, writes a
/// second frame and returns what the player then holds and whether it is still the same process.
async fn played_around_skips(skips: &[Duration]) -> (Vec<u8>, bool) {
    let _guard = SERIAL.lock().await;
    let env = TestEnv::prepare();
    std::env::set_var("FAKE_PACAT_MODE", "cat");
    std::env::set_var("FAKE_GST_MODE", "echo");
    let (mut sink, handle) = start();
    sink.open_stream(flac_format()).expect("open the stream");
    let out = env.tmp.join("pacat.out");
    let pid_file = env.tmp.join("pacat.pid");
    let write = |sink: &mut GstSink, data: &[u8]| {
        sink.write(
            AudioFrame::Encoded {
                codec: Codec::Flac,
                data,
            },
            std::time::Instant::now(),
        )
        .expect("write a frame");
    };

    write(&mut sink, b"frame-1!");
    let first = [HEADER, b"frame-1!"].concat();
    assert!(file_starts_with(&out, &first, Duration::from_secs(5)).await);
    let player = read_pid_file(&pid_file, Duration::from_secs(5))
        .await
        .expect("the player's pid");
    // The sink's calls block until the sink thread answers. Run them on a thread of their own, so a
    // sink that never answers fails the test instead of hanging the whole run.
    let skips = skips.to_vec();
    let (done, answered) = tokio::sync::oneshot::channel();
    std::thread::spawn(move || {
        for skipped in skips {
            sink.skipped(skipped).expect("report the gap");
        }
        write(&mut sink, b"frame-2!");
        let _ = done.send(sink);
    });
    let _sink = tokio::time::timeout(Duration::from_secs(5), answered)
        .await
        .expect("the sink answered the skips and the second frame")
        .expect("the sink thread finished");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let played = loop {
        let played = std::fs::read(&out).expect("read the player's input");
        if played.ends_with(b"frame-2!") {
            break played;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "the second frame did not arrive"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let same = read_pid_file(&pid_file, Duration::from_secs(5)).await == Some(player);
    handle.stop().await.expect("stop the pipeline");
    env.cleanup();
    (played, same)
}

#[tokio::test]
async fn a_short_skip_is_replaced_by_silence_of_its_length() {
    // 200 ms is the longest gap that is still filled. Bytes of S16LE stereo at 48 kHz.
    for (millis, bytes) in [(100, 19_200), (200, 38_400)] {
        let (played, same_player) = played_around_skips(&[Duration::from_millis(millis)]).await;

        let mut expected = [HEADER, b"frame-1!"].concat();
        expected.extend(vec![0u8; bytes]);
        expected.extend(b"frame-2!");
        assert!(same_player, "{millis} ms");
        assert_eq!(played.len(), expected.len(), "{millis} ms");
        assert!(
            played == expected,
            "{millis} ms: the silence sits between the two frames"
        );
    }
}

#[tokio::test]
async fn a_skip_that_may_have_drained_the_player_starts_a_new_one() {
    // Three frames (the player ran dry at times with this much) and more than it ever holds.
    for millis in [288, 576] {
        let (played, same_player) = played_around_skips(&[Duration::from_millis(millis)]).await;

        assert!(!same_player, "{millis} ms: a new player prebuffers anew");
        assert_eq!(played, [HEADER, b"frame-2!"].concat(), "{millis} ms");
    }
}

#[tokio::test]
async fn a_new_player_that_holds_no_audio_yet_gets_no_silence() {
    let (played, _) =
        played_around_skips(&[Duration::from_millis(288), Duration::from_millis(96)]).await;

    assert_eq!(played, [HEADER, b"frame-2!"].concat());
}
