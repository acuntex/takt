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
const song = require("./viz/song.js");
const { busyPlayer, fileName, freeName, hasBeats, parseArgs, playingTrack } = song;
const { ownPlayer, soundtrack, videoCodec, videoWindow } = song;
const { appSeconds, partOf } = song;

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
// scripts/viz/song.js: the decisions of scripts/viz/video.js.
assert.deepStrictEqual(parseArgs(["library://track/1"]), {
  uri: "library://track/1",
  fps: 60,
  out: null,
});
const asked = parseArgs(["--fps", "30", "x://y", "--out", "/srv/v.mp4"]);
assert.deepStrictEqual(asked, { uri: "x://y", fps: 30, out: "/srv/v.mp4" });
for (const bad of [
  [],
  ["x://y", "--fps", "0"],
  ["x://y", "--fps"],
  ["x://y", "--out", "/tmp/v.mp4"],
  ["x://y", "--out", path.join(os.tmpdir(), "v.mp4")],
  ["x://y", "--out", "/srv/v.mkv"],
  ["x://y", "z://w"],
  ["x://y", "--loud"],
])
  assert.throws(() => parseArgs(bad), Error, bad.join(" "));
assert.strictEqual(fileName("AC/DC", 'Who? "Me"'), "AC_DC - Who_ _Me_.mp4");

// A sound track: 100 ms chunks of audio whose every frame holds `value`, the player taking the
// first at `start` ms, `jitter` added in turns to the stamps.
function played(chunks, pcm, start, count, value, jitter = 0) {
  for (let i = 1; i <= count; i++) {
    const part = Buffer.alloc(19200);
    for (let at = 0; at < part.length; at += 2) part.writeInt16LE(value, at);
    pcm.push(part);
    const bytes = pcm.length * 19200;
    chunks.push({ t: start + i * 100 + (i % 2 ? jitter : -jitter), bytes });
  }
}
const chunked = [];
const parts = [];
played(chunked, parts, 5000, 10, 1000, 5); // one second from 5 s
played(chunked, parts, 8000, 10, 2000, 5); // and another after two seconds of nothing
const audio = Buffer.concat(parts);
// The value at `ms` of a sound track that starts at `from`.
const at = (track, from, ms) => track.readInt16LE(Math.round((ms - from) * 48) * 4);
const track = soundtrack(audio, chunked, 4000, 10000, 50);
assert.strictEqual(track.length, 6000 * 192);
for (const [ms, value] of [
  [5040, 0],
  [5057, 1000],
  [6043, 1000],
  [6057, 0],
  [8043, 0],
  [8057, 2000],
  [9043, 2000],
  [9057, 0],
])
  assert.strictEqual(at(track, 4000, ms), value, `${ms} ms`);
// No click inside a run, whatever the stamps' jitter.
for (let ms = 5060; ms < 6040; ms++) assert.strictEqual(at(track, 4000, ms), 1000, `${ms} ms`);
// What is heard before the video starts is cut.
assert.strictEqual(at(soundtrack(audio, chunked, 8500, 9000, 0), 8500, 8500), 2000);

const status = (t, state) => ({ t, name: "status", data: { state } });
// The video starts with the sound (the status is only sampled once a second) and ends with it.
const early = videoWindow([status(4000, "idle"), status(5600, "playing")], chunked, 0);
assert.ok(Math.abs(early.fromMs - 5000) <= 5 && Math.abs(early.toMs - 9000) <= 5);
// Never before the recording's first line.
assert.strictEqual(videoWindow([status(5600, "playing")], chunked, 0).fromMs, 5600);
assert.throws(() => videoWindow([status(1, "idle")], chunked, 0), /playing/);
assert.throws(() => videoWindow([status(1, "playing")], [], 0), /audio/);

// The next title ends the video, whatever the player still takes of it.
const titled = (t, title) => ({ t, name: "status", data: { state: "playing", title } });
assert.strictEqual(videoWindow([titled(4500, "a"), titled(8500, "b")], chunked, 0).toMs, 8500);

// A status without a title yet is no other title.
const untitled = [titled(3900, null), titled(4900, "a"), titled(5500, "a")];
assert.ok(Math.abs(videoWindow(untitled, chunked, 0).toMs - 9000) <= 5);
assert.strictEqual(playingTrack(untitled).title, "a");
assert.strictEqual(playingTrack([status(1, "idle")]), null);

// A video that is already there keeps its name.
assert.strictEqual(
  freeName("/srv/a.mp4", () => false),
  "/srv/a.mp4"
);
const there = new Set(["/srv/a.mp4", "/srv/a (2).mp4"]);
assert.strictEqual(
  freeName("/srv/a.mp4", (f) => there.has(f)),
  "/srv/a (3).mp4"
);

const viz = (data) => ({ t: 1, name: "viz", data });
assert.strictEqual(hasBeats([viz({ stream: { beat: false }, beats: [] })]), false);
assert.strictEqual(hasBeats([viz({ beats: [{ in_ms: 1 }] })]), true);

// The graphics card encodes where it can, the CPU where it cannot.
assert.ok(videoCodec(true).includes("h264_nvenc"));
assert.ok(videoCodec(false).includes("libx264"));
// Small files: a song is about 100 MB (CRF 26) or 200 MB (NVENC cq 30) at 1080p60, not 750.
assert.ok(videoCodec(false).join(" ").includes("-crf 26"));
assert.ok(videoCodec(true).join(" ").includes("-cq 30"));

// Rounded down: the app refuses an end past the recording's last line.
assert.strictEqual(appSeconds(200123.6), "200.123");
assert.strictEqual(appSeconds(0), "0.000");
// The colours of HD video, said so in the file.
for (const nvenc of [true, false]) {
  const args = videoCodec(nvenc).join(" ");
  assert.ok(args.includes("out_color_matrix=bt709") && args.includes("color_trc=bt709"), args);
}
assert.strictEqual(partOf("/srv/a (2).mp4"), "/srv/a (2).part.mp4");

// Only another player that is playing stands in the way.
const players = [
  { player_id: "own", name: "Takt video", state: "playing" },
  { player_id: "tv", name: "Living room", state: "idle" },
];
assert.strictEqual(busyPlayer(players, "own"), null);
players[1].state = "playing";
assert.strictEqual(busyPlayer(players, "own"), "Living room");
players[1] = { player_id: "tv", name: "Living room", playback_state: "playing" };
assert.strictEqual(busyPlayer(players, "own"), "Living room");

// Our player is the one with our key, whatever Music Assistant names or numbers it.
const known = (player_id, uuid) => ({
  player_id,
  name: "Takt video",
  device_info: { identifiers: { uuid } },
});
assert.strictEqual(ownPlayer([known("pl1", "old"), known("pl2", "key")], "key").player_id, "pl2");
assert.strictEqual(ownPlayer([known("pl1", "old"), { player_id: "tv" }], "key"), null);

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
