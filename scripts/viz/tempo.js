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
const SIGMA = Number(process.env.TEMPO_SIGMA || 0.5); // the tempo prior's width, octaves
const DEC = Number(process.env.TEMPO_DEC || 1); // hops averaged into one envelope value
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
    const prior = Math.exp(-0.5 * (Math.log2((lag * RES) / 0.5) / SIGMA) ** 2);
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

// The period folded into 70..140 BPM: the swing goes one side per folded beat.
function fold(p) {
  let q = p;
  while (q < 60 / 140) q *= 2;
  while (q > 60 / 70) q /= 2;
  return q;
}

// The offset (a time of a beat, modulo the period) at which the weighted onsets cluster.
function phaseOf(inWin, period) {
  let c = 0;
  let s = 0;
  let w = 0;
  for (const o of inWin) {
    const a = (2 * Math.PI * (o.t % period)) / period;
    c += o.s * Math.cos(a);
    s += o.s * Math.sin(a);
    w += o.s;
  }
  if (w === 0) return null;
  return ((((Math.atan2(s, c) / (2 * Math.PI)) * period) % period) + period) % period;
}

const wrap = (d, p) => {
  const m = ((d % p) + p) % p;
  return m > p / 2 ? m - p : m;
};

// The estimator state at every step of a track, for one variant:
//   phaseFrom: "all" or "low" onsets decide the phase; phaseWin: seconds of onsets for the phase;
//   relock: with a long window, fall back to the short phase when it has disagreed for 1 s.
function series(onsets, from, to, v) {
  const out = [];
  const lows = onsets.filter((o) => o.band === "low");
  let off = 0;
  let disagree = 0;
  let long = null;
  for (let t = from + WINDOW_S; t < to; t += STEP_S) {
    const e = estimate(onsets, t);
    if (!e) continue;
    const period = e.period;
    const pool = v.phaseFrom === "low" ? lows : onsets;
    const short = phaseOf(
      pool.filter((o) => o.t > t - WINDOW_S && o.t <= t),
      period
    );
    const longer = phaseOf(
      pool.filter((o) => o.t > t - v.phaseWin && o.t <= t),
      period
    );
    let phase = longer === null ? short : longer;
    if (v.relock && short !== null && longer !== null) {
      if (Math.abs(wrap(short - longer, period)) > period / 4) disagree += STEP_S;
      else disagree = 0;
      if (disagree >= 1.0) long = short;
      else if (disagree === 0) long = null;
      if (long !== null) phase = long;
    }
    if (phase === null) continue;
    off = phase;
    out.push({
      t,
      period: fold(period),
      offset: off % fold(period),
      raw: period,
      conf: e.confidence,
    });
  }
  return out;
}

const std = (a) => {
  const m = a.reduce((x, y) => x + y, 0) / a.length;
  return Math.sqrt(a.reduce((x, y) => x + (y - m) ** 2, 0) / a.length);
};

function score(states, beats, ref, lowOnsets, start) {
  if (!states.length) return null;
  const at = (t) => {
    let best = null;
    for (const s of states) {
      if (s.t <= t) best = s;
      else break;
    }
    return best;
  };
  const errs = [];
  const when = [];
  let exact = 0;
  for (const b of beats) {
    const s = at(b - 0.05);
    if (!s) continue;
    if (Math.abs(s.period / ref - 1) < 0.03) exact++;
    errs.push(wrap(b - s.offset, s.period) * 1000);
    when.push(b);
  }
  if (!errs.length) return null;
  const abs = errs.map(Math.abs).sort((a, b) => a - b);
  const signed = errs.slice().sort((a, b) => a - b);
  // The first beat from which four in a row are within 80 ms.
  let lock = null;
  for (let k = 0; k + 3 < errs.length && lock === null; k++) {
    if ([0, 1, 2, 3].every((d) => Math.abs(errs[k + d]) <= 80)) lock = when[k] - start;
  }
  // The jitter: the standard deviation of the signed error inside 10 s windows, averaged.
  const stds = [];
  for (let k = 0; k < errs.length; k++) {
    const w = errs.filter((_, m) => when[m] >= when[k] && when[m] < when[k] + 10);
    if (w.length >= 8 && k % 4 === 0) stds.push(std(w));
  }
  // How often the swing's extreme (a predicted beat) is within 80 ms of a low-band onset.
  let hit = 0;
  let grid = 0;
  for (const s of states) {
    const g = s.t + ((((s.offset - s.t) % s.period) + s.period) % s.period);
    grid++;
    if (lowOnsets.some((o) => Math.abs(o.t - g) <= 0.08)) hit++;
  }
  const pct = (n, d) => (d ? Math.round((100 * n) / d) : null);
  return {
    exact: pct(exact, errs.length),
    median: Math.round(percentile(abs, 0.5)),
    bias: Math.round(percentile(signed, 0.5)),
    w50: pct(abs.filter((e) => e <= 50).length, abs.length),
    w100: pct(abs.filter((e) => e <= 100).length, abs.length),
    lock: lock === null ? "-" : lock.toFixed(0),
    jitter: stds.length ? Math.round(stds.reduce((x, y) => x + y, 0) / stds.length) : "-",
    hit: pct(hit, grid),
  };
}

