#!/usr/bin/env node
// A stand-in for the daemon's /events and /api/artwork, to look at the native screen without Music
// Assistant: `node scripts/app-fake-daemon.js <scenario> [port]`, then
// `TAKT_DAEMON=127.0.0.1:<port> takt-app`. Scenarios: playing, paused, long, noart,
// connecting, empty (no track), error; dies is playing, then the daemon exits after 1.5 s;
// cycle swaps between two tracks every 4 s, late sends the cover 4 s after the title.
"use strict";
const http = require("http");
const zlib = require("zlib");

const SCENARIOS = {
  playing: {
    state: "playing",
    title: "Neon Harbour",
    artist: "Mara Vell",
    album: "Harbour Lights",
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
  },
  paused: {
    state: "paused",
    title: "Salt and Static",
    artist: "Okonkwo & The Tides",
    album: "Low Tide Radio",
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
  },
  long: {
    state: "playing",
    title:
      "The Extraordinarily Long Way Home Through Every Single Station Of The Night Line And Back Again",
    artist: "A Choir Of Several Hundred Remarkably Patient Voices Singing Together In One Room",
    album: "A Very Long Album Title That Goes On And On Past The Edge Of The Column",
    color: null,
    art: [
      [90, 66, 74],
      [219, 185, 196],
    ],
  },
  connecting: {
    state: "connecting",
    title: null,
    artist: null,
    album: null,
    color: null,
    art: null,
  },
  empty: { state: "idle", title: null, artist: null, album: null, color: null, art: null },
  error: { state: "error", title: null, artist: null, album: null, color: null, art: null },
  noart: {
    state: "playing",
    title: "Unlisted",
    artist: "juno & the lantern",
    album: "",
    color: { primary: [80, 110, 220], accent: [255, 200, 70] },
    art: null,
  },
};

function crc32(buffer) {
  let crc = ~0;
  for (const byte of buffer) {
    crc ^= byte;
    for (let k = 0; k < 8; k++) crc = (crc >>> 1) ^ (0xedb88320 & -(crc & 1));
  }
  return ~crc >>> 0;
}

function chunk(type, data) {
  const out = Buffer.alloc(12 + data.length);
  out.writeUInt32BE(data.length, 0);
  out.write(type, 4, "latin1");
  data.copy(out, 8);
  out.writeUInt32BE(crc32(out.subarray(4, 8 + data.length)), 8 + data.length);
  return out;
}

