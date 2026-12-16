#!/usr/bin/env node
// Writes the made-up recording the app's session stills play (docs/viz-harness.md, "A picture of a
// moment"): `node scripts/viz/session.js <dir>` writes events.jsonl, cover-1.png and cover-2.png in
// the format of scripts/viz/record.js. Two invented tracks of 14 s each; no clock and no random
// number, so the same files come out every time.
"use strict";
const fs = require("fs");
const path = require("path");
const { artwork } = require("./cover");

const dir = process.argv[2];
if (!dir) {
  console.error("usage: node scripts/viz/session.js <dir>");
  process.exit(2);
}

const CHANGE = 14000; // the second track starts here (ms)
const END = 28000;
// Loudness and f_peak every 33 ms, the spectrum every other frame: at 33 ms it alone would take
// the recording past 150 KB.
const FRAME = 33;
const AHEAD = 1500; // frames are sent this far ahead of when they are heard
const BATCH = 250; // one viz event every 250 ms carries the frames of the next 250 ms
const COVER = 320;

const TRACKS = [
  {
    title: "Neon Harbour",
    artist: "Mara Vell",
    album: "Harbour Lights",
    duration_ms: 227000,
    progress_ms: 61000,
    revision: 1,
    color: {
      background_dark: [58, 16, 48],
      background_light: [245, 232, 236],
      primary: [194, 54, 122],
      accent: [255, 122, 89],
      on_dark: [255, 240, 230],
      on_light: [30, 12, 24],
    },
    art: [
      [194, 54, 122],
      [255, 160, 90],
    ],
    period: 60000 / 112,
    first: 400,
  },
  {
    title: "Salt and Static",
    artist: "Okonkwo & The Tides",
    album: "Low Tide Radio",
    duration_ms: 198000,
    progress_ms: 0,
    revision: 2,
    color: {
      background_dark: [10, 40, 52],
      primary: [40, 150, 170],
      accent: [120, 220, 200],
      on_dark: [230, 250, 245],
    },
    art: [
      [30, 120, 150],
      [140, 230, 200],
    ],
    period: 600,
    first: CHANGE + 200,
  },
];

const trackAt = (ms) => (ms < CHANGE ? TRACKS[0] : TRACKS[1]);
const begins = (track) => (track === TRACKS[0] ? 0 : CHANGE);

// The beats of `track` heard in [from, to): ms and whether each is a downbeat (every fourth).
function beats(track, from, to) {
  const out = [];
  const end = track === TRACKS[0] ? CHANGE : END;
  for (let k = 0; ; k++) {
    const at = Math.round(track.first + k * track.period);
    if (at >= Math.min(to, end)) break;
    if (at >= from) out.push({ at, downbeat: k % 4 === 0 });
  }
  return out;
}

// The last beat of `track` at or before `ms`, and the next one after it.
function around(track, ms) {
  const k = Math.floor((ms - track.first) / track.period);
  return [track.first + k * track.period, track.first + (k + 1) * track.period];
}

// The loudness (0 to 1) heard at `ms`: a slow wave with a swell on every beat.
function level(ms) {
  const track = trackAt(ms);
  const [last] = around(track, ms);
  const swell = ms >= track.first ? 0.22 * Math.exp(-(ms - last) / 140) : 0;
  return 0.5 + 0.08 * Math.sin(ms / 1700) + swell;
}

// A 16-band spectrum: falling from the bass, the bass bands swelling with the beat.
function bins(ms) {
  const l = level(ms);
  const out = [];
  for (let b = 0; b < 16; b++) {
    const shape = 0.44 - (0.27 * b) / 15;
    const bass = b < 4 ? 0.25 * (l - 0.5) : 0;
    out.push(Math.round(Math.min(1, shape * (0.6 + l) + bass) * 65535));
  }
  return out;
}

const lines = [];
const emit = (t, name, data) => lines.push(JSON.stringify({ t, name, data }));

function status(t) {
  const track = trackAt(t);
  emit(t, "status", {
    state: "playing",
    title: track.title,
    artist: track.artist,
    album: track.album,
    artwork_revision: track.revision,
    color: track.color,
    progress_ms: track.progress_ms + t - begins(track),
    duration_ms: track.duration_ms,
    playback_speed: 1000,
    metadata_revision: track.revision,
    server: "192.0.2.10:8927",
    player_name: "Living Room",
  });
}

// The viz event sent at `t`: the frames heard in [from, to), `extra` merged in first.
function batch(t, from, to, extra) {
  const track = trackAt(t);
  const data = { ...extra };
  const own = beats(track, from, to);
  if (track === TRACKS[1]) {
    data.beats = own.map((b) => ({ in_ms: b.at - t, downbeat: b.downbeat }));
  }
  data.onsets = own.map((b) => ({ in_ms: b.at - t, strength: 0.8, band: "low" }));
  const loudness = [];
  const f_peak = [];
  const spectrum = [];
  for (let at = Math.ceil(from / FRAME) * FRAME; at < to; at += FRAME) {
    const in_ms = at - t;
    loudness.push({ in_ms, level: Math.round(level(at) * 65535) });
    f_peak.push({ in_ms, hz: Math.round(140 + 60 * Math.sin(at / 2300)), amp: 21000 });
    if ((at / FRAME) % 2 === 0) spectrum.push({ in_ms, bins: bins(at) });
  }
  Object.assign(data, { loudness, f_peak, spectrum });
  // The daemon's own pulse: loose for the first six seconds, locked from then on.
  const locked = t >= 6000;
  const [, next] = around(track, t);
  data.pulse = {
    period_ms: track === TRACKS[0] ? (locked ? 536 : 548) : 600,
    phase_in_ms: Math.round(next - t),
    confidence: locked ? 0.85 : 0.3,
    locked,
  };
  emit(t, "viz", data);
}

const layout = (beat) => ({
  beat,
  downbeats: beat,
  loudness: true,
  f_peak: true,
  peak: false,
  spectrum: 16,
});

for (let t = 0; t <= END; t += BATCH) {
  if (t === CHANGE) {
    // The server's track change: what the first track announced is void.
    emit(t, "viz", { clear: "all" });
  }
  if (t % 1000 === 0) status(t);
  if (t === END) break;
  // The first event of a track covers it from its start.
  const from = t === 0 || t === CHANGE ? t : t + AHEAD;
  const extra = t === 0 || t === CHANGE ? { stream: layout(t === CHANGE) } : {};
  const to = Math.min(t + AHEAD + BATCH, END);
  batch(t, from, to, extra);
}

fs.mkdirSync(dir, { recursive: true });
fs.writeFileSync(path.join(dir, "events.jsonl"), lines.join("\n") + "\n");
for (const track of TRACKS) {
  fs.writeFileSync(path.join(dir, `cover-${track.revision}.png`), artwork(track.art, COVER));
}
