#![allow(dead_code)]

#[path = "../src/pulse.rs"]
mod pulse;

use std::sync::{Arc, Mutex};

use anyhow::anyhow;
use pulse::{PactlRunner, PulseSink};

fn recording_runner(calls: Arc<Mutex<Vec<(String, String)>>>, fail: bool) -> PactlRunner {
    Arc::new(move |sink: &str, percent: &str| {
        calls
            .lock()
            .expect("calls lock")
            .push((sink.to_owned(), percent.to_owned()));
        if fail {
            Err(anyhow!("simulated pactl failure"))
        } else {
            Ok(())
        }
    })
}

#[test]
fn sink_name_is_preserved() {
    assert_eq!(PulseSink::new("pcm_output").sink(), "pcm_output");
    assert_eq!(PulseSink::new("custom").sink(), "custom");
}

#[test]
fn set_full_writes_100_percent() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sink = PulseSink::with_runner("pcm_output", recording_runner(Arc::clone(&calls), false));

    sink.set_full().expect("the write succeeds");

    assert_eq!(
        *calls.lock().expect("calls lock"),
        vec![("pcm_output".to_owned(), "100%".to_owned())]
    );
}

#[test]
fn set_full_returns_runner_errors() {
    let calls = Arc::new(Mutex::new(Vec::new()));
    let sink = PulseSink::with_runner("pcm_output", recording_runner(calls, true));

    assert!(sink.set_full().is_err());
}
