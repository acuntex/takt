#!/usr/bin/env node
// Host harness: derives the app's calibration values from recorded visualizer runs and prints them
// with their evidence, next to the values the app has now.
//   node scripts/viz/calibrate.js <recording-dir | features.json>...
//   node scripts/viz/calibrate.js --export <recording-dir> <features.json>
// A recording dir is what record.js and the `pacat` stand-in wrote (see analyze.js). A features
// file holds the viz events and the audio onsets of such a run, never the audio itself, so a corpus
// of runs can be kept without copyrighted material.
"use strict";
const fs = require("fs");
const path = require("path");
const { onsets, tracksOf, percentile, readJsonl, SYNC_MS } = require("./analyze.js");

const CALIB_RS = path.join(__dirname, "..", "..", "app", "src", "calib.rs");
const BANDS = 16;
// A beat this late is not noticed (an assumption of the design, see NOT_MEASURABLE).
const LATE_OK_MS = 45;

// The constants of app/src/calib.rs, read from the source so the report never compares against a
// stale copy.
function currentConstants(file = CALIB_RS) {
  const src = fs.readFileSync(file, "utf8");
  const num = (name) => {
    const m = src.match(new RegExp(`const ${name}: f32 = ([0-9.]+);`));
    if (!m) throw new Error(`constant ${name} not found in ${file}`);
    return Number(m[1]);
  };
  const pair = (name) => {
    const m = src.match(new RegExp(`const ${name}: \\(f32, f32\\) = \\(([0-9.]+), ([0-9.]+)\\);`));
    if (!m) throw new Error(`constant ${name} not found in ${file}`);
    return [Number(m[1]), Number(m[2])];
  };
  return {
    loStart: num("LO_START"),
    hiStart: num("HI_START"),
    rate: num("RATE"),
    minSpan: num("MIN_SPAN"),
    silence: num("SILENCE"),
    tail: num("TAIL"),
    quietBelow: num("QUIET_BELOW"),
    quietEnter: num("QUIET_ENTER"),
    bandFloor: num("BAND_FLOOR"),
    targetBass: num("TARGET_BASS"),
    targetMid: num("TARGET_MID"),
    targetTop: num("TARGET_TOP"),
    gain: pair("GAIN"),
  };
}

// The bands' target shape of calib.rs (`target`), its levels read from the source: the bass for
// bins 0 to 2, falling in a straight line to the mids at bin 10, and the top for the last three.
function bandTarget(band, c = currentConstants()) {
  if (band <= 2) return c.targetBass;
  if (band <= 9) return c.targetBass - ((band - 2) / 8) * (c.targetBass - c.targetMid);
  return band <= 12 ? c.targetMid : c.targetTop;
}

// The app's calibration state at a (re)connect. A track change does not reset it, so the tracks of
// one recording share a state (a recording is one connection).
function start(c) {
  return { lo: c.loStart, hi: c.hiStart, quiet: false, against: 0 };
}

// Runs the app's range calibration and quiet rule over `frames` ([ms, level]) and returns the
// quiet share and the final range.
function simulate(frames, c, state = start(c)) {
  let { lo, hi, quiet, against } = state;
  let total = 0;
  let quietTime = 0;
  for (let i = 1; i < frames.length; i++) {
    const [t, x] = frames[i];
    const dt = Math.min(0.2, (t - frames[i - 1][0]) / 1000);
    if (dt <= 0) continue;
    if (x >= c.silence) {
      lo += c.rate * dt * (c.tail - (x < lo ? 1 : 0));
      lo = Math.min(lo, hi - c.minSpan);
      hi += c.rate * dt * ((x > hi ? 1 : 0) - c.tail);
      hi = Math.max(hi, lo + c.minSpan);
    }
    const raw = x < lo - c.quietBelow * (hi - lo) || x < c.silence;
    // Quiet is entered after a second below the limit and left on the first frame above it.
    if (raw) {
      against += dt;
      if (against >= c.quietEnter) quiet = true;
    } else {
      against = 0;
      quiet = false;
    }
    total += dt;
    if (quiet) quietTime += dt;
  }
  Object.assign(state, { lo, hi, quiet, against });
  return {
    quietShare: total ? quietTime / total : null,
    lo,
    hi,
    seconds: total,
  };
}

function median(values) {
  if (!values.length) return null;
  const s = values.slice().sort((a, b) => a - b);
  return s[Math.floor(s.length / 2)];
}