// The onset-strength curve of a track: the half-wave-rectified flux of the chosen bands, minus
// its own moving average over 0.5 s, one value per hop (10.7 ms).
function envelope(flux, bands, from, to) {
  const HOP_S = 512 / RATE;
  const pts = flux.filter((f) => f.t >= from && f.t < to);
  const raw = pts.map((f) => bands.reduce((a, b) => a + f[b], 0));
  const half = Math.round(0.25 / HOP_S);
  const out = [];
  let sum = 0;
  const q = [];
  for (let k = 0; k < raw.length; k++) {
    q.push(raw[k]);
    sum += raw[k];
    if (q.length > 2 * half + 1) sum -= q.shift();
    out.push({ t: pts[k].t, s: Math.max(0, raw[k] - sum / q.length) });
  }
  if (DEC <= 1) return out;
  const dec = [];
  for (let k = 0; k + DEC <= out.length; k += DEC) {
    const grp = out.slice(k, k + DEC);
    dec.push({ t: grp[DEC - 1].t, s: grp.reduce((x, e) => x + e.s, 0) / DEC });
  }
  return dec;
}

// Like series(), on a continuous envelope instead of peak-picked onsets.
function fluxSeries(env, from, to, v) {
  const out = [];
  const HOP_S = (DEC * 512) / RATE;
  const lagLo = Math.round(MIN_LAG / HOP_S);
  const lagHi = Math.round(MAX_LAG / HOP_S);
  let lo = 0;
  for (let t = from + WINDOW_S; t < to; t += STEP_S) {
    while (env[lo] && env[lo].t < t - v.win) lo++;
    let hi = lo;
    while (env[hi] && env[hi].t <= t) hi++;
    const w = env.slice(lo, hi);
    if (w.length < 400 / DEC) continue;
    const x = Float64Array.from(w, (e) => e.s);
    const n = x.length;
    const acf = new Float64Array(2 * lagHi + 1);
    for (let lag = lagLo; lag < acf.length && lag < n; lag++) {
      let acc = 0;
      for (let i = 0; i + lag < n; i++) acc += x[i] * x[i + lag];
      acf[lag] = acc / (n - lag);
    }
    let best = null;
    for (let lag = lagLo; lag <= lagHi; lag++) {
      const prior = Math.exp(-0.5 * (Math.log2((lag * HOP_S) / 0.5) / SIGMA) ** 2);
      const acc = (acf[lag] + 0.5 * acf[2 * lag]) * prior;
      if (best === null || acc > best.acc) best = { lag, acc };
    }
    if (!best || best.acc <= 0) continue;
    const period = fold(best.lag * HOP_S);
    const offset = phaseOf(w, period);
    if (offset === null) continue;
    out.push({ t, period, offset: offset % period });
  }
  return out;
}

// MA beats thinned to the folded period: when the swing goes one side per folded beat, only every
// k-th beat is a swing extreme; the parity that scores best is kept.
function bestThinned(beats, k, scoreOf) {
  if (k <= 1) return scoreOf(beats);
  let best = null;
  for (let j = 0; j < k; j++) {
    const r = scoreOf(beats.filter((_, m) => m % k === j));
    if (r && (best === null || r.median < best.median)) best = r;
  }
  return best;
}

// The stability gate, causal: the swing is ON at a step when the tracker's own period moved less
// than 3 % and its own phase less than `maxMs` (standard deviation) over the last 10 s. Returns
// the share of steps that are ON and, of those, the share whose phase is more than 60 ms off the
// nearest Music Assistant beat (the false-on rate: what the user would see wrong).
function gate(states, beats, k, maxMs) {
  let on = 0;
  let falseOn = 0;
  let total = 0;
  for (let i = 0; i < states.length; i++) {
    const s = states[i];
    total++;
    const recent = states.filter((x) => x.t > s.t - 10 && x.t <= s.t);
    if (recent.length < 30) continue;
    const ps = recent.map((x) => x.period);
    const stable = Math.max(...ps) / Math.min(...ps) < 1.03;
    const drift = recent.map((x) => wrap(x.offset - s.offset, s.period) * 1000);
    const jit = std(drift);
    if (!stable || jit > maxMs) continue;
    on++;
    let nearest = beats[0];
    for (const b of beats) if (Math.abs(b - s.t) < Math.abs(nearest - s.t)) nearest = b;
    const err = Math.abs(wrap(nearest - s.offset, s.period)) * 1000;
    // a beat of a thinned grid may sit half a folded period off; count every k-th parity
    let best = err;
    for (let j = 1; j < k; j++) {
      const e2 = Math.abs(wrap(nearest + j * (s.period / k) - s.offset, s.period)) * 1000;
      if (e2 < best) best = e2;
    }
    if (best > 60) falseOn++;
  }
  return {
    on: total ? Math.round((100 * on) / total) : 0,
    falseOn: on ? Math.round((100 * falseOn) / on) : 0,
  };
}

