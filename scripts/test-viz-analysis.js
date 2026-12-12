#!/usr/bin/env node
// Checks scripts/viz/analyze.js on a synthetic recording: beats 40 ms after the audio onsets, and
// two beats dated after the music has ended.
"use strict";
const assert = require("assert");
const { analyze, maxOf } = require("./viz/analyze.js");

const RATE = 48000;
const BPS = RATE * 4; // s16le stereo
const T0 = 1_000_000; // an arbitrary monotonic start, ms

// Eight clicks every 500 ms from 1 s, each a 20 ms burst; then silence until 6 s.
function pcm() {
  const seconds = 12;
  const buf = Buffer.alloc(seconds * BPS);
  for (let k = 0; k < 8; k++) {
    const start = Math.round((1 + k * 0.5) * RATE);
    for (let i = 0; i < RATE * 0.02; i++) {
      const v = Math.round(12000 * Math.sin((i / RATE) * 2 * Math.PI * 200));
      const at = (start + i) * 4;
      buf.writeInt16LE(v, at);
      buf.writeInt16LE(v, at + 2);
    }
  }
  // A second track: one click at 10 s.
  const second = 10 * RATE;
  for (let i = 0; i < RATE * 0.02; i++) {
    const v = Math.round(12000 * Math.sin((i / RATE) * 2 * Math.PI * 200));
    buf.writeInt16LE(v, (second + i) * 4);
    buf.writeInt16LE(v, (second + i) * 4 + 2);
  }
  return buf;
}

function recording() {
  const events = [];
  // The stream starts at T0; the server announces beats 40 ms after each click, and two more
  // after the music has ended (at 6.5 s and 7 s of audio time).
  events.push({ t: T0, name: "viz", data: { stream: { beat: true, loudness: true } } });
  const beats = [];
  for (let k = 0; k < 8; k++) beats.push(1000 + k * 500 + 40);
  beats.push(6500, 7000);
  events.push({
    t: T0,
    name: "viz",
    data: { beats: beats.map((ms) => ({ in_ms: ms, downbeat: false })) },
  });
  events.push({
    t: T0,
    name: "viz",
    data: {
      loudness: [
        { in_ms: 1000, level: 30000 },
        { in_ms: 4500, level: 30000 },
        { in_ms: 4600, level: 100 },
        { in_ms: 7000, level: 100 },
      ],
    },
  });
  events.push({ t: T0 + 7200, name: "viz", data: { stream: null } });
  // The second track starts at 9.5 s; its beat comes 40 ms after its click.
  events.push({ t: T0 + 9500, name: "viz", data: { stream: { beat: true } } });
  events.push({ t: T0 + 9500, name: "viz", data: { beats: [{ in_ms: 540, downbeat: true }] } });
  const chunks = [];
  for (let s = 1; s <= 12; s++) chunks.push({ t: T0 + s * 1000, bytes: s * BPS });
  return { events, chunks, pcm: pcm() };
}

const tracks = analyze(recording());
assert.strictEqual(tracks.length, 2);
const t = tracks[0];
assert.strictEqual(t.beats, 10);
assert.ok(Math.abs(t.medianMs - 40) <= 10, `median offset ${t.medianMs}`);
assert.ok(t.spreadMs <= 20, `spread ${t.spreadMs}`);
assert.strictEqual(t.afterLastOnset, 2, "beats after the last onset");
assert.strictEqual(t.afterQuiet, 2, "beats after the loudness fell");
assert.strictEqual(t.afterEnd, 0, "none after the end event");
assert.deepStrictEqual(t.types.sort(), ["beat", "loudness"]);
// The cross-correlation finds the same 40 ms; a track with fewer than 8 beats gets no estimate.
assert.ok(Math.abs(t.xcorrMs - 40) <= 5, `xcorr offset ${t.xcorrMs}`);
assert.strictEqual(tracks[1].xcorrMs, null, "one beat: no estimate");

// The second track's click does not hide the first track's trailing beats, and has its own offset.
assert.strictEqual(tracks[1].beats, 1);
assert.ok(Math.abs(tracks[1].medianMs - 40) <= 10, `second track ${tracks[1].medianMs}`);
assert.strictEqual(tracks[1].onsets, 1);

// A recording without beats is a row, not a crash.
const bare = recording();
bare.events = bare.events.filter((e) => !(e.data && e.data.beats));
const none = analyze(bare)[0];
assert.strictEqual(none.beats, 0);
assert.strictEqual(none.medianMs, null);
// A long recording has far more windows than a spread argument list can hold.
assert.strictEqual(
  maxOf(
    Array.from({ length: 400000 }, (_, i) => i % 1000),
    0
  ),
  999
);
assert.strictEqual(maxOf([], 7), 7);
console.log("viz analysis: ok");
