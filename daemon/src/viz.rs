//! Beats and loudness from the server, dated, for the clients of `/events`.
//!
//! The queue keeps what `syncspin` reported ahead of its time. Each `/events` connection holds a
//! [`Cursor`] and gets, on its tick, what is new for it as one [`Batch`]; times travel as "in how
//! many milliseconds is it heard", counted from the moment of sending, so no clock is shared with
//! the client. Everything is bounded: a reader that never reads costs nothing.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};

/// How many frames the queue keeps of each type: 3 s ahead at 30 per second is about 90.
pub const CAPACITY: usize = 256;
/// How many clears are remembered for connections that have not ticked since.
const CLEARS: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Data {
    Beat {
        downbeat: bool,
    },
    /// 0 is -60 dB or less, 65535 is 0 dB.
    Loudness(u16),
    /// The dominant frequency in hertz (0 for none) and its level.
    FPeak {
        hz: u16,
        amp: u16,
    },
    /// The levels of the display bins, low to high frequency.
    Spectrum(Vec<u16>),
    /// An onset and its strength.
    Peak(u8),
    /// An onset the daemon found in the audio itself (not the server's `Peak`): strength in
    /// thousandths (0 to 1000) and the band with most of its flux.
    Onset {
        strength: u16,
        band: crate::onset::Band,
    },
    /// The daemon's estimate of the music's pulse: when the next beat is heard, the beat period,
    /// the confidence in thousandths (0 to 1000) and whether the gate has locked.
    Pulse {
        beat_at: Instant,
        period_ms: u32,
        confidence: u16,
        locked: bool,
    },
}

impl Data {
    /// Which per-type bound the frame counts against.
    fn kind(&self) -> usize {
        match self {
            Data::Beat { .. } => 0,
            Data::Loudness(_) => 1,
            Data::FPeak { .. } => 2,
            Data::Spectrum(_) => 3,
            Data::Peak(_) => 4,
            Data::Onset { .. } => 5,
            Data::Pulse { .. } => 6,
        }
    }
}

/// What the server's stream carries right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct StreamInfo {
    pub beat: bool,
    pub downbeats: bool,
    pub loudness: bool,
    pub f_peak: bool,
    pub peak: bool,
    /// Number of spectrum bins, 0 when no spectrum is streamed.
    pub spectrum: u32,
}

#[derive(Debug, Clone, Copy)]
enum Clear {
    All,
    From(Instant),
}

struct Frame {
    seq: u64,
    at: Instant,
    data: Data,
}

/// What the pulse's gate looked at in one estimate: for the log only, it is not sent to clients.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GateSample {
    pub ratio: f32,
    pub contrast: f32,
    pub dominance: f32,
    /// Infinite until the estimator has eight jumps to take it over.
    pub jitter_ms: f32,
    pub period_ms: u32,
    pub locked: bool,
}

/// How often a gate sample is logged while a track plays, and how many one track keeps for its
/// closing line (about 35 minutes of estimates).
const GATE_LOG: Duration = Duration::from_secs(5);
const GATE_KEPT: usize = 8_192;

/// `min/median/max` of the values with `places` decimals, or `-` for none.
fn spread(mut values: Vec<f32>, places: usize) -> String {
    values.sort_by(f32::total_cmp);
    match (values.first(), values.get(values.len() / 2), values.last()) {
        (Some(low), Some(middle), Some(high)) => {
            format!("{low:.places$}/{middle:.places$}/{high:.places$}")
        }
        _ => "-".to_string(),
    }
}

/// What one stream delivered, for the one log line per track.
#[derive(Default)]
struct Tally {
    gates: Vec<GateSample>,
    started: Option<Instant>,
    asked: Option<StreamInfo>,
    count: [u32; 7],
    first: [Option<Instant>; 7],
    last: [Option<Instant>; 7],
    unclocked: u32,
    clears: u32,
    subscribers: u32,
}

pub struct VizQueue {
    tally: Tally,
    report: Option<String>,
    /// When a gate sample was last logged.
    gate_logged: Option<Instant>,
    capacity: usize,
    frames: VecDeque<Frame>,
    next_seq: u64,
    stream: Option<StreamInfo>,
    stream_epoch: u64,
    clears: VecDeque<(u64, Clear)>,
    clear_epoch: u64,
}

impl std::fmt::Debug for VizQueue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VizQueue").finish_non_exhaustive()
    }
}

/// What one connection has already been told.
pub struct Cursor {
    next_seq: u64,
    stream_epoch: u64,
    clear_epoch: u64,
}

/// What is new for one connection, ready to be sent.
pub struct Batch {
    /// `Some(None)` is a stream that ended.
    stream: Option<Option<StreamInfo>>,
    clear: Option<Clear>,
    now: Instant,
    beats: Vec<(i64, bool)>,
    loudness: Vec<(i64, u16)>,
    f_peak: Vec<(i64, u16, u16)>,
    spectrum: Vec<(i64, Vec<u16>)>,
    peaks: Vec<(i64, u8)>,
    onsets: Vec<(i64, u16, crate::onset::Band)>,
    /// The newest pulse of the batch: `(period_ms, ms until the next beat, confidence in
    /// thousandths, locked)`.
    pulse: Option<(u32, i64, u16, bool)>,
}

fn signed_ms(at: Instant, now: Instant) -> i64 {
    if at >= now {
        i64::try_from((at - now).as_millis()).unwrap_or(i64::MAX)
    } else {
        -i64::try_from((now - at).as_millis()).unwrap_or(i64::MAX)
    }
}

