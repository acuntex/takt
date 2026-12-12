#!/usr/bin/env node
// Host harness: how well do the daemon's own onsets give the tempo and the phase of the music?
// A causal estimator reads only the onsets (what the app gets), and its beat grid is compared with
// Music Assistant's beats of the same track, where a second play has them.
//   cd daemon && TAKT_DUMP_PCM=<dir>/pcm.raw cargo test --locked --release dump_onsets \
//     -- --ignored --nocapture | grep ^ONSET | cut -d' ' -f2- > <onsets.txt>
//   node scripts/viz/tempo.js <recording-dir> <onsets.txt>
"use strict";
const fs = require("fs");
const path = require("path");
const { tracksOf, readJsonl, percentile } = require("./analyze");

const RATE = 48000;
const FRAME = 4;
const WINDOW_S = 8; // the onsets the estimate looks at
const STEP_S = 0.25; // how often it is renewed
const MIN_LAG = 0.3; // 200 BPM
const MAX_LAG = 1.0; // 60 BPM
const RES = 0.01; // the grid of the autocorrelation, seconds

// Where in the sink clock (ms) byte `b` of the PCM is handed to the player.
function byteTime(chunks, b) {
  let lo = 0;
  let hi = chunks.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (chunks[mid].bytes >= b) hi = mid;
    else lo = mid + 1;
  }
  const c = chunks[lo];
  return c.t - ((c.bytes - b) / (RATE * FRAME)) * 1000;
}

// The tempo (seconds per beat), the phase (a time of a beat) and a confidence from the onsets
// (time in s, strength) in the window before `now`.
function estimate(onsets, now) {
  const from = now - WINDOW_S;
  const inWin = onsets.filter((o) => o.t > from && o.t <= now);
  if (inWin.length < 8) return null;
  const n = Math.round(WINDOW_S / RES);
  const x = new Float64Array(n);
  for (const o of inWin) x[Math.min(n - 1, Math.floor((o.t - from) / RES))] += o.s;
  // The autocorrelation, with the onsets spread over 30 ms so that a few ms of jitter does not
  // split a peak.
  const blur = new Float64Array(n);
  for (let i = 0; i < n; i++) {
    for (let k = -3; k <= 3; k++) {
      if (i + k >= 0 && i + k < n) blur[i + k] += x[i] * (1 - Math.abs(k) / 4);
    }
  }
  // The autocorrelation per lag, then a comb: a lag scores with its own value and half of the
  // value at twice the lag, so the beat wins over its multiples; a mild prior around 120 BPM
  // (a log-normal over half an octave) keeps it from choosing a fast subdivision.
  const acf = new Float64Array(Math.round((2 * MAX_LAG) / RES) + 1);
  for (let lag = Math.round(MIN_LAG / RES); lag < acf.length; lag++) {
    let acc = 0;
    for (let i = 0; i + lag < n; i++) acc += x[i] * blur[i + lag];
    acf[lag] = acc / (n - lag);
  }
  let best = null;
  let sum = 0;
  let count = 0;
  for (let lag = Math.round(MIN_LAG / RES); lag <= Math.round(MAX_LAG / RES); lag++) {
    const prior = Math.exp(-0.5 * (Math.log2((lag * RES) / 0.5) / 0.5) ** 2);
    const acc = (acf[lag] + 0.5 * acf[2 * lag]) * prior;
    sum += acc;
    count++;
    if (best === null || acc > best.acc) best = { lag, acc };
  }
  if (!best || best.acc <= 0) return null;
  const period = best.lag * RES;
  // The phase: the offset in [0, period) at which the onsets cluster.
  let c = 0;
  let s = 0;
  for (const o of inWin) {
    const a = (2 * Math.PI * (o.t % period)) / period;
    c += o.s * Math.cos(a);
    s += o.s * Math.sin(a);
  }
  const offset = ((((Math.atan2(s, c) / (2 * Math.PI)) * period) % period) + period) % period;
  const strength = Math.hypot(c, s) / inWin.reduce((a, o) => a + o.s, 0);
  return { period, offset, confidence: best.acc / (sum / count), strength };
}

function run(dir, onsetFile) {
  const events = readJsonl(path.join(dir, "events.jsonl"));
  const chunks = readJsonl(path.join(dir, "chunks.jsonl"));
  const dated = fs
    .readFileSync(onsetFile, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [sample, strength] = l.split(" ");
      return { t: byteTime(chunks, Number(sample) * FRAME) / 1000, s: Number(strength) };
    });
  const list = tracksOf(events);
  const rows = [];
  list.forEach((track, i) => {
    const until = i + 1 < list.length ? list[i + 1].start : Infinity;
    const beats = track.beats.map((b) => b / 1000).sort((a, b) => a - b);
    if (beats.length < 16) return;
    const gaps = beats
      .slice(1)
      .map((b, k) => b - beats[k])
      .filter((g) => g > 0.2 && g < 2);
    gaps.sort((a, b) => a - b);
    const ref = percentile(gaps, 0.5);
    const inTrack = dated.filter((o) => o.t >= track.start / 1000 && o.t < until / 1000);
    let tempoExact = 0;
    let tempoOctave = 0;
    let samples = 0;
    const phase = [];
    for (const b of beats) {
      if (b < track.start / 1000 + WINDOW_S) continue;
      const e = estimate(inTrack, b - 0.05);
      if (!e) continue;
      samples++;
      const ratio = Math.log2(e.period / ref);
      if (Math.abs(ratio) < 0.06) tempoExact++;
      else if (Math.abs(ratio - Math.round(ratio)) < 0.06) tempoOctave++;
      // The grid's nearest beat to the real one, ms (positive: the grid is late).
      const d = (((b - e.offset) % e.period) + e.period) % e.period;
      const err = d > e.period / 2 ? d - e.period : d;
      phase.push(Math.abs(err) * 1000);
    }
    phase.sort((a, b) => a - b);
    rows.push({
      track: i + 1,
      beats: beats.length,
      refBpm: (60 / ref).toFixed(1),
      samples,
      exact: samples ? Math.round((100 * tempoExact) / samples) : null,
      octave: samples ? Math.round((100 * tempoOctave) / samples) : null,
      phaseMedian: phase.length ? percentile(phase, 0.5).toFixed(0) : null,
      within50: phase.length
        ? Math.round((100 * phase.filter((p) => p <= 50).length) / phase.length)
        : null,
    });
  });
  console.log(
    "track | beats | ref BPM | samples | tempo exact % | tempo octave off % | phase median ms | beats within 50 ms %"
  );
  for (const r of rows) {
    console.log(
      [r.track, r.beats, r.refBpm, r.samples, r.exact, r.octave, r.phaseMedian, r.within50].join(
        " | "
      )
    );
  }
}

if (require.main === module) {
  if (process.argv.length < 4) {
    console.error("usage: node scripts/viz/tempo.js <recording-dir> <onsets.txt>");
    process.exit(2);
  }
  run(process.argv[2], process.argv[3]);
}
module.exports = { estimate };
