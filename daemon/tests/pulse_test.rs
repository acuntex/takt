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

/// The real runner against a stand-in `pactl` first on the PATH: it records its arguments, then
/// exits with the code in the file next to it.
#[test]
fn the_default_runner_calls_pactl_with_the_sink_and_percent_and_reports_its_failure() {
    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("takt-pactl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    let log = dir.join("args");
    let code = dir.join("code");
    let script = dir.join("pactl");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh\necho \"$@\" > '{}'\necho 'no such sink' >&2\nexit \"$(cat '{}')\"\n",
            log.display(),
            code.display()
        ),
    )
    .expect("write the stand-in");
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    let path = std::env::var("PATH").unwrap_or_default();
    std::env::set_var("PATH", format!("{}:{path}", dir.display()));

    std::fs::write(&code, "0").expect("exit code");
    PulseSink::new("pcm_output")
        .set_full()
        .expect("pactl succeeded");
    assert_eq!(
        std::fs::read_to_string(&log).expect("pactl ran").trim(),
        "set-sink-volume pcm_output 100%"
    );

    std::fs::write(&code, "3").expect("exit code");
    let error = PulseSink::new("pcm_output")
        .set_full()
        .expect_err("pactl failed");
    let text = format!("{error:#}");
    assert!(
        text.contains("pactl set-sink-volume pcm_output 100% failed"),
        "{text}"
    );
    assert!(
        text.contains("no such sink"),
        "stderr is part of the error: {text}"
    );

    std::env::set_var("PATH", path);
    let _ = std::fs::remove_dir_all(&dir);
}