const round = (v, digits = 3) => (v === null ? null : Number(v.toFixed(digits)));

// What one track of a recording says. `hits` are the audio onsets (ms, same clock as the events).
function derive(track, hits, c, until = Infinity, state = start(c)) {
  const inTrack = (t) => t >= track.start - 250 && t < until;
  const onsetsHere = hits.filter(inTrack);
  const beats = track.beats.slice().sort((a, b) => a - b);
  const deltas = [];
  for (const b of beats) {
    let best = null;
    for (const o of onsetsHere) if (best === null || Math.abs(b - o) < Math.abs(b - best)) best = o;
    if (best !== null && Math.abs(b - best) <= SYNC_MS) deltas.push(b - best);
  }
  deltas.sort((a, b) => a - b);
  const spread = deltas.length ? percentile(deltas, 0.9) - percentile(deltas, 0.1) : null;
  const matchRate = beats.length ? deltas.length / beats.length : null;
  // A beat offset is only worth believing when most beats found an onset and they agree.
  const trusted = matchRate !== null && matchRate >= 0.8 && spread !== null && spread <= 30;

  const frames = track.loud.slice().sort((a, b) => a[0] - b[0]);
  const loud = frames.map(([, x]) => x).filter((x) => x >= c.silence);
  loud.sort((a, b) => a - b);
  const sim = simulate(frames, c, state);

  const means = new Array(BANDS).fill(0);
  let n = 0;
  for (const [, bins] of track.bins) {
    if (bins.length < BANDS) continue;
    for (let b = 0; b < BANDS; b++) means[b] += bins[b];
    n++;
  }
  const bandMeans = n ? means.map((v) => v / n) : null;

  const stamps = frames.map(([t]) => t);
  const steps = stamps
    .slice(1)
    .map((t, i) => t - stamps[i])
    .filter((d) => d > 0);
  steps.sort((a, b) => a - b);
  const ahead = track.ahead.map(([, ms]) => ms).sort((a, b) => a - b);
  return {
    beats: beats.length,
    matched: deltas.length,
    matchRate: round(matchRate),
    offsetMs: deltas.length ? round(percentile(deltas, 0.5), 1) : null,
    spreadMs: round(spread, 1),
    trusted,
    loudP5: loud.length ? round(percentile(loud, 0.05)) : null,
    loudP95: loud.length ? round(percentile(loud, 0.95)) : null,
    quietShare: round(sim.quietShare),
    bandMeans: bandMeans && bandMeans.map((v) => round(v)),
    frameMs: steps.length ? round(percentile(steps, 0.5), 1) : null,
    frameP95Ms: steps.length ? round(percentile(steps, 0.95), 1) : null,
    aheadMs: ahead.length
      ? { p5: ahead[Math.floor(ahead.length * 0.05)], median: median(ahead) }
      : null,
    seconds: round(sim.seconds, 0),
  };
}

function deriveAll(recording, c) {
  const list = tracksOf(recording.events);
  const state = start(c);
  return list.map((track, i) =>
    derive(track, recording.onsets, c, i + 1 < list.length ? list[i + 1].start : Infinity, state)
  );
}

// The values the app should start with, from every track that carries them.
function propose(rows, c) {
  const real = rows.filter((r) => r.loudP5 !== null && r.seconds >= 30);
  const pool = (key) => median(real.map((r) => r[key]).filter((v) => v !== null));
  const trusted = rows.filter((r) => r.trusted);
  const bands = rows.filter((r) => r.bandMeans);
  const bandMean = bands.length
    ? Array.from({ length: BANDS }, (_, b) => median(bands.map((r) => r.bandMeans[b])))
    : null;
  return {
    loStart: pool("loudP5") === null ? null : round(pool("loudP5"), 2),
    hiStart: pool("loudP95") === null ? null : round(pool("loudP95"), 2),
    // The lead only ever ships with two independent tracks within 30 ms of each other.
    beatOffsetMs: trusted.length ? round(median(trusted.map((r) => r.offsetMs)), 1) : null,
    beatOffsetTracks: trusted.length,
    beatOffsetAgrees:
      trusted.length >= 2 &&
      Math.max(...trusted.map((r) => r.offsetMs)) - Math.min(...trusted.map((r) => r.offsetMs)) <=
        30,
    bandGains: bandMean
      ? bandMean.map((m, band) =>
          m === null || m < c.bandFloor
            ? 1
            : round(Math.min(c.gain[1], Math.max(c.gain[0], bandTarget(band, c) / m)), 2)
        )
      : null,
  };
}

