#!/usr/bin/env node
// Checks scripts/viz/analyze.js on a synthetic recording: beats 40 ms after the audio onsets, and
// two beats dated after the music has ended.
"use strict";
const assert = require("assert");
const { spawn } = require("child_process");
const fs = require("fs");
const http = require("http");
const os = require("os");
const path = require("path");
const sleep = require("timers/promises").setTimeout;
const { analyze, maxOf } = require("./viz/analyze.js");
const { informationGain } = require("./viz/pulse.js");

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

// The information gain of beat errors (fractions of the beat interval) in scripts/viz/pulse.js:
// a steady error holds all of log2(41) bit wherever it sits, an even spread next to none.
const MAX = Math.log2(41);
for (const v of [0, 0.1, -0.3, 0.5, -0.5])
  assert.ok(Math.abs(informationGain(Array(1000).fill(v)) - MAX) < 1e-9, `steady ${v}`);
const even = Array.from({ length: 1000 }, (_, i) => -0.5 + i / 1000);
assert.ok(informationGain(even) < 0.1, `even ${informationGain(even)}`);
// Two places hold one bit less than one; the ends of the interval are counted, in the end bins.
assert.ok(Math.abs(informationGain([0, 0, 0.25, 0.25]) - (MAX - 1)) < 1e-9);
assert.ok(Math.abs(informationGain([0.5, 0.5, -0.5, -0.5]) - (MAX - 1)) < 1e-9);
assert.strictEqual(informationGain([]), null);
// record.js saves the cover of each artwork revision beside the events, named by its format.
async function recorder() {
  const jpeg = Buffer.from([0xff, 0xd8, 0xff, 0xe0, 1, 2, 3]);
  const asked = [];
  const status = (revision) =>
    `event: status\ndata: {"state":"playing","artwork_revision":${revision}}\n\n`;
  const server = http.createServer((req, res) => {
    if (req.url === "/events") {
      res.writeHead(200, { "content-type": "text/event-stream" });
      res.write(status(3) + status(3));
      return;
    }
    asked.push(req.url);
    res.writeHead(200, { etag: '"3"' });
    res.end(jpeg);
  });
  await new Promise((done) => server.listen(0, "127.0.0.1", done));
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "takt-record-"));
  const child = spawn(process.execPath, [path.join(__dirname, "viz/record.js"), dir], {
    env: { ...process.env, TAKT_DAEMON: `127.0.0.1:${server.address().port}` },
    stdio: "inherit",
  });
  const cover = path.join(dir, "cover-3.jpg");
  for (let i = 0; i < 100 && !fs.existsSync(cover); i++) await sleep(50);
  child.kill("SIGINT");
  const code = await new Promise((done) => child.on("exit", done));
  server.closeAllConnections();
  server.close();
  assert.strictEqual(code, 0, "a stopped recording ends well");
  assert.deepStrictEqual(fs.readFileSync(cover), jpeg);
  assert.deepStrictEqual(asked, ["/api/artwork"], "once a revision");
  const lines = fs.readFileSync(path.join(dir, "events.jsonl"), "utf8").trim().split("\n");
  assert.strictEqual(lines.length, 2);
  fs.rmSync(dir, { recursive: true });
}

recorder().then(
  () => console.log("viz analysis: ok"),
  (error) => {
    console.error(error);
    process.exit(1);
  }
);
