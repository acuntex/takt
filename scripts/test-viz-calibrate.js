#!/usr/bin/env node
// Checks scripts/viz/calibrate.js on synthetic runs: a click track whose beats come 25 ms late, a
// steady loud stream, a quiet stretch, and band means that sit on the app's targets.
"use strict";
const assert = require("assert");
const {
  currentConstants,
  bandTarget,
  derive,
  deriveAll,
  propose,
  report,
} = require("./viz/calibrate.js");
const { tracksOf } = require("./viz/analyze.js");

const T0 = 1_000_000;
const c = currentConstants();

// The constants come from app/src/calib.rs, not from a copy.
assert.strictEqual(c.loStart, 0.46);
assert.strictEqual(c.hiStart, 0.8);
assert.strictEqual(c.quietEnter, 1);
assert.deepStrictEqual(c.gain, [0.6, 1.6]);
assert.ok(
  Math.abs(bandTarget(6) - 0.33) < 1e-9 &&
    bandTarget(12) === 0.22 &&
    bandTarget(15) === 0.17 &&
    bandTarget(0) === 0.44
);

// 120 s of a click every 500 ms; the server dates each beat `late` ms after the click.
function clickRun({ late, seconds = 120, level = 0.6 }) {
  const events = [{ t: T0, name: "viz", data: { stream: { beat: true } } }];
  const hits = [];
  for (let s = 0; s < seconds; s += 3) {
    const beats = [];
    const loudness = [];
    const spectrum = [];
    for (let k = 0; k < 6; k++)
      beats.push({ in_ms: 3000 + (s * 1000 + k * 500 - s * 1000) + late, downbeat: false });
    // Frames every 30 ms covering this 3 s batch, dated 3 s ahead of its arrival.
    for (let ms = 0; ms < 3000; ms += 30) {
      loudness.push({ in_ms: 3000 + ms, level: Math.round(level * 65535) });
      spectrum.push({
        in_ms: 3000 + ms,
        bins: Array.from({ length: 16 }, (_, b) => Math.round(bandTarget(b) * 65535)),
      });
    }
    events.push({ t: T0 + s * 1000, name: "viz", data: { beats, loudness, spectrum } });
  }
  for (let ms = 3000; ms < (seconds + 3) * 1000; ms += 500) hits.push(T0 + ms);
  return { name: "click", events, onsets: hits };
}

const rec = clickRun({ late: 25 });
const [track] = tracksOf(rec.events);
const row = derive(track, rec.onsets, c);
assert.strictEqual(row.offsetMs, 25);
assert.ok(row.matchRate >= 0.95, `match rate ${row.matchRate}`);
assert.ok(row.spreadMs <= 1 && row.trusted, "a click track is trusted");
assert.strictEqual(row.loudP5, 0.6);
assert.ok(row.quietShare < 0.01, `quiet ${row.quietShare}`);
assert.strictEqual(row.frameMs, 30);
assert.ok(
  row.aheadMs.median > 4000 && row.aheadMs.median < 5000,
  "frames are dated 3 to 6 s ahead"
);
assert.deepStrictEqual(row.bandMeans.slice(0, 3), [0.44, 0.44, 0.44]);

// A track at 0.2 sits far below the start range (0.375 is the quiet limit): it is quiet only while
// the range catches up (about ten seconds), and the report says so.
const low = derive(tracksOf(clickRun({ late: 25, level: 0.2 }).events)[0], rec.onsets, c);
assert.ok(low.quietShare > 0.03 && low.quietShare < 0.15, `quiet ${low.quietShare}`);

// Beats scattered over a rhythm that is not the audio's are not trusted.
const bad = clickRun({ late: 25 });
bad.onsets = bad.onsets.map((t, i) => t + (i % 2 ? 190 : -40));
const badRow = derive(tracksOf(bad.events)[0], bad.onsets, c);
assert.ok(!badRow.trusted, "scattered offsets are not trusted");

// The proposal: two trusted tracks within 30 ms allow a lead; one does not.
const other = derive(tracksOf(clickRun({ late: 40 }).events)[0], clickRun({ late: 40 }).onsets, c);
const two = propose([row, other], c);
assert.ok(two.beatOffsetAgrees && two.beatOffsetTracks === 2);
assert.ok(!propose([row], c).beatOffsetAgrees, "one track is not enough");
assert.deepStrictEqual(two.bandGains, new Array(16).fill(1), "means on the target: gain 1");

// The range is learnt once per recording: a second quiet track starts from the learnt range, not
// from the start range, so it is not quiet again.
const two2 = { name: "two", events: [], onsets: [] };
const a = clickRun({ late: 25, level: 0.2 });
const b = clickRun({ late: 25, level: 0.2 });
const shift = 200_000;
two2.events = a.events.concat(b.events.map((e) => ({ ...e, t: e.t + shift })));
const [first, second] = deriveAll(two2, c);
assert.ok(first.quietShare > 0.03, `cold start ${first.quietShare}`);
assert.ok(second.quietShare < first.quietShare / 4, `learnt range ${second.quietShare}`);

const text = report([rec], c);
assert.ok(/LO_START 0.46 -> 0.6/.test(text), text);
assert.ok(/inside the 45 ms tolerance/.test(text), "a 25 ms late beat needs no lead");
assert.ok(/Not measurable here/.test(text) && /slow-motion/.test(text));
console.log("viz calibrate: ok");
