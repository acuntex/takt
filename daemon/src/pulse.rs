//! Takt's own PulseAudio output level.
//!
//! The TV volume rules the loudness, so the sink is only ever put back to full scale.

use std::process::Command;
use std::sync::Arc;

use anyhow::{bail, Context, Result};

pub const DEFAULT_SINK: &str = "pcm_output";
pub const SINK_ENV: &str = "TAKT_PULSE_SINK";

/// The command seam: called with `(sink, percent)` and expected to apply the write.
pub(crate) type PactlRunner = Arc<dyn Fn(&str, &str) -> Result<()> + Send + Sync>;

pub struct PulseSink {
    sink: String,
    runner: PactlRunner,
}

impl PulseSink {
    pub fn new(sink: impl Into<String>) -> Self {
        Self::with_runner(sink, Arc::new(run_pactl))
    }

    pub fn from_env() -> Self {
        let sink = std::env::var(SINK_ENV).unwrap_or_else(|_| DEFAULT_SINK.to_owned());
        Self::new(sink)
    }

    pub(crate) fn with_runner(sink: impl Into<String>, runner: PactlRunner) -> Self {
        Self {
            sink: sink.into(),
            runner,
        }
    }

    pub fn sink(&self) -> &str {
        &self.sink
    }

    /// Puts the configured sink at 100 %. The caller owns error logging.
    pub fn set_full(&self) -> Result<()> {
        (self.runner)(self.sink(), "100%")
    }
}

fn run_pactl(sink: &str, percent: &str) -> Result<()> {
    let output = Command::new("pactl")
        .arg("set-sink-volume")
        .arg(sink)
        .arg(percent)
        .output()
        .with_context(|| format!("failed to run pactl for sink {sink}"))?;
    if !output.status.success() {
        bail!(
            "pactl set-sink-volume {sink} {percent} failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    println!("[takt] pulse sink {sink} volume={percent}");
    Ok(())
}