const NOT_MEASURABLE = [
  "Look and feel (sizes, easing, how lively a mode reads): the design's call, not a measurement.",
  "TV output latency and the TV's audio delay: a slow-motion video of the TV, by a person.",
  "Whether a lateness is noticed: the 45 ms (late) and 20 ms (early) tolerances are assumptions.",
];

function report(recordings, c = currentConstants()) {
  const lines = [];
  const all = [];
  for (const rec of recordings) {
    const rows = deriveAll(rec, c);
    rows.forEach((r) => all.push(r));
    lines.push(`## ${rec.name}`);
    rows.forEach((r, i) =>
      lines.push(
        `track ${i + 1}: ${r.seconds} s, beats ${r.beats} (matched ${r.matched}, rate ${r.matchRate}), ` +
          `offset ${r.offsetMs} ms spread ${r.spreadMs} ms${r.trusted ? " TRUSTED" : " not trusted"}, ` +
          `loudness p5 ${r.loudP5} p95 ${r.loudP95}, quiet ${r.quietShare}, ` +
          `viz frame ${r.frameMs}/${r.frameP95Ms} ms, ahead ${r.aheadMs ? r.aheadMs.median : "-"} ms`
      )
    );
  }
  const p = propose(all, c);
  lines.push("## Proposed against current");
  lines.push(`LO_START ${c.loStart} -> ${p.loStart}`);
  lines.push(`HI_START ${c.hiStart} -> ${p.hiStart}`);
  const tolerance =
    p.beatOffsetMs === null
      ? "no trusted track"
      : p.beatOffsetMs <= LATE_OK_MS
        ? `inside the ${LATE_OK_MS} ms tolerance for a late beat: no lead needed`
        : `later than the ${LATE_OK_MS} ms tolerance: a lead of about ${Math.round(p.beatOffsetMs - LATE_OK_MS / 2)} ms (${p.beatOffsetAgrees ? "confirmed" : "unconfirmed"})`;
  lines.push(
    `beat offset ${p.beatOffsetMs} ms over ${p.beatOffsetTracks} trusted track(s), ` +
      `${p.beatOffsetAgrees ? "two tracks agree" : "not confirmed by two tracks"}; ${tolerance}`
  );
  if (p.bandGains) lines.push(`band gains ${p.bandGains.join(" ")}`);
  lines.push("## Not measurable here");
  NOT_MEASURABLE.forEach((l) => lines.push(`- ${l}`));
  return lines.join("\n");
}

// Reads a recording dir, or a features file written by --export.
function load(source) {
  if (!fs.existsSync(source)) {
    console.error(`calibrate: ${source} does not exist`);
    process.exit(2);
  }
  if (fs.statSync(source).isDirectory()) {
    const events = readJsonl(path.join(source, "events.jsonl"));
    const chunks = readJsonl(path.join(source, "chunks.jsonl"));
    const pcmFile = path.join(source, "pcm.raw");
    const pcm = fs.existsSync(pcmFile) ? fs.readFileSync(pcmFile) : Buffer.alloc(0);
    return { name: path.basename(source), events, onsets: onsets(pcm, chunks) };
  }
  const f = JSON.parse(fs.readFileSync(source, "utf8"));
  return { name: path.basename(source), events: f.events, onsets: f.onsets };
}

// The viz events and the onsets, without the audio.
function exportFeatures(dir) {
  const rec = load(dir);
  return { version: 1, events: rec.events.filter((e) => e.name === "viz"), onsets: rec.onsets };
}

if (require.main === module) {
  const args = process.argv.slice(2);
  if (args[0] === "--export") {
    if (args.length !== 3) {
      console.error(
        "usage: node scripts/viz/calibrate.js --export <recording-dir> <features.json>"
      );
      process.exit(2);
    }
    fs.writeFileSync(args[2], JSON.stringify(exportFeatures(args[1])));
  } else if (!args.length) {
    console.error("usage: node scripts/viz/calibrate.js <recording-dir | features.json>...");
    process.exit(2);
  } else {
    console.log(report(args.map(load)));
  }
}

module.exports = {
  start,
  currentConstants,
  bandTarget,
  simulate,
  derive,
  deriveAll,
  propose,
  report,
};
