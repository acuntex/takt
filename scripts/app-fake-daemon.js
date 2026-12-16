#!/usr/bin/env node
// A stand-in for the daemon's /events and /api/artwork, to look at the native screen without Music
// Assistant: `node scripts/app-fake-daemon.js <scenario> [port]`, then
// `TAKT_DAEMON=127.0.0.1:<port> takt-app`. Scenarios: playing, paused, long, noart,
// connecting, empty (no track), error; dies is playing, then the daemon exits after 1.5 s;
// cycle swaps between two tracks every 4 s, late sends the cover 4 s after the title.
// firstplay, lock, known and threefour are playing with onsets and the daemon's pulse at 120 BPM
// (see MUSIC below); the others keep their plain beats.
"use strict";
const http = require("http");
const { artwork } = require("./viz/cover");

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

// bar: beats in a bar of the server's beats, 0 while it has none (a first play). lockMs: when the
// daemon's pulse locks, counted from the connect.
const MUSIC = {
  firstplay: { bar: 0, lockMs: Infinity },
  lock: { bar: 0, lockMs: 4000 },
  known: { bar: 4, lockMs: 4000 },
  threefour: { bar: 3, lockMs: 4000 },
};
const PERIOD = 500; // ms between two beats
// The daemon hears an onset only shortly before the speakers do.
const ONSET_LEAD = 400;

const mode = process.argv[2] || "playing";
const music = MUSIC[mode];
const STEP_MS = 4000;
const TRACKS = {
  cycle: [SCENARIOS.playing, { ...SCENARIOS.paused, state: "playing" }],
};
const names = [
  ...Object.keys(SCENARIOS),
  ...Object.keys(MUSIC),
  "cycle",
  "late",
  "lateart",
  "dies",
];
if (!names.includes(mode)) {
  console.error("scenarios: " + names.join(", "));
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
  if (art && !images.has(track)) images.set(track, artwork(track.art, 640));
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
      // The daemon's `viz` event with the server's types, dated 1.5 s ahead: a steady 120 BPM, a
      // loudness wave, a gliding f_peak, a 16-band spectrum and a peak every two seconds. The
      // MUSIC scenarios send no server peak, but the daemon's own onsets and pulse.
      const stream = {
        beat: !music || music.bar > 0,
        downbeats: !!music && music.bar > 0,
        loudness: true,
        f_peak: true,
        peak: !music,
        spectrum: 16,
      };
      res.write("event: viz\ndata: " + JSON.stringify({ stream }) + "\n\n");
      const LEAD = 1500;
      let tick = 0;
      const viz = setInterval(() => {
        tick++;
        const now = tick * 50;
        const beats = [];
        const loudness = [];
        const at = now + LEAD;
        if (stream.beat && at % PERIOD === 0) {
          const downbeat = stream.downbeats && (at / PERIOD) % music.bar === 0;
          beats.push({ in_ms: LEAD, downbeat });
        }
        loudness.push({ in_ms: LEAD, level: Math.round(32768 + 20000 * Math.sin(at / 700)) });
        const f_peak = [
          { in_ms: LEAD, hz: Math.round(220 + 200 * Math.sin(at / 1900) + 200), amp: 30000 },
        ];
        const bins = [];
        for (let b = 0; b < 16; b++) {
          bins.push(Math.round(30000 + 25000 * Math.sin(at / 500 + b) * (1 - b / 20)));
        }
        const peaks = stream.peak && at % 2000 === 0 ? [{ in_ms: LEAD, strength: 180 }] : [];
        const event = { beats, loudness, f_peak, spectrum: [{ in_ms: LEAD, bins }], peaks };
        if (music) {
          // A low hit on every beat and a weaker high one between two.
          const heard = (now + ONSET_LEAD) % PERIOD;
          if (heard === 0) event.onsets = [{ in_ms: ONSET_LEAD, strength: 0.8, band: "low" }];
          if (heard === PERIOD / 2) {
            event.onsets = [{ in_ms: ONSET_LEAD, strength: 0.5, band: "high" }];
          }
          if (tick % 5 === 0) {
            const locked = now >= music.lockMs;
            event.pulse = {
              period_ms: PERIOD,
              phase_in_ms: PERIOD - (now % PERIOD),
              confidence: locked ? 0.85 : 0.3,
              locked,
            };
          }
        }
        res.write("event: viz\ndata: " + JSON.stringify(event) + "\n\n");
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