impl VizQueue {
    pub fn new(capacity: usize) -> Self {
        Self {
            tally: Tally::default(),
            report: None,
            gate_logged: None,
            capacity,
            frames: VecDeque::new(),
            next_seq: 0,
            stream: None,
            stream_epoch: 0,
            clears: VecDeque::new(),
            clear_epoch: 0,
        }
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    #[cfg(test)]
    pub fn pending_clears(&self) -> usize {
        self.clears.len()
    }

    /// A frame the server announced, to be heard at `at`.
    pub fn ingest(&mut self, at: Instant, data: Data) {
        let kind = data.kind();
        self.tally.count[kind] += 1;
        self.tally.first[kind].get_or_insert(at);
        self.tally.last[kind] = Some(self.tally.last[kind].map_or(at, |last| last.max(at)));
        self.frames.push_back(Frame {
            seq: self.next_seq,
            at,
            data,
        });
        self.next_seq += 1;
        // Each type has its own bound, so a flood of one cannot push out another.
        let held = self.frames.iter().filter(|f| f.data.kind() == kind).count();
        if held > self.capacity {
            if let Some(oldest) = self.frames.iter().position(|f| f.data.kind() == kind) {
                self.frames.remove(oldest);
            }
        }
    }

    /// The server dropped its buffered frames: those from `from` on, or all of them.
    pub fn clear(&mut self, from: Option<Instant>) {
        let clear = match from {
            Some(from) => {
                self.frames.retain(|frame| frame.at < from);
                Clear::From(from)
            }
            None => {
                self.frames.clear();
                Clear::All
            }
        };
        self.clear_epoch += 1;
        self.tally.clears += 1;
        self.clears.push_back((self.clear_epoch, clear));
        while self.clears.len() > CLEARS {
            self.clears.pop_front();
        }
    }

    /// The server announced a stream (a new track starts one): the last one's report is final.
    pub fn begin(&mut self, stream: StreamInfo, now: Instant) {
        self.finish();
        self.tally = Tally {
            started: Some(now),
            asked: Some(stream),
            ..Tally::default()
        };
        self.set_stream(Some(stream));
    }

    /// The pulse's gate as of its newest estimate: kept for the track's closing line, and returned as
    /// a line to log at most once in `GATE_LOG`.
    pub fn note_gate(&mut self, now: Instant, gate: GateSample) -> Option<String> {
        if self.tally.gates.len() < GATE_KEPT {
            self.tally.gates.push(gate);
        }
        if self
            .gate_logged
            .is_some_and(|logged| now.saturating_duration_since(logged) < GATE_LOG)
        {
            return None;
        }
        self.gate_logged = Some(now);
        let jitter = if gate.jitter_ms.is_finite() {
            format!("{:.0} ms", gate.jitter_ms)
        } else {
            "unknown".to_string()
        };
        Some(format!(
            "viz gate: ratio {:.2} contrast {:.2} dominance {:.2} jitter {jitter} period {} ms locked {}",
            gate.ratio, gate.contrast, gate.dominance, gate.period_ms, gate.locked
        ))
    }

    /// A frame that could not be dated because the server's clock is not known yet.
    pub fn note_unclocked(&mut self) {
        self.tally.unclocked += 1;
    }

    /// A client subscribed: how many frames wait for it, for the log.
    pub fn note_subscriber(&mut self, now: Instant) -> String {
        self.tally.subscribers += 1;
        let waiting = self.frames.iter().filter(|f| f.at > now).count();
        format!(
            "viz subscriber: stream {}, {waiting} frames waiting",
            if self.stream.is_some() { "on" } else { "off" }
        )
    }

    /// The line for the track that just ended, once; `None` if nothing was reported or it was
    /// taken already.
    pub fn take_report(&mut self) -> Option<String> {
        self.report.take()
    }

    fn finish(&mut self) {
        let tally = std::mem::take(&mut self.tally);
        let Some(started) = tally.started else {
            return;
        };
        let names = [
            "beat", "loudness", "f_peak", "spectrum", "peak", "onset", "pulse",
        ];
        let rel = |at: Option<Instant>| {
            at.map_or("-".to_string(), |at| {
                format!("{:+}", signed_ms(at, started))
            })
        };
        let types: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(i, name)| {
                format!(
                    "{name} {} ({} .. {} ms)",
                    tally.count[i],
                    rel(tally.first[i]),
                    rel(tally.last[i])
                )
            })
            .collect();
        let asked = tally.asked.map_or(String::new(), |s| {
            format!(
                "asked beat={} loudness={} f_peak={} peak={} bins={}; ",
                s.beat, s.loudness, s.f_peak, s.peak, s.spectrum
            )
        });
        let gate = if tally.gates.is_empty() {
            String::new()
        } else {
            let of = |f: fn(&GateSample) -> f32| tally.gates.iter().map(f).collect::<Vec<_>>();
            let known: Vec<f32> = of(|g| g.jitter_ms)
                .into_iter()
                .filter(|j| j.is_finite())
                .collect();
            let known_count = known.len();
            format!(
                "; gate {} updates, {} locked: ratio {}, contrast {}, dominance {}, jitter {} ms ({known_count} known)",
                tally.gates.len(),
                tally.gates.iter().filter(|g| g.locked).count(),
                spread(of(|g| g.ratio), 2),
                spread(of(|g| g.contrast), 2),
                spread(of(|g| g.dominance), 2),
                spread(known, 0),
            )
        };
        self.report = Some(format!(
            "viz track: {asked}{}; unclocked {}; clears {}; subscribers {}{gate}",
            types.join(", "),
            tally.unclocked,
            tally.clears,
            tally.subscribers
        ));
    }

