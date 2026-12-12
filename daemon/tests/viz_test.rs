//! Hermetic tests for the dated visualizer queue behind the `viz` events.
//!
//! Only the pure module is included: no HTTP, no client, no clock but the `Instant`s given here.

#![allow(dead_code)]

#[path = "../src/onset.rs"]
mod onset;
#[path = "../src/viz.rs"]
mod viz;

use std::time::{Duration, Instant};

use serde_json::Value;
use syncspin_client::{Event, VisualizerData, VisualizerFrame};
use viz::{Data, StreamInfo, VizQueue};

fn ms(base: Instant, ms: u64) -> Instant {
    base + Duration::from_millis(ms)
}

/// The JSON of what is new for a cursor taken before `act`, as of `now`.
fn news(queue: &mut VizQueue, now: Instant, act: impl FnOnce(&mut VizQueue)) -> Option<Value> {
    let mut cursor = queue.cursor();
    act(queue);
    queue
        .batch(&mut cursor, now)
        .map(|batch| serde_json::from_str(&batch.to_json()).expect("json"))
}

fn beat() -> Data {
    Data::Beat { downbeat: false }
}

#[test]
fn a_clear_from_a_moment_in_the_past_is_sent_as_a_negative_offset() {
    let now = Instant::now() + Duration::from_secs(10);
    let mut queue = VizQueue::new(viz::CAPACITY);
    let json = news(&mut queue, now, |q| {
        q.clear(Some(now - Duration::from_millis(500)))
    })
    .expect("a clear is news");
    assert_eq!(json["clear"]["from_in_ms"], -500);
    let json = news(&mut queue, now, |q| {
        q.clear(Some(now + Duration::from_millis(250)))
    })
    .expect("a clear is news");
    assert_eq!(json["clear"]["from_in_ms"], 250);
}

#[test]
fn a_clear_from_a_moment_drops_the_frame_exactly_there_and_later_ones() {
    let t0 = Instant::now() + Duration::from_secs(10);
    let mut queue = VizQueue::new(viz::CAPACITY);
    for at in [299, 300, 301] {
        queue.ingest(ms(t0, at), beat());
    }
    queue.clear(Some(ms(t0, 300)));
    let mut cursor = queue.cursor();
    let batch = queue.batch(&mut cursor, t0).expect("one frame is left");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    let beats = json["beats"].as_array().expect("beats");
    assert_eq!(beats.len(), 1);
    assert_eq!(beats[0]["in_ms"], 299);
}

#[test]
fn only_the_last_16_clears_are_remembered() {
    let mut queue = VizQueue::new(viz::CAPACITY);
    for _ in 0..20 {
        queue.clear(None);
    }
    assert_eq!(queue.pending_clears(), 16);
    queue.clear(None);
    assert_eq!(
        queue.pending_clears(),
        16,
        "the oldest goes, the newest stays"
    );
}

#[test]
fn a_cursor_that_missed_more_clears_than_remembered_gets_the_widest() {
    let t0 = Instant::now() + Duration::from_secs(10);
    let mut queue = VizQueue::new(viz::CAPACITY);
    let mut cursor = queue.cursor();
    for i in 0..17 {
        queue.clear(Some(ms(t0, 1_000 + i)));
    }
    let batch = queue.batch(&mut cursor, t0).expect("clears are news");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    assert_eq!(json["clear"], "all", "the oldest clear is no longer known");

    let mut queue = VizQueue::new(viz::CAPACITY);
    let mut cursor = queue.cursor();
    for i in 0..16 {
        queue.clear(Some(ms(t0, 1_000 + i)));
    }
    let batch = queue.batch(&mut cursor, t0).expect("clears are news");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    assert_eq!(
        json["clear"]["from_in_ms"], 1_000,
        "all 16 are still known: the earliest from"
    );
}