function load(file, chunks) {
  return fs
    .readFileSync(file, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [sample, strength, band] = l.split(" ");
      return { t: byteTime(chunks, Number(sample) * FRAME) / 1000, s: Number(strength), band };
    });
}

const VARIANTS = [
  ["base (all, 8 s)", "capped", { phaseFrom: "all", phaseWin: 8 }],
  ["a: low band, 8 s", "capped", { phaseFrom: "low", phaseWin: 8 }],
  ["b: all, 24 s + relock", "capped", { phaseFrom: "all", phaseWin: 24, relock: true }],
  ["c: low, 24 s + relock", "capped", { phaseFrom: "low", phaseWin: 24, relock: true }],
  ["u: uncapped, base", "uncapped", { phaseFrom: "all", phaseWin: 8 }],
  ["u: uncapped, low 8 s", "uncapped", { phaseFrom: "low", phaseWin: 8 }],
  ["u: uncapped, c", "uncapped", { phaseFrom: "low", phaseWin: 24, relock: true }],
];

function loadFlux(file, chunks) {
  return fs
    .readFileSync(file, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [sample, low, mid, high] = l.split(" ").map(Number);
      return { t: byteTime(chunks, sample * FRAME) / 1000, low, mid, high };
    });
}

function run(dir, capped, uncapped, fluxFile) {
  const events = readJsonl(path.join(dir, "events.jsonl"));
  const chunks = readJsonl(path.join(dir, "chunks.jsonl"));
  const sets = { capped: load(capped, chunks), uncapped: load(uncapped, chunks) };
  const flux = fluxFile ? loadFlux(fluxFile, chunks) : null;
  const list = tracksOf(events);
  console.log(
    "track | variant | tempo exact % | phase median ms | bias ms | within 50 % | within 100 % | lock s | jitter ms | extreme on a low hit %"
  );
  list.forEach((track, i) => {
    const until = i + 1 < list.length ? list[i + 1].start : Infinity;
    const beats = track.beats.map((b) => b / 1000).sort((a, b) => a - b);
    if (beats.length < 16) return;
    const gaps = beats
      .slice(1)
      .map((b, k) => b - beats[k])
      .filter((g) => g > 0.2 && g < 2);
    gaps.sort((a, b) => a - b);
    const rawRef = percentile(gaps, 0.5);
    const ref = fold(rawRef);
    const k = Math.max(1, Math.round(ref / rawRef));
    const start = track.start / 1000;
    for (const [name, which, v] of VARIANTS) {
      const inTrack = sets[which].filter((o) => o.t >= start && o.t < until / 1000);
      const lows = inTrack.filter((o) => o.band === "low");
      const r = score(
        series(inTrack, start, Math.min(until / 1000, beats[beats.length - 1]), v),
        beats,
        ref,
        sets.uncapped.filter((o) => o.band === "low" && o.t >= start && o.t < until / 1000),
        start
      );
      if (!r) continue;
      console.log(
        [i + 1, name, r.exact, r.median, r.bias, r.w50, r.w100, r.lock, r.jitter, r.hit].join(" | ")
      );
    }
    if (flux) {
      const lowHits = sets.uncapped.filter(
        (o) => o.band === "low" && o.t >= start && o.t < until / 1000
      );
      const end = Math.min(until / 1000, beats[beats.length - 1]);
      for (const [name, bands, win] of [
        ["f: flux low, 8 s", ["low"], 8],
        ["f: flux low+mid, 8 s", ["low", "mid"], 8],
        ["f: flux low+mid, 16 s", ["low", "mid"], 16],
        ["f: flux all, 16 s", ["low", "mid", "high"], 16],
      ]) {
        const env = envelope(flux, bands, start, until / 1000);
        const states = fluxSeries(env, start, end, { win });
        const r = bestThinned(beats, k, (b) => score(states, b, ref, lowHits, start));
        if (!r) continue;
        const g25 = gate(states, beats, k, 25);
        const g40 = gate(states, beats, k, 40);
        console.log(
          [
            i + 1,
            name,
            r.exact,
            r.median,
            r.bias,
            r.w50,
            r.w100,
            r.lock,
            r.jitter,
            r.hit,
            `gate25 on ${g25.on} % false ${g25.falseOn} %`,
            `gate40 on ${g40.on} % false ${g40.falseOn} %`,
          ].join(" | ")
        );
      }
    }
  });
}

if (require.main === module) {
  if (process.argv.length < 5) {
    console.error(
      "usage: node scripts/viz/tempo.js <recording-dir> <onsets.txt> <uncapped-onsets.txt>"
    );
    process.exit(2);
  }
  run(process.argv[2], process.argv[3], process.argv[4], process.argv[5]);
}
module.exports = { estimate, fold, envelope, fluxSeries, score, loadFlux, byteTime, load };