    pub fn set_stream(&mut self, stream: Option<StreamInfo>) {
        if stream.is_none() {
            self.finish();
        }
        if stream != self.stream {
            self.stream = stream;
            self.stream_epoch += 1;
        }
    }

    /// A new connection to the server: nothing from the old one is valid.
    /// Returns the line of the track it cut off, for the caller to log.
    pub fn reset(&mut self) -> Option<String> {
        self.clear(None);
        self.set_stream(None);
        self.take_report()
    }

    /// A cursor for a client that connects now: it gets the stream state and every frame that is
    /// not yet due, and is spared clears that happened before it came.
    pub fn cursor(&self) -> Cursor {
        Cursor {
            next_seq: 0,
            stream_epoch: 0,
            clear_epoch: self.clear_epoch,
        }
    }

    /// What is new for `cursor` as of `now`, or `None`.
    pub fn batch(&self, cursor: &mut Cursor, now: Instant) -> Option<Batch> {
        let stream = (cursor.stream_epoch != self.stream_epoch).then_some(self.stream);
        let clear = self.clear_since(cursor.clear_epoch);
        let mut batch = Batch {
            stream,
            clear,
            now,
            beats: Vec::new(),
            loudness: Vec::new(),
            f_peak: Vec::new(),
            spectrum: Vec::new(),
            peaks: Vec::new(),
            onsets: Vec::new(),
            pulse: None,
        };
        for frame in self
            .frames
            .iter()
            .filter(|f| f.seq >= cursor.next_seq && f.at > now)
        {
            let in_ms = signed_ms(frame.at, now);
            match &frame.data {
                Data::Beat { downbeat } => batch.beats.push((in_ms, *downbeat)),
                Data::Loudness(level) => batch.loudness.push((in_ms, *level)),
                Data::FPeak { hz, amp } => batch.f_peak.push((in_ms, *hz, *amp)),
                Data::Spectrum(bins) => batch.spectrum.push((in_ms, bins.clone())),
                Data::Peak(strength) => batch.peaks.push((in_ms, *strength)),
                Data::Onset { strength, band } => batch.onsets.push((in_ms, *strength, *band)),
                Data::Pulse {
                    beat_at,
                    period_ms,
                    confidence,
                    locked,
                } => {
                    batch.pulse =
                        Some((*period_ms, signed_ms(*beat_at, now), *confidence, *locked));
                }
            }
        }
        cursor.next_seq = self.next_seq;
        cursor.stream_epoch = self.stream_epoch;
        cursor.clear_epoch = self.clear_epoch;
        let news = batch.stream.is_some()
            || batch.clear.is_some()
            || !batch.beats.is_empty()
            || !batch.loudness.is_empty()
            || !batch.f_peak.is_empty()
            || !batch.spectrum.is_empty()
            || !batch.peaks.is_empty()
            || !batch.onsets.is_empty()
            || batch.pulse.is_some();
        news.then_some(batch)
    }

    /// The clears after `epoch`, as one: all beats everything, else the earliest `from`.
    fn clear_since(&self, epoch: u64) -> Option<Clear> {
        if epoch == self.clear_epoch {
            return None;
        }
        // Clears older than the ones remembered are gone: assume the widest.
        let oldest = self.clears.front().map_or(self.clear_epoch + 1, |c| c.0);
        if epoch + 1 < oldest {
            return Some(Clear::All);
        }
        let mut result: Option<Clear> = None;
        for (_, clear) in self.clears.iter().filter(|c| c.0 > epoch) {
            result = Some(match (result, *clear) {
                (_, Clear::All) | (Some(Clear::All), _) => Clear::All,
                (Some(Clear::From(a)), Clear::From(b)) => Clear::From(a.min(b)),
                (None, from) => from,
            });
        }
        result
    }
}

impl Batch {
    /// The `viz` event's data: only what is there. A client applies `clear` first and then adds
    /// the frames of the same event, which were sent after the clear.
    pub fn to_json(&self) -> String {
        let mut map = Map::new();
        if let Some(stream) = self.stream {
            map.insert(
                "stream".into(),
                stream.map_or(Value::Null, |s| {
                    json!({"beat": s.beat, "downbeats": s.downbeats, "loudness": s.loudness,
                            "f_peak": s.f_peak, "peak": s.peak, "spectrum": s.spectrum})
                }),
            );
        }
        match self.clear {
            Some(Clear::All) => {
                map.insert("clear".into(), json!("all"));
            }
            Some(Clear::From(from)) => {
                map.insert(
                    "clear".into(),
                    json!({"from_in_ms": signed_ms(from, self.now)}),
                );
            }
            None => {}
        }
        if !self.beats.is_empty() {
            let beats: Vec<Value> = self
                .beats
                .iter()
                .map(|(in_ms, downbeat)| json!({"in_ms": in_ms, "downbeat": downbeat}))
                .collect();
            map.insert("beats".into(), Value::Array(beats));
        }
        if !self.loudness.is_empty() {
            let loudness: Vec<Value> = self
                .loudness
                .iter()
                .map(|(in_ms, level)| json!({"in_ms": in_ms, "level": level}))
                .collect();
            map.insert("loudness".into(), Value::Array(loudness));
        }
        if !self.f_peak.is_empty() {
            let frames: Vec<Value> = self
                .f_peak
                .iter()
                .map(|(in_ms, hz, amp)| json!({"in_ms": in_ms, "hz": hz, "amp": amp}))
                .collect();
            map.insert("f_peak".into(), Value::Array(frames));
        }
        if !self.spectrum.is_empty() {
            let frames: Vec<Value> = self
                .spectrum
                .iter()
                .map(|(in_ms, bins)| json!({"in_ms": in_ms, "bins": bins}))
                .collect();
            map.insert("spectrum".into(), Value::Array(frames));
        }
        if !self.peaks.is_empty() {
            let frames: Vec<Value> = self
                .peaks
                .iter()
                .map(|(in_ms, strength)| json!({"in_ms": in_ms, "strength": strength}))
                .collect();
            map.insert("peaks".into(), Value::Array(frames));
        }
        if !self.onsets.is_empty() {
            let frames: Vec<Value> = self
                .onsets
                .iter()
                .map(|(in_ms, strength, band)| {
                    json!({"in_ms": in_ms, "strength": f64::from(*strength) / 1000.0, "band": band.name()})
                })
                .collect();
            map.insert("onsets".into(), Value::Array(frames));
        }
        if let Some((period_ms, phase_in_ms, confidence, locked)) = self.pulse {
            map.insert(
                "pulse".into(),
                json!({
                    "period_ms": period_ms,
                    "phase_in_ms": phase_in_ms,
                    "confidence": f64::from(confidence) / 1000.0,
                    "locked": locked,
                }),
            );
        }
        Value::Object(map).to_string()
    }
}

