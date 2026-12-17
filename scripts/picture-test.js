#!/usr/bin/env node
// The picture test (docs/viz-harness.md, "The picture test"):
// `node scripts/picture-test.js <takt-app binary>` draws a few stills with software GL and fails on
// a shader error, a missing or nearly one-colour picture or far too many colours. It compares no
// reference pictures: the pixels of a software GL differ from one CPU to the next.
"use strict";
const { spawnSync } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");
const zlib = require("zlib");

const WIDTH = 1920;
const HEIGHT = 1080;
// The stills had 8 000 to 23 000 colours when this was written; lower it once the screen is flat.
const MAX_COLOURS = 100000;
// The share of the picture one colour may take before it counts as empty.
const MAX_SHARE = 0.999;
const TIMEOUT_MS = 120000;

const SESSION = path.join(__dirname, "..", "app", "fixtures", "session");
const session = (at) => ({ TAKT_SESSION: SESSION, TAKT_SESSION_AT: String(at) });
const STILLS = {
  "session-3": session(3),
  "session-8": session(8),
  // The track change: the old sinks, then the new rises in the circle of its colours.
  "session-14.2": session(14.2),
  "session-14.7": session(14.7),
  "session-20.5": session(20.5),
  "session-22.9": session(22.9),
  shapes: { TAKT_SHOT_SHAPES: "1" },
  splash: { TAKT_SHOT_SPLASH_MS: "1500" },
  // Nothing listens on that port: the screen without a daemon, with the card over it.
  about: { TAKT_SETTINGS: "about", TAKT_DAEMON: "127.0.0.1:9" },
  // The controls without a track: inert discs and the Settings pill with its legends.
  controls: { TAKT_DOCK: "settings", TAKT_DAEMON: "127.0.0.1:9" },
};

// The pixels of an 8-bit RGB or RGBA PNG without interlacing, which is what the app writes.
function decode(file) {
  if (file.toString("latin1", 1, 4) !== "PNG") throw new Error("not a PNG");
  const width = file.readUInt32BE(16);
  const height = file.readUInt32BE(20);
  const channels = { 2: 3, 6: 4 }[file[25]];
  if (file[24] !== 8 || !channels || file[28] !== 0) throw new Error("unexpected kind of PNG");
  const data = [];
  for (let at = 8; at < file.length; at += file.readUInt32BE(at) + 12) {
    if (file.toString("latin1", at + 4, at + 8) === "IDAT") {
      data.push(file.subarray(at + 8, at + 8 + file.readUInt32BE(at)));
    }
  }
  const raw = zlib.inflateSync(Buffer.concat(data));
  const stride = width * channels;
  if (raw.length !== (stride + 1) * height) throw new Error("PNG data of the wrong length");
  const pixels = Buffer.alloc(stride * height);
  for (let y = 0; y < height; y++) {
    const filter = raw[y * (stride + 1)];
    if (filter > 4) throw new Error("unknown PNG filter");
    for (let x = 0; x < stride; x++) {
      const i = y * stride + x;
      const left = x >= channels ? pixels[i - channels] : 0;
      const up = y ? pixels[i - stride] : 0;
      const corner = x >= channels && y ? pixels[i - stride - channels] : 0;
      let guess = 0;
      if (filter === 1) guess = left;
      else if (filter === 2) guess = up;
      else if (filter === 3) guess = (left + up) >> 1;
      else if (filter === 4) {
        const p = left + up - corner;
        const a = Math.abs(p - left);
        const b = Math.abs(p - up);
        const c = Math.abs(p - corner);
        guess = a <= b && a <= c ? left : b <= c ? up : corner;
      }
      pixels[i] = raw[y * (stride + 1) + 1 + x] + guess; // a Buffer keeps the low 8 bits
    }
  }
  return { width, height, channels, pixels };
}

// How many colours a picture has and the share of the most frequent one; alpha does not count.
function measure({ width, height, channels, pixels }) {
  const counts = new Map();
  for (let i = 0; i < pixels.length; i += channels) {
    const colour = pixels.readUIntBE(i, 3);
    counts.set(colour, (counts.get(colour) || 0) + 1);
  }
  let most = 0;
  for (const count of counts.values()) most = Math.max(most, count);
  return { colours: counts.size, share: most / (width * height) };
}

// Why a picture fails, or null.
function judge(picture, measured = measure(picture)) {
  const { width, height } = picture;
  if (width !== WIDTH || height !== HEIGHT) return `wrong size ${width}x${height}`;
  if (measured.share > MAX_SHARE) return "empty: nearly one colour";
  if (measured.colours > MAX_COLOURS) return `more than ${MAX_COLOURS} colours`;
  return null;
}

// Mesa's software renderer without a display; what the caller has set stays.
function environment() {
  const env = { LIBGL_ALWAYS_SOFTWARE: "1", SDL_VIDEODRIVER: "offscreen" };
  // With a second vendor's EGL installed, only this picks Mesa.
  const mesa = "/usr/share/glvnd/egl_vendor.d/50_mesa.json";
  if (fs.existsSync(mesa)) env.__EGL_VENDOR_LIBRARY_FILENAMES = mesa;
  Object.assign(env, process.env);
  // A developer's own switches would change what is drawn.
  for (const name of Object.keys(env)) if (name.startsWith("TAKT_")) delete env[name];
  return env;
}

// Draws one still and says why it fails, or null.
function check(app, env, file, switches) {
  const run = spawnSync(app, [], {
    env: { ...env, ...switches, TAKT_SHOT: file },
    encoding: "utf8",
    timeout: TIMEOUT_MS,
    killSignal: "SIGKILL",
  });
  const log = `${run.stdout || ""}${run.stderr || ""}`;
  if (run.error) return { why: run.error.message, log };
  if (run.status !== 0) return { why: `the app ended with ${run.status ?? run.signal}`, log };
  if (!fs.existsSync(file)) return { why: "the app wrote no picture", log };
  const picture = decode(fs.readFileSync(file));
  const measured = measure(picture);
  const facts = `${measured.colours} colours, ${(measured.share * 100).toFixed(1)} % in one`;
  return { why: judge(picture, measured), facts, log };
}

function main(app) {
  const env = environment();
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), "takt-picture-"));
  let failed = 0;
  try {
    for (const [name, switches] of Object.entries(STILLS)) {
      const file = path.join(dir, `${name}.png`);
      const { why, facts, log } = check(path.resolve(app), env, file, switches);
      console.log(`${why ? "FAIL" : "ok  "} ${name}: ${[why, facts].filter(Boolean).join("; ")}`);
      // Which GPU drew, and on a failure all the app said (the shader's log is in there).
      if (why) console.log(log);
      else if (name === "shapes") console.log(log.match(/GPU [^:]*/)?.[0] ?? "GPU unknown");
      failed += why ? 1 : 0;
    }
  } finally {
    fs.rmSync(dir, { recursive: true, force: true });
  }
  return failed ? 1 : 0;
}

module.exports = { decode, judge, WIDTH, HEIGHT, MAX_COLOURS };

if (require.main === module) {
  const app = process.argv[2];
  if (!app) {
    console.error("usage: node scripts/picture-test.js <takt-app binary>");
    process.exit(2);
  }
  process.exitCode = main(app);
}