// A 640x640 diagonal gradient with a bright disc, as a PNG.
function artwork([from, to]) {
  const size = 640;
  const raw = Buffer.alloc(size * (size * 3 + 1));
  for (let y = 0; y < size; y++) {
    raw[y * (size * 3 + 1)] = 0;
    for (let x = 0; x < size; x++) {
      const t = (x + y) / (2 * size);
      const disc = Math.hypot(x - 420, y - 220) < 120 ? 0.35 : 0;
      for (let c = 0; c < 3; c++) {
        const v = from[c] + (to[c] - from[c]) * t;
        raw[y * (size * 3 + 1) + 1 + x * 3 + c] = Math.min(255, v + 255 * disc * 0.4);
      }
    }
  }
  const head = Buffer.alloc(13);
  head.writeUInt32BE(size, 0);
  head.writeUInt32BE(size, 4);
  head.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk("IHDR", head),
    chunk("IDAT", zlib.deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const mode = process.argv[2] || "playing";
const STEP_MS = 4000;
const TRACKS = {
  cycle: [SCENARIOS.playing, { ...SCENARIOS.paused, state: "playing" }],
};
if (
  !SCENARIOS[mode] &&
  mode !== "cycle" &&
  mode !== "late" &&
  mode !== "lateart" &&
  mode !== "dies"
) {
  console.error(
    "scenarios: " + [...Object.keys(SCENARIOS), "cycle", "late", "lateart", "dies"].join(", ")
  );
  process.exit(2);
}
const port = Number(process.argv[3] || 3927);
const started = Date.now();
const images = new Map();

// What the daemon would say now: the track, the artwork revision and its image, if any.
function current() {
  const elapsed = Date.now() - started;
  let track = SCENARIOS[mode] || SCENARIOS.playing;
  let revision = track.art ? 1 : 0;
  if (mode === "cycle" || mode === "lateart") {
    const step = Math.floor(elapsed / STEP_MS);
    track = TRACKS.cycle[step % 2];
    revision = step + 1;
    // lateart: the new title comes first, its art ART_DELAY_MS (default 400) later; no art
    // at all with ART_DELAY_MS=never.
    if (mode === "lateart" && step > 0) {
      const delay =
        process.env.ART_DELAY_MS === "never" ? Infinity : Number(process.env.ART_DELAY_MS || 400);
      if (elapsed - step * STEP_MS < delay) revision = step;
    }
  } else if (mode === "late") {
    revision = elapsed >= STEP_MS ? 1 : 0;
  }
  const art = revision && track.art;
  if (art && !images.has(track)) images.set(track, artwork(track.art));
  return { track, revision, image: art ? images.get(track) : null };
}

function status() {
  const { track, revision } = current();
  const elapsed = track.state === "playing" ? Date.now() - started : 0;
  return JSON.stringify({
    state: track.state,
    title: track.title,
    artist: track.artist,
    album: track.album,
    artwork_revision: revision,
    color: track.color,
    progress_ms: 62000 + elapsed,
    duration_ms: 214000,
    playback_speed: 1000,
    metadata_revision: 1,
    server: "192.0.2.10:8927",
    player_name: "Living Room",
  });
}

if (process.argv[2] === "dies") setTimeout(() => process.exit(0), 1500);

http
  .createServer((req, res) => {
    if (req.url === "/events") {
      res.writeHead(200, { "Content-Type": "text/event-stream", "Cache-Control": "no-store" });
      res.write("data: " + status() + "\n\n");
      const timer = setInterval(() => res.write("data: " + status() + "\n\n"), 1000);
      // The daemon's `viz` event with all five types, dated 1.5 s ahead: a steady 120 BPM, a
      // loudness wave, a gliding f_peak, a 16-band spectrum and a peak every two seconds.
      res.write(
        'event: viz\ndata: {"stream":{"beat":true,"downbeats":false,"loudness":true,' +
          '"f_peak":true,"peak":true,"spectrum":16}}\n\n'
      );
      const LEAD = 1500;
      let tick = 0;
      const viz = setInterval(() => {
        tick++;
        const now = tick * 50;
        const beats = [];
        const loudness = [];
        const at = now + LEAD;
        if (at % 500 === 0) beats.push({ in_ms: LEAD, downbeat: false });
        loudness.push({ in_ms: LEAD, level: Math.round(32768 + 20000 * Math.sin(at / 700)) });
        const f_peak = [
          { in_ms: LEAD, hz: Math.round(220 + 200 * Math.sin(at / 1900) + 200), amp: 30000 },
        ];
        const bins = [];
        for (let b = 0; b < 16; b++) {
          bins.push(Math.round(30000 + 25000 * Math.sin(at / 500 + b) * (1 - b / 20)));
        }
        const peaks = at % 2000 === 0 ? [{ in_ms: LEAD, strength: 180 }] : [];
        res.write(
          "event: viz\ndata: " +
            JSON.stringify({ beats, loudness, f_peak, spectrum: [{ in_ms: LEAD, bins }], peaks }) +
            "\n\n"
        );
      }, 50);
      req.on("close", () => {
        clearInterval(timer);
        clearInterval(viz);
      });
    } else if (req.url === "/api/pin") {
      res.writeHead(200, { "Content-Type": "application/json" });
      res.end('{"pin":"4711"}');
    } else if (req.url === "/api/transport" && req.method === "POST") {
      let body = "";
      req.on("data", (chunk) => (body += chunk));
      req.on("end", () => {
        console.error("transport " + body);
        res.writeHead(200, { "Content-Type": "application/json" });
        res.end('{"ok":true}');
      });
    } else if (req.url.startsWith("/api/artwork") && current().image) {
      const { image, revision } = current();
      res.writeHead(200, {
        "Content-Type": "image/png",
        ETag: '"' + revision + '"',
        "Cache-Control": "no-store",
      });
      res.end(image);
    } else if (req.url.startsWith("/api/artwork")) {
      res.writeHead(404, { "Content-Type": "application/json" });
      res.end('{"error":"no artwork"}');
    } else {
      res.writeHead(404);
      res.end();
    }
  })
  .listen(port, "127.0.0.1", () => console.error("fake daemon on 127.0.0.1:" + port));
