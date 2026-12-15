#!/usr/bin/env node
// Host harness: scores the daemon's own pulse estimate (daemon/src/tempo.rs) against Music
// Assistant's beats of the same track, where a second play has them. Per track it prints: how
// often the estimate is locked, the tempo within 3 % of the (folded) Music Assistant tempo and the
// phase error while locked (median, share within 50 ms, share more than 100 ms off: the false
// lock), the time to the first lock, the share locked after the first 16 s and the share of
// updates whose phase jitter is above 50 ms (the gate's own figure, `Infinity` counted). The last
// two columns tell a steady lag from a wandering phase: the information gain of the phase errors
// while locked (0 to log2(41) = 5.36 bit) and their signed median (Music Assistant's beat minus
// the estimate's next beat, so a positive one is an estimate that comes first). Where Music
// Assistant's beats are thinned to the folded tempo, these two score one of the thinned grids for
// the whole track, the one with the smallest median distance.
//   cd daemon && TAKT_DUMP_PULSE=1 TAKT_DUMP_PCM=<dir>/pcm.raw cargo test --locked --release \
//     dump_onsets -- --ignored --nocapture | grep ^PULSE | cut -d' ' -f2- > <pulse.txt>
//   node scripts/viz/pulse.js <recording-dir> <pulse.txt>
"use strict";
const fs = require("fs");
const path = require("path");
const { tracksOf, readJsonl, percentile } = require("./analyze");

const RATE = 48000;
const FRAME = 4;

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

const fold = (p) => {
  let q = p;
  while (q < 60 / 140) q *= 2;
  while (q > 60 / 70) q /= 2;
  return q;
};
const wrap = (d, p) => {
  const m = ((d % p) + p) % p;
  return m > p / 2 ? m - p : m;
};

// The information gain of beat errors given as fractions of the beat interval (-0.5 to 0.5), after
// the beat evaluation of `mir_eval`: log2(bins) minus the entropy of their histogram over equal
// bins, in bit. One steady error gives all of it, an even spread none; no errors, no number.
function informationGain(errors, bins = 41) {
  if (!errors.length) return null;
  const counts = new Array(bins).fill(0);
  for (const e of errors) counts[Math.min(bins - 1, Math.max(0, Math.floor((e + 0.5) * bins)))]++;
  let entropy = 0;
  for (const c of counts) if (c) entropy -= (c / errors.length) * Math.log2(c / errors.length);
  return Math.log2(bins) - entropy;
}

function run(dir, file) {
  const events = readJsonl(path.join(dir, "events.jsonl"));
  const chunks = readJsonl(path.join(dir, "chunks.jsonl"));
  const states = fs
    .readFileSync(file, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [centre, next, period, conf, locked, offbeat, gate] = l.split(" ");
      // The gate field of the PULSE line is `ratio,contrast,dominance,jitter_ms`.
      const jitter = gate ? Number(gate.split(",")[3]) : NaN;
      return {
        t: byteTime(chunks, Number(centre) * FRAME) / 1000,
        beat: byteTime(chunks, Number(next) * FRAME) / 1000,
        period: Number(period),
        confidence: Number(conf),
        locked: locked === "true",
        offbeat: offbeat === "true",
        jitter,
      };
    });
  const list = tracksOf(events);
  console.log(
    "track | ref BPM | updates | locked % | tempo within 3 % (locked) | phase median ms | within 50 ms % | false lock (>100 ms) % | first lock s | off-beat lock % | locked % after 16 s | jitter > 50 ms % | gain bit | signed median ms"
  );
  list.forEach((track, i) => {
    const until = i + 1 < list.length ? list[i + 1].start / 1000 : Infinity;
    const start = track.start / 1000;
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
    const inTrack = states.filter(
      (s) => s.t >= start && s.t < Math.min(until, beats[beats.length - 1])
    );
    if (!inTrack.length) return;
    const locked = inTrack.filter((s) => s.locked);
    const late = inTrack.filter((s) => s.t - start >= 16);
    let exact = 0;
    const errs = [];
    // per thinned grid: Music Assistant's beat minus the next beat, in ms and as a share of the period
    const signed = Array.from({ length: k }, () => []);
    for (const s of locked) {
      if (Math.abs(s.period / ref - 1) < 0.03) exact++;
      // the nearest MA beat of the thinned grid, best parity over the whole track
      let best = Infinity;
      for (let j = 0; j < k; j++) {
        let near = null;
        for (let m = j; m < beats.length; m += k) {
          if (near === null || Math.abs(beats[m] - s.beat) < Math.abs(near - s.beat))
            near = beats[m];
          if (beats[m] > s.beat + 2) break;
        }
        if (near !== null) {
          const d = wrap(near - s.beat, s.period);
          best = Math.min(best, Math.abs(d));
          signed[j].push({ ms: d * 1000, share: d / s.period });
        }
      }
      errs.push(best * 1000);
    }
    errs.sort((a, b) => a - b);
    const median = (list) =>
      percentile(
        list.sort((a, b) => a - b),
        0.5
      );
    const distance = (g) => (g.length ? median(g.map((e) => Math.abs(e.ms))) : Infinity);
    const grid = signed.reduce((a, b) => (distance(b) < distance(a) ? b : a));
    const gain = informationGain(grid.map((e) => e.share));
    const pct = (n, d) => (d ? Math.round((100 * n) / d) : "-");
    const first = locked.length ? (locked[0].t - start).toFixed(0) : "-";
    console.log(
      [
        i + 1,
        (60 / rawRef).toFixed(0),
        inTrack.length,
        pct(locked.length, inTrack.length),
        pct(exact, locked.length),
        errs.length ? percentile(errs, 0.5).toFixed(0) : "-",
        pct(errs.filter((e) => e <= 50).length, errs.length),
        pct(errs.filter((e) => e > 100).length, errs.length),
        first,
        pct(locked.filter((s) => s.offbeat).length, locked.length),
        pct(late.filter((s) => s.locked).length, late.length),
        pct(inTrack.filter((s) => s.jitter > 50).length, inTrack.length),
        gain === null ? "-" : gain.toFixed(2),
        grid.length ? String(Math.round(median(grid.map((e) => e.ms)))) : "-",
      ].join(" | ")
    );
  });
}

module.exports = { informationGain };

if (require.main === module) {
  if (process.argv.length < 4) {
    console.error("usage: node scripts/viz/pulse.js <recording-dir> <pulse.txt>");
    process.exit(2);
  }
  run(process.argv[2], process.argv[3]);
}