#[test]
fn a_cursor_gets_only_the_clears_after_its_own() {
    let t0 = Instant::now() + Duration::from_secs(10);
    let mut queue = VizQueue::new(viz::CAPACITY);
    queue.clear(Some(ms(t0, 300)));
    let mut cursor = queue.cursor();
    queue.clear(Some(ms(t0, 500)));
    let batch = queue.batch(&mut cursor, t0).expect("a clear is news");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    assert_eq!(
        json["clear"]["from_in_ms"], 500,
        "not folded with the one it has seen"
    );

    // A later clear of everything wins over a narrower one, and the narrowest `from` over several.
    queue.clear(Some(ms(t0, 900)));
    queue.clear(Some(ms(t0, 700)));
    let batch = queue.batch(&mut cursor, t0).expect("clears are news");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    assert_eq!(json["clear"]["from_in_ms"], 700);
    queue.clear(None);
    queue.clear(Some(ms(t0, 100)));
    let batch = queue.batch(&mut cursor, t0).expect("clears are news");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    assert_eq!(json["clear"], "all");
}

#[test]
fn a_frame_is_sent_only_while_it_lies_ahead() {
    let t0 = Instant::now() + Duration::from_secs(10);
    let mut queue = VizQueue::new(viz::CAPACITY);
    queue.ingest(ms(t0, 100), beat());
    let mut cursor = queue.cursor();
    assert!(
        queue.batch(&mut cursor, ms(t0, 100)).is_none(),
        "heard at this moment: too late"
    );
    let mut cursor = queue.cursor();
    let batch = queue.batch(&mut cursor, ms(t0, 99)).expect("1 ms ahead");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    assert_eq!(json["beats"][0]["in_ms"], 1);
}

#[test]
fn each_kind_of_news_alone_makes_a_batch_and_nothing_makes_none() {
    let t0 = Instant::now() + Duration::from_secs(10);
    let ahead = |data: Data| {
        let mut queue = VizQueue::new(viz::CAPACITY);
        let mut cursor = queue.cursor();
        queue.ingest(ms(t0, 500), data);
        queue.batch(&mut cursor, t0).is_some()
    };
    assert!(ahead(Data::Beat { downbeat: true }));
    assert!(ahead(Data::Loudness(1)));
    assert!(ahead(Data::FPeak { hz: 440, amp: 1 }));
    assert!(ahead(Data::Spectrum(vec![1])));
    assert!(ahead(Data::Peak(1)));

    let mut queue = VizQueue::new(viz::CAPACITY);
    let mut cursor = queue.cursor();
    queue.set_stream(Some(StreamInfo::default()));
    assert!(
        queue.batch(&mut cursor, t0).is_some(),
        "a stream change alone"
    );
    assert!(
        queue.batch(&mut cursor, t0).is_none(),
        "nothing new the second time"
    );

    let mut queue = VizQueue::new(viz::CAPACITY);
    let mut cursor = queue.cursor();
    queue.clear(None);
    assert!(queue.batch(&mut cursor, t0).is_some(), "a clear alone");
}

#[test]
fn the_daemon_asks_the_server_for_30_frames_a_second() {
    assert_eq!(viz::request().rate_max, 30);
}

#[test]
fn server_frames_become_dated_queue_entries_of_their_kind() {
    let t0 = Instant::now() + Duration::from_secs(10);
    let at = |us: i64| Some(ms(t0, (us / 1000) as u64));
    let mut queue = VizQueue::new(viz::CAPACITY);
    let mut cursor = queue.cursor();
    let frame = |timestamp_us, data| Event::Visualizer(VisualizerFrame { timestamp_us, data });
    for event in [
        frame(
            100_000,
            VisualizerData::FPeak {
                frequency_hz: 440,
                amplitude: 9,
            },
        ),
        frame(200_000, VisualizerData::Spectrum(vec![1, 2, 3])),
        frame(300_000, VisualizerData::Beat { downbeat: true }),
        frame(400_000, VisualizerData::Loudness(7)),
        frame(500_000, VisualizerData::Peak(5)),
    ] {
        assert!(viz::feed(&mut queue, &event, at), "{event:?}");
    }
    let batch = queue.batch(&mut cursor, t0).expect("frames ahead");
    let json: Value = serde_json::from_str(&batch.to_json()).expect("json");
    assert_eq!(json["f_peak"][0]["hz"], 440);
    assert_eq!(json["f_peak"][0]["amp"], 9);
    assert_eq!(json["f_peak"][0]["in_ms"], 100);
    assert_eq!(json["spectrum"][0]["bins"], serde_json::json!([1, 2, 3]));
    assert_eq!(json["beats"][0]["downbeat"], true);
    assert_eq!(json["loudness"][0]["level"], 7);
    assert_eq!(json["peaks"][0]["strength"], 5);
}