/// The queue as the connection task and the HTTP handlers share it.
pub type SharedViz = std::sync::Arc<std::sync::RwLock<VizQueue>>;

/// What the daemon asks the server to stream: everything Music Assistant has, so the screen can
/// show each type. The server answers with the layout it really streams.
pub fn request() -> syncspin_client::VisualizerConfig {
    syncspin_client::VisualizerConfig {
        beat: true,
        loudness: true,
        f_peak: true,
        peak: true,
        spectrum: Some(syncspin_client::VisualizerSpectrum {
            n_disp_bins: 16,
            scale: syncspin_client::SpectrumScale::Mel,
            f_min: 30,
            f_max: 16_000,
        }),
        rate_max: 30,
        ..syncspin_client::VisualizerConfig::default()
    }
}

/// Feeds one client event into the queue. `at` converts a server timestamp (microseconds) into
/// the local instant the audio is heard, `None` while the clock is unknown. Returns whether the
/// event was a visualizer event.
pub fn feed(
    queue: &mut VizQueue,
    event: &syncspin_client::Event,
    at: impl Fn(i64) -> Option<Instant>,
) -> bool {
    use syncspin_client::{Event, VisualizerData};
    match event {
        Event::VisualizerStart(stream) => queue.begin(
            StreamInfo {
                beat: stream.beat,
                downbeats: stream.downbeats,
                loudness: stream.loudness,
                f_peak: stream.f_peak,
                peak: stream.peak,
                spectrum: stream.spectrum.map_or(0, |layout| layout.n_disp_bins),
            },
            Instant::now(),
        ),
        Event::Visualizer(frame) => {
            let data = match &frame.data {
                VisualizerData::Beat { downbeat } => Some(Data::Beat {
                    downbeat: *downbeat,
                }),
                VisualizerData::Loudness(level) => Some(Data::Loudness(*level)),
                VisualizerData::FPeak {
                    frequency_hz,
                    amplitude,
                } => Some(Data::FPeak {
                    hz: *frequency_hz,
                    amp: *amplitude,
                }),
                VisualizerData::Spectrum(bins) => Some(Data::Spectrum(bins.clone())),
                VisualizerData::Peak(strength) => Some(Data::Peak(*strength)),
                _ => None,
            };
            match (data, at(frame.timestamp_us)) {
                (Some(data), Some(when)) => queue.ingest(when, data),
                (Some(_), None) => queue.note_unclocked(),
                _ => {}
            }
        }
        Event::VisualizerClear { from_timestamp } => match from_timestamp {
            Some(us) => match at(*us) {
                Some(from) => queue.clear(Some(from)),
                None => queue.clear(None),
            },
            None => queue.clear(None),
        },
        Event::VisualizerEnd => queue.set_stream(None),
        _ => return false,
    }
    if let Some(line) = queue.take_report() {
        eprintln!("[takt] {line}");
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(base: Instant, ms: u64) -> Instant {
        base + Duration::from_millis(ms)
    }

    fn info(beat: bool, downbeats: bool) -> StreamInfo {
        StreamInfo {
            beat,
            downbeats,
            ..StreamInfo::default()
        }
    }

    fn beat() -> Data {
        Data::Beat { downbeat: false }
    }

    fn json(batch: &Batch) -> serde_json::Value {
        serde_json::from_str(&batch.to_json()).unwrap()
    }

    #[test]
    fn frames_are_in_ms_from_now_and_sorted_by_kind() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut cursor = queue.cursor();
        queue.ingest(at(now, 400), beat());
        queue.ingest(at(now, 380), Data::Loudness(31_200));
        queue.ingest(at(now, 900), Data::Beat { downbeat: true });
        let batch = queue.batch(&mut cursor, now).unwrap();
        let value = json(&batch);
        assert_eq!(value["beats"][0]["in_ms"], 400);
        assert_eq!(value["beats"][1]["downbeat"], true);
        assert_eq!(
            value["loudness"][0],
            serde_json::json!({"in_ms": 380, "level": 31_200})
        );
        assert!(value.get("stream").is_none() && value.get("clear").is_none());
    }

    #[test]
    fn nothing_new_gives_no_batch_and_nothing_is_sent_twice() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut cursor = queue.cursor();
        assert!(queue.batch(&mut cursor, now).is_none());
        queue.ingest(at(now, 500), beat());
        assert!(queue.batch(&mut cursor, now).is_some());
        assert!(queue.batch(&mut cursor, now).is_none());
    }

    #[test]
    fn a_past_frame_is_not_sent() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut cursor = queue.cursor();
        queue.ingest(now, beat());
        queue.ingest(at(now, 300), beat());
        let later = at(now, 100);
        let value = json(&queue.batch(&mut cursor, later).unwrap());
        assert_eq!(value["beats"].as_array().unwrap().len(), 1);
        assert_eq!(value["beats"][0]["in_ms"], 200);
    }

    #[test]
    fn each_connection_has_its_own_cursor_and_a_late_one_gets_what_is_not_yet_due() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut first = queue.cursor();
        queue.ingest(at(now, 500), beat());
        assert!(queue.batch(&mut first, now).is_some());
        let mut late = queue.cursor();
        let value = json(&queue.batch(&mut late, now).unwrap());
        assert_eq!(value["beats"].as_array().unwrap().len(), 1);
        assert!(queue.batch(&mut first, now).is_none());
        assert!(queue.batch(&mut late, now).is_none());
    }

    #[test]
    fn a_clear_with_a_time_drops_later_frames_and_tells_the_client() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut cursor = queue.cursor();
        queue.ingest(at(now, 300), beat());
        queue.ingest(at(now, 900), beat());
        assert!(queue.batch(&mut cursor, now).is_some());
        queue.clear(Some(at(now, 600)));
        let mut fresh = queue.cursor();
        let value = json(&queue.batch(&mut fresh, now).unwrap());
        assert_eq!(
            value["beats"].as_array().unwrap().len(),
            1,
            "the 900 ms beat is void"
        );
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(value["clear"], serde_json::json!({"from_in_ms": 600}));
        assert!(value
            .get("beats")
            .is_none_or(|b| b.as_array().unwrap().is_empty()));
    }

    #[test]
    fn a_clear_without_a_time_drops_everything() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut cursor = queue.cursor();
        queue.ingest(at(now, 300), beat());
        assert!(queue.batch(&mut cursor, now).is_some());
        queue.clear(None);
        queue.ingest(at(now, 700), Data::Loudness(5));
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(value["clear"], "all");
        assert_eq!(value["loudness"][0]["in_ms"], 700);
        assert!(value["beats"].as_array().is_none_or(Vec::is_empty));
    }

    #[test]
    fn two_clears_between_ticks_combine_to_the_widest() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut cursor = queue.cursor();
        queue.clear(Some(at(now, 800)));
        queue.clear(Some(at(now, 500)));
        assert_eq!(
            json(&queue.batch(&mut cursor, now).unwrap())["clear"]["from_in_ms"],
            500
        );
        queue.clear(Some(at(now, 500)));
        queue.clear(None);
        assert_eq!(
            json(&queue.batch(&mut cursor, now).unwrap())["clear"],
            "all"
        );
    }

    #[test]
    fn the_stream_is_reported_when_it_changes_and_when_it_ends() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let mut cursor = queue.cursor();
        queue.set_stream(Some(info(false, false)));
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(
            value["stream"],
            serde_json::json!({"beat": false, "downbeats": false, "loudness": false,
                "f_peak": false, "peak": false, "spectrum": 0})
        );
        queue.set_stream(Some(info(true, false)));
        assert_eq!(
            json(&queue.batch(&mut cursor, now).unwrap())["stream"]["beat"],
            true
        );
        queue.set_stream(None);
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert!(value["stream"].is_null() && value.as_object().unwrap().contains_key("stream"));
        // A client that comes in now learns the state at once.
        queue.set_stream(Some(info(true, true)));
        let mut late = queue.cursor();
        assert_eq!(
            json(&queue.batch(&mut late, now).unwrap())["stream"]["downbeats"],
            true
        );
    }

    #[test]
    fn a_reset_forgets_frames_and_the_stream() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        queue.set_stream(Some(info(true, false)));
        let mut cursor = queue.cursor();
        queue.ingest(at(now, 500), beat());
        queue.reset();
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert!(value["stream"].is_null());
        assert_eq!(value["clear"], "all");
        assert!(value["beats"].as_array().is_none_or(Vec::is_empty));
    }

    #[test]
    fn a_burst_stays_bounded_and_keeps_the_newest() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        for i in 0..10_000_u64 {
            queue.ingest(at(now, 1000 + i), Data::Loudness(i as u16));
        }
        assert!(queue.len() <= 512);
        let mut cursor = queue.cursor();
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        let last = value["loudness"]
            .as_array()
            .unwrap()
            .last()
            .unwrap()
            .clone();
        assert_eq!(last["in_ms"], 1000 + 9_999);
    }

    #[test]
    fn a_cursor_that_missed_more_clears_than_are_remembered_gets_all() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        let mut cursor = queue.cursor();
        for i in 0..20_u64 {
            queue.clear(Some(at(now, 1000 + i)));
        }
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(value["clear"], "all");
    }

    #[test]
    fn a_slow_reader_does_not_grow_anything() {
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        let _never_reads = queue.cursor();
        for i in 0..5_000_u64 {
            queue.ingest(at(now, i), beat());
            queue.clear(Some(at(now, i + 10_000)));
        }
        assert!(queue.len() <= 512 && queue.pending_clears() <= 16);
    }

    #[test]
    fn the_request_asks_for_all_five_types() {
        let config = request();
        assert!(config.beat && config.loudness && config.f_peak && config.peak);
        let spectrum = config.spectrum.expect("a spectrum layout");
        assert_eq!(spectrum.n_disp_bins, 16);
        assert_eq!(
            (spectrum.scale, spectrum.f_min, spectrum.f_max),
            (syncspin_client::SpectrumScale::Mel, 30, 16_000)
        );
        assert_eq!(config.rate_max, 30);
    }

    #[test]
    fn client_events_fill_the_queue() {
        use syncspin_client::{Event, VisualizerData, VisualizerFrame, VisualizerStream};
        let (mut queue, now) = (VizQueue::new(512), Instant::now());
        // The server's clock reads 1_000_000 us at `now`.
        let at = |us: i64| now.checked_add(Duration::from_micros((us - 1_000_000) as u64));
        let start = Event::VisualizerStart(VisualizerStream {
            beat: true,
            downbeats: false,
            loudness: true,
            f_peak: false,
            peak: false,
            spectrum: None,
            rate_max: 20,
        });
        assert!(feed(&mut queue, &start, at));
        let beat = Event::Visualizer(VisualizerFrame {
            timestamp_us: 1_500_000,
            data: VisualizerData::Beat { downbeat: false },
        });
        let loud = Event::Visualizer(VisualizerFrame {
            timestamp_us: 1_400_000,
            data: VisualizerData::Loudness(777),
        });
        let peak = Event::Visualizer(VisualizerFrame {
            timestamp_us: 1_400_000,
            data: VisualizerData::Peak(9),
        });
        for event in [&beat, &loud, &peak] {
            assert!(feed(&mut queue, event, at));
        }
        let mut cursor = queue.cursor();
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(value["stream"]["beat"], true);
        assert_eq!(value["beats"][0]["in_ms"], 500);
        assert_eq!(value["loudness"][0]["level"], 777);
        assert_eq!(queue.len(), 3, "beat, loudness and peak are queued");
        assert!(feed(
            &mut queue,
            &Event::VisualizerClear {
                from_timestamp: Some(1_450_000)
            },
            at
        ));
        assert_eq!(
            queue.len(),
            2,
            "the 500 ms beat is void, loudness and peak stay"
        );
        assert!(feed(&mut queue, &Event::VisualizerEnd, at));
        assert!(json(&queue.batch(&mut cursor, now).unwrap())["stream"].is_null());
        assert!(!feed(&mut queue, &Event::TrackCleared, at));
    }

    #[test]
    fn a_frame_before_the_clock_is_known_is_dropped() {
        use syncspin_client::{Event, VisualizerData, VisualizerFrame};
        let mut queue = VizQueue::new(512);
        let frame = Event::Visualizer(VisualizerFrame {
            timestamp_us: 5,
            data: VisualizerData::Loudness(1),
        });
        assert!(feed(&mut queue, &frame, |_| None));
        assert_eq!(queue.len(), 0);
    }

    #[test]
    fn a_frame_before_the_clock_is_known_is_counted_in_the_tracks_line() {
        use syncspin_client::{Event, VisualizerData, VisualizerFrame};
        let mut queue = VizQueue::new(512);
        queue.begin(StreamInfo::default(), Instant::now());
        let frame = Event::Visualizer(VisualizerFrame {
            timestamp_us: 5,
            data: VisualizerData::Loudness(1),
        });
        feed(&mut queue, &frame, |_| None);
        feed(&mut queue, &frame, |_| None);
        queue.set_stream(None);
        let line = queue.take_report().expect("a line at the end");
        assert!(line.contains("unclocked 2;"), "{line}");
    }

    #[test]
    fn all_five_types_reach_the_batch_with_their_own_keys() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        let mut cursor = queue.cursor();
        queue.ingest(at(now, 300), Data::FPeak { hz: 440, amp: 9000 });
        queue.ingest(at(now, 310), Data::Spectrum(vec![1, 2, 3]));
        queue.ingest(at(now, 320), Data::Peak(200));
        queue.ingest(at(now, 330), beat());
        queue.ingest(at(now, 340), Data::Loudness(7));
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(
            value["f_peak"][0],
            serde_json::json!({"in_ms": 300, "hz": 440, "amp": 9000})
        );
        assert_eq!(
            value["spectrum"][0],
            serde_json::json!({"in_ms": 310, "bins": [1, 2, 3]})
        );
        assert_eq!(
            value["peaks"][0],
            serde_json::json!({"in_ms": 320, "strength": 200})
        );
        assert_eq!(value["beats"][0]["in_ms"], 330);
        assert_eq!(value["loudness"][0]["level"], 7);
    }

    #[test]
    fn an_onset_the_daemon_found_reaches_the_batch_apart_from_the_servers_peaks() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        let mut cursor = queue.cursor();
        queue.ingest(at(now, 400), Data::Peak(90));
        queue.ingest(
            at(now, 410),
            Data::Onset {
                strength: 750,
                band: crate::onset::Band::Low,
            },
        );
        queue.ingest(
            at(now, 150),
            Data::Onset {
                strength: 1000,
                band: crate::onset::Band::High,
            },
        );
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(
            value["onsets"][0],
            serde_json::json!({"in_ms": 410, "strength": 0.75, "band": "low"})
        );
        assert_eq!(value["onsets"][1]["band"], "high");
        assert_eq!(
            value["peaks"].as_array().unwrap().len(),
            1,
            "peaks stay the server's"
        );
    }

    #[test]
    fn onsets_alone_make_a_batch_and_a_flood_of_them_is_bounded() {
        let (mut queue, now) = (VizQueue::new(8), Instant::now());
        let mut cursor = queue.cursor();
        for i in 0..100_u64 {
            queue.ingest(
                at(now, 1_000 + i),
                Data::Onset {
                    strength: 500,
                    band: crate::onset::Band::Mid,
                },
            );
        }
        assert_eq!(queue.len(), 8);
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(value["onsets"].as_array().unwrap().len(), 8);
        assert!(value.get("beats").is_none());
    }

    #[test]
    fn a_pulse_reaches_the_batch_as_one_object_dated_to_the_next_beat() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        let mut cursor = queue.cursor();
        let pulse = |beat: u64, locked| Data::Pulse {
            beat_at: at(now, beat),
            period_ms: 500,
            confidence: 850,
            locked,
        };
        // Two in a batch: the newest one is the one that counts.
        queue.ingest(at(now, 300), pulse(220, false));
        queue.ingest(at(now, 320), pulse(240, true));
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(
            value["pulse"],
            serde_json::json!({"period_ms": 500, "phase_in_ms": 240, "confidence": 0.85, "locked": true})
        );
        assert!(value.get("beats").is_none());
        assert!(
            queue.batch(&mut cursor, now).is_none(),
            "nothing new, no batch"
        );
    }

    #[test]
    fn a_batch_without_a_pulse_has_no_pulse_key() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        let mut cursor = queue.cursor();
        queue.ingest(at(now, 100), beat());
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert!(value.get("pulse").is_none());
    }

    #[test]
    fn a_flood_of_one_type_does_not_push_out_another() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        queue.ingest(at(now, 5_000), beat());
        for i in 0..10_000_u64 {
            queue.ingest(at(now, 1000 + i), Data::Loudness(i as u16));
        }
        let mut cursor = queue.cursor();
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(value["beats"].as_array().unwrap().len(), 1);
        assert_eq!(value["loudness"].as_array().unwrap().len(), 256);
    }

    #[test]
    fn a_clear_with_a_time_drops_later_frames_of_every_type() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        queue.ingest(at(now, 300), Data::Spectrum(vec![1]));
        queue.ingest(at(now, 900), Data::Spectrum(vec![2]));
        queue.ingest(at(now, 900), Data::Peak(1));
        queue.ingest(at(now, 900), Data::FPeak { hz: 1, amp: 1 });
        queue.clear(Some(at(now, 600)));
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn the_stream_carries_every_flag_and_the_spectrum_size() {
        let (mut queue, now) = (VizQueue::new(256), Instant::now());
        let mut cursor = queue.cursor();
        queue.set_stream(Some(StreamInfo {
            beat: false,
            downbeats: false,
            loudness: true,
            f_peak: true,
            peak: false,
            spectrum: 16,
        }));
        let value = json(&queue.batch(&mut cursor, now).unwrap());
        assert_eq!(
            value["stream"],
            serde_json::json!({"beat": false, "downbeats": false, "loudness": true,
                "f_peak": true, "peak": false, "spectrum": 16})
        );
        // MA announces twice, the second time with beats: one more change, nothing lost.
        queue.set_stream(Some(StreamInfo {
            beat: true,
            downbeats: false,
            loudness: true,
            f_peak: true,
            peak: false,
            spectrum: 16,
        }));
        assert_eq!(
            json(&queue.batch(&mut cursor, now).unwrap())["stream"]["beat"],
            true
        );
    }

    #[test]
    fn a_finished_track_leaves_one_report_line_with_counts_and_times() {
        let t0 = Instant::now();
        let mut queue = VizQueue::new(CAPACITY);
        let stream = StreamInfo {
            beat: true,
            loudness: true,
            ..StreamInfo::default()
        };
        queue.begin(stream, t0);
        queue.ingest(
            t0 + Duration::from_millis(100),
            Data::Beat { downbeat: true },
        );
        queue.ingest(
            t0 + Duration::from_millis(900),
            Data::Beat { downbeat: false },
        );
        queue.ingest(t0 + Duration::from_millis(50), Data::Loudness(7));
        queue.note_unclocked();
        queue.clear(None);
        queue.set_stream(None);
        let line = queue.take_report().expect("a line at the end");
        assert!(
            line.starts_with("viz track: asked beat=true loudness=true"),
            "{line}"
        );
        assert!(line.contains("beat 2 (+100 .. +900 ms)"), "{line}");
        assert!(line.contains("loudness 1 (+50 .. +50 ms)"), "{line}");
        assert!(line.contains("spectrum 0 (- .. - ms)"), "{line}");
        assert!(
            line.contains("unclocked 1; clears 1; subscribers 0"),
            "{line}"
        );
        assert!(queue.take_report().is_none(), "reported once");
    }

    fn gate(ratio: f32, contrast: f32, locked: bool) -> GateSample {
        GateSample {
            ratio,
            contrast,
            dominance: 1.0 + ratio,
            jitter_ms: 20.0 * contrast,
            period_ms: 724,
            locked,
        }
    }

    #[test]
    fn the_gate_is_logged_once_in_five_seconds() {
        let t0 = Instant::now();
        let mut queue = VizQueue::new(CAPACITY);
        let line = queue
            .note_gate(t0, gate(0.25, 1.5, false))
            .expect("the first");
        assert_eq!(
            line,
            "viz gate: ratio 0.25 contrast 1.50 dominance 1.25 jitter 30 ms period 724 ms locked false"
        );
        let at = |ms| t0 + Duration::from_millis(ms);
        assert!(queue.note_gate(at(4_999), gate(0.3, 1.5, false)).is_none());
        assert!(queue.note_gate(at(5_000), gate(0.3, 1.5, true)).is_some());
        assert!(queue.note_gate(at(9_999), gate(0.3, 1.5, true)).is_none());
        assert!(queue.note_gate(at(10_000), gate(0.3, 1.5, true)).is_some());
    }

    #[test]
    fn a_track_keeps_at_most_gate_kept_gate_samples() {
        let (mut queue, t0) = (VizQueue::new(256), Instant::now());
        let sample = GateSample {
            ratio: 0.5,
            contrast: 1.5,
            dominance: 1.2,
            jitter_ms: 10.0,
            period_ms: 500,
            locked: true,
        };
        for _ in 0..GATE_KEPT + 10 {
            queue.note_gate(t0, sample);
        }
        assert_eq!(queue.tally.gates.len(), GATE_KEPT);
    }

    #[test]
    fn a_finished_track_reports_how_its_gate_looked_from_the_lowest_to_the_highest() {
        let t0 = Instant::now();
        let mut queue = VizQueue::new(CAPACITY);
        queue.begin(StreamInfo::default(), t0);
        // Ratios 0.1 / 0.5 / 0.9, contrasts 1.0 / 1.2 / 2.0, one of three updates locked, and a
        // jitter that is still unknown (infinite) at the first.
        let mut first = gate(0.1, 1.0, false);
        first.jitter_ms = f32::INFINITY;
        queue.note_gate(t0, first);
        queue.note_gate(t0 + Duration::from_millis(256), gate(0.5, 1.2, false));
        queue.note_gate(t0 + Duration::from_millis(512), gate(0.9, 2.0, true));
        queue.set_stream(None);
        let line = queue.take_report().expect("a line at the end");
        assert!(
            line.contains("; gate 3 updates, 1 locked: ratio 0.10/0.50/0.90, contrast 1.00/1.20/2.00, dominance 1.10/1.50/1.90, jitter 24/40/40 ms (2 known)"),
            "{line}"
        );
        // A track without a single estimate says nothing about a gate.
        queue.begin(StreamInfo::default(), t0);
        queue.set_stream(None);
        assert!(!queue.take_report().unwrap().contains("gate"));
    }

    #[test]
    fn the_next_stream_start_closes_the_track_before_it() {
        let t0 = Instant::now();
        let mut queue = VizQueue::new(CAPACITY);
        queue.begin(StreamInfo::default(), t0);
        queue.ingest(t0, Data::Peak(3));
        queue.begin(StreamInfo::default(), t0 + Duration::from_secs(200));
        assert!(queue.take_report().unwrap().contains("peak 1"));
    }

    #[test]
    fn a_subscriber_is_told_whether_a_stream_is_on_and_how_much_waits() {
        let t0 = Instant::now();
        let mut queue = VizQueue::new(CAPACITY);
        assert_eq!(
            queue.note_subscriber(t0),
            "viz subscriber: stream off, 0 frames waiting"
        );
        queue.begin(StreamInfo::default(), t0);
        queue.ingest(t0 + Duration::from_secs(1), Data::Peak(1));
        queue.ingest(t0 + Duration::from_secs(2), Data::Peak(1));
        queue.ingest(t0, Data::Peak(1));
        queue.ingest(t0 - Duration::from_secs(1), Data::Peak(1));
        assert_eq!(
            queue.note_subscriber(t0),
            "viz subscriber: stream on, 2 frames waiting",
            "the two ahead of now wait; the one at now and the one behind do not"
        );
        queue.note_subscriber(t0);
        queue.set_stream(None);
        let line = queue.take_report().expect("a line at the end");
        assert!(line.ends_with("subscribers 2"), "{line}");
    }

    #[test]
    fn a_reset_returns_the_line_of_the_track_it_cut_off() {
        let t0 = Instant::now();
        let mut queue = VizQueue::new(CAPACITY);
        queue.begin(StreamInfo::default(), t0);
        queue.ingest(t0, Data::Peak(3));
        assert!(queue.reset().unwrap().contains("peak 1"));
        assert!(queue.reset().is_none());
    }

    #[test]
    fn the_queue_has_a_debug_form_that_names_it() {
        assert!(format!("{:?}", VizQueue::new(4)).contains("VizQueue"));
    }

    #[test]
    fn each_kind_of_news_alone_makes_a_batch() {
        let now = Instant::now();
        let kinds = [
            Data::Beat { downbeat: false },
            Data::Loudness(5),
            Data::FPeak { hz: 440, amp: 3 },
            Data::Spectrum(vec![1, 2, 3]),
            Data::Peak(7),
            Data::Onset {
                strength: 500,
                band: crate::onset::Band::Mid,
            },
            Data::Pulse {
                beat_at: at(now, 200),
                period_ms: 500,
                confidence: 800,
                locked: false,
            },
        ];
        for data in kinds {
            let mut queue = VizQueue::new(256);
            let mut cursor = queue.cursor();
            queue.ingest(at(now, 100), data);
            assert!(queue.batch(&mut cursor, now).is_some());
            assert!(queue.batch(&mut cursor, now).is_none());
        }
    }

    /// The app reads this very file (`app/src/viz.rs`): the two ends of the `viz` contract are
    /// pinned to one fixture, so a renamed key or band fails here or there.
    #[test]
    fn a_batch_serialises_to_the_fixture_the_app_reads() {
        let now = Instant::now();
        let batch = Batch {
            stream: Some(Some(StreamInfo {
                beat: true,
                downbeats: true,
                loudness: true,
                f_peak: true,
                peak: true,
                spectrum: 16,
            })),
            clear: Some(Clear::From(now - Duration::from_millis(120))),
            now,
            beats: vec![(40, true)],
            loudness: vec![(50, 700)],
            f_peak: vec![(60, 440, 3000)],
            spectrum: vec![(70, vec![1, 2, 3, 4])],
            peaks: vec![(80, 9)],
            onsets: vec![(90, 850, crate::onset::Band::Mid)],
            pulse: Some((600, 250, 900, true)),
        };
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/viz_event.json")).unwrap();
        let sent: serde_json::Value = serde_json::from_str(&batch.to_json()).unwrap();
        assert_eq!(sent, fixture);
    }
}
