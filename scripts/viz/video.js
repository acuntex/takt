#!/usr/bin/env node
// A video of the app's screen with any song, made on the host (docs/viz-harness.md, "A video of a
// song"): `node scripts/viz/video.js <track-uri> [--fps 60] [--out <file.mp4>]`.
//
// The host daemon plays the track on its own player of Music Assistant into a silent `pacat`, the
// recording is replayed by the app and encoded with the sound. MA_WS_URL and MA_TOKEN_FILE as for
// scripts/ma/ma.mjs; neither is printed. Recordings are copyrighted audio: they stay in the work
// folder, which is removed when the video is made.
"use strict";
const assert = require("assert");
const { spawn, spawnSync } = require("child_process");
const crypto = require("crypto");
const fs = require("fs");
const net = require("net");
const os = require("os");
const path = require("path");
const sleep = require("timers/promises").setTimeout;
const { readJsonl } = require("./analyze.js");
const song = require("./song.js");

// How long after the silent player took a byte it is heard: the cushion of the real `pacat`
// (`LEAD` in daemon/src/onset.rs), which the stand-in does not have (docs/viz-harness.md).
const HEARD_OFFSET_MS = 500;
const PLAYER_NAME = "Takt video";
const DAEMON = "127.0.0.1:3927";
const root = path.resolve(__dirname, "../..");

// The video being written, to be removed when a signal ends the run.
let unfinished = null;

// Everything started, to be stopped on any way out.
const running = new Set();

function start(command, args, options) {
  const child = spawn(command, args, options);
  running.add(child);
  child.done = new Promise((resolve) => {
    child.on("error", (error) => resolve(error.message));
    child.on("exit", (code, signal) => resolve(signal || code));
  }).finally(() => running.delete(child));
  return child;
}

function build(crate) {
  const made = spawnSync("cargo", ["build", "--release", "--locked"], {
    cwd: path.join(root, crate),
    stdio: "inherit",
  });
  if (made.status !== 0) throw new Error(`cannot build ${crate}`);
}

function portFree(port) {
  return new Promise((resolve, reject) => {
    const probe = net.createServer();
    probe.once("error", () => reject(new Error(`port ${port} is taken: is a daemon running?`)));
    probe.listen(port, "0.0.0.0", () => probe.close(resolve));
  });
}

// The daemon's config with a key pair of its own, kept so that Music Assistant approves it once.
function identity(maUrl) {
  const cache = process.env.XDG_CACHE_HOME || path.join(os.homedir(), ".cache");
  const file = path.join(cache, "takt-video", "takt.json");
  if (!fs.existsSync(file)) {
    const pair = crypto.generateKeyPairSync("x25519");
    const secret = pair.privateKey.export({ format: "jwk" });
    fs.mkdirSync(path.dirname(file), { recursive: true });
    fs.writeFileSync(
      file,
      JSON.stringify({
        server: `${new URL(maUrl).hostname}:8927`,
        player_name: PLAYER_NAME,
        client_id: secret.x,
        client_secret: secret.d,
        auto_open: false,
      }),
      { mode: 0o600 }
    );
  }
  return { file, clientId: JSON.parse(fs.readFileSync(file, "utf8")).client_id };
}

async function connect() {
  const { open } = await import("../ma/ma.mjs");
  const client = await open(process.env.MA_WS_URL, process.env.MA_TOKEN_FILE);
  return async (command, args) => {
    const late = new AbortController();
    const answer = await Promise.race([
      client.call(command, args),
      sleep(30000, null, { signal: late.signal }),
    ]);
    late.abort();
    if (!answer) throw new Error(`Music Assistant does not answer ${command}`);
    if (answer.error_code)
      throw new Error(`${command}: ${answer.details || `error ${answer.error_code}`}`);
    return answer.result;
  };
}

async function nobodyElsePlays(ma, clientId) {
  const players = await ma("players/all");
  const busy = song.busyPlayer(players, song.ownPlayer(players, clientId)?.player_id);
  if (busy) throw new Error(`"${busy}" is playing; stop it yourself and start again`);
}

// Our player in Music Assistant, once it is there; a new identity waits for its approval.
async function player(ma, clientId, daemon) {
  for (let second = 0; second < 120; second++) {
    const own = song.ownPlayer(await ma("players/all"), clientId);
    if (own && own.available) return own.player_id;
    if (daemon.exitCode !== null) throw new Error("the daemon ended (see daemon.log)");
    if (second === 10) console.log(`waiting for the player: approve "${PLAYER_NAME}" in MA`);
    await sleep(1000);
  }
  throw new Error(`"${PLAYER_NAME}" did not appear in Music Assistant within 120 s`);
}

async function status() {
  const answer = await fetch(`http://${DAEMON}/api/status`);
  return answer.json();
}

const sizeOf = (file) => (fs.existsSync(file) ? fs.statSync(file).size : 0);

// Music Assistant tells a player that connects what its queue last held, and that title would pass
// for the one asked for. An empty queue takes it back.
async function forget(ma, playerId) {
  await ma("player_queues/clear", { queue_id: playerId });
  for (let tries = 0; tries < 50 && (await status()).title; tries++) await sleep(100);
}

// Plays the track once on our player and records it into `dir`.
async function take(ma, { playerId, clientId }, uri, dir) {
  await forget(ma, playerId);
  const recorder = start(process.execPath, [path.join(__dirname, "record.js"), dir], {
    env: { ...process.env, TAKT_DAEMON: DAEMON },
    stdio: "inherit",
  });
  await sleep(1000);
  await nobodyElsePlays(ma, clientId);
  // This one track and nothing after it, whatever the queue was set to.
  await ma("player_queues/autoplay", { queue_id: playerId, autoplay_enabled: false });
  await ma("player_queues/repeat", { queue_id: playerId, repeat_mode: "off" });
  await ma("player_queues/play_media", { queue_id: playerId, media: uri, option: "replace" });
  const chunks = path.join(dir, "chunks.jsonl");
  const began = Date.now();
  let title = null;
  let size = 0;
  let grew = Date.now();
  for (;;) {
    await sleep(500);
    const now = await status();
    if (now.state === "playing" && title === null) title = now.title;
    if (sizeOf(chunks) !== size) [size, grew] = [sizeOf(chunks), Date.now()];
    if (title !== null && now.title && now.title !== title) break;
    if (size && Date.now() - grew > 3000) break;
    if (!size && Date.now() - began > 30000) throw new Error("no audio came within 30 s");
    if (Date.now() - began > (now.duration_ms || 1200000) + 60000) break;
  }
  await ma("player_queues/clear", { queue_id: playerId });
  recorder.kill("SIGINT");
  await recorder.done;
}

// Whether this host's ffmpeg can encode on an NVIDIA card: listed is not enough, try it.
function hasNvenc() {
  const source = ["-f", "lavfi", "-i", "color=size=256x256:duration=0.1"];
  const tried = spawnSync("ffmpeg", [
    ...["-loglevel", "quiet", ...source, "-c:v", "h264_nvenc", "-f", "null", "-"],
  ]);
  return tried.status === 0;
}

async function render(dir, fps, out) {
  const events = readJsonl(path.join(dir, "events.jsonl"));
  const chunks = readJsonl(path.join(dir, "chunks.jsonl"));
  const { fromMs, toMs } = song.videoWindow(events, chunks, HEARD_OFFSET_MS);
  const first = events[0].t;
  // The app's clock runs to the recording's last line.
  if (events[events.length - 1].t < toMs)
    fs.appendFileSync(
      path.join(dir, "events.jsonl"),
      JSON.stringify({ t: toMs, name: "end", data: {} }) + "\n"
    );
  const audio = path.join(dir, "audio.raw");
  const pcm = fs.readFileSync(path.join(dir, "pcm.raw"));
  fs.writeFileSync(audio, song.soundtrack(pcm, chunks, fromMs, toMs, HEARD_OFFSET_MS));
  const env = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !name.startsWith("TAKT_"))
  );
  const log = fs.openSync(path.join(dir, "render.log"), "w");
  const part = song.partOf(out);
  unfinished = part;
  const app = start(path.join(root, "app/target/release/takt-app"), [], {
    env: {
      ...env,
      SDL_VIDEODRIVER: "offscreen",
      TAKT_SESSION: dir,
      TAKT_SESSION_AT: song.appSeconds(fromMs - first),
      TAKT_SESSION_TO: song.appSeconds(toMs - first),
      TAKT_SESSION_FPS: String(fps),
      TAKT_SESSION_SPLASH: "1",
      TAKT_SHOT: "-",
    },
    stdio: ["ignore", "pipe", log],
  });
  const input = ["-f", "rawvideo", "-pix_fmt", "rgba", "-video_size", "1920x1080"];
  const sound = ["-f", "s16le", "-ar", "48000", "-ac", "2", "-i", audio];
  const video = song.videoCodec(hasNvenc());
  const ffmpeg = start(
    "ffmpeg",
    ["-loglevel", "error", "-stats", "-y", ...input, "-framerate", String(fps), "-i", "-"].concat(
      sound,
      video,
      ["-c:a", "aac", "-b:a", "256k", "-movflags", "+faststart", part]
    ),
    { stdio: ["pipe", "inherit", "inherit"] }
  );
  // An encoder that gives up says why itself.
  ffmpeg.stdin.on("error", () => app.kill());
  app.stdout.pipe(ffmpeg.stdin);
  ffmpeg.done.then((code) => code !== 0 && app.kill());
  const ended = await Promise.all([app.done, ffmpeg.done]);
  if (ended.some((code) => code !== 0)) fs.rmSync(part, { force: true });
  assert.deepStrictEqual(ended, [0, 0], `render failed (app, ffmpeg: ${ended}; see render.log)`);
  fs.renameSync(part, out);
  unfinished = null;
}

async function main() {
  const asked = song.parseArgs(process.argv.slice(2));
  for (const name of ["MA_WS_URL", "MA_TOKEN_FILE"])
    if (!process.env[name]) throw new Error(`${name} is required (see scripts/ma/ma.mjs)`);
  const folder = path.join(os.homedir(), "Videos", "takt");
  if (asked.out && fs.existsSync(asked.out)) throw new Error(`${asked.out} exists already`);
  if (spawnSync("ffmpeg", ["-version"]).status !== 0) throw new Error("ffmpeg is required");
  await portFree(3927);
  build("daemon");
  build("app");
  const { file, clientId } = identity(process.env.MA_WS_URL);
  const ma = await connect();
  await nobodyElsePlays(ma, clientId);

  // A folder of its own: another run may record while this one renders.
  fs.mkdirSync(folder, { recursive: true });
  const work = fs.mkdtempSync(path.join(folder, ".work-"));
  const dir = path.join(work, "take");
  const log = fs.openSync(path.join(work, "daemon.log"), "a");
  let playerId = null;
  const stop = async () => {
    if (playerId) await ma("player_queues/stop", { queue_id: playerId }).catch(() => {});
    for (const child of running) child.kill();
  };
  const interrupted = async () => {
    await stop();
    await Promise.all([...running].map((child) => child.done));
    if (unfinished) fs.rmSync(unfinished, { force: true });
    console.error(`the recording is kept in ${work}`);
  };
  for (const signal of ["SIGINT", "SIGTERM"])
    process.once(signal, () => interrupted().finally(() => process.exit(1)));
  // A daemon for each take: it keeps the last title until the next one's metadata is there.
  const record = async () => {
    fs.rmSync(dir, { recursive: true, force: true });
    fs.mkdirSync(dir);
    const daemon = start(path.join(root, "daemon/target/release/takt"), [], {
      env: {
        ...process.env,
        PATH: `${path.join(__dirname, "shim")}${path.delimiter}${process.env.PATH}`,
        TAKT_CONFIG: file,
        VIZ_OUT: dir,
      },
      stdio: ["ignore", log, log],
    });
    playerId = await player(ma, clientId, daemon);
    await take(ma, { playerId, clientId }, asked.uri, dir);
    // Stopped by the take: from here on the queue may be another run's.
    playerId = null;
    daemon.kill();
    await daemon.done;
  };
  try {
    await record();
    const beats = () => song.hasBeats(readJsonl(path.join(dir, "events.jsonl")));
    if (!beats()) {
      console.log("no beats yet (a first play): playing the track once more");
      await record();
      if (!beats()) console.log("still no beats: the video shows the screen without them");
    }
    const track = song.playingTrack(readJsonl(path.join(dir, "events.jsonl"))) || {};
    // A given file was checked before anything started.
    // Taken too: a name another run is still writing.
    const taken = (name) => fs.existsSync(name) || fs.existsSync(song.partOf(name));
    const named = () =>
      song.freeName(path.join(folder, song.fileName(track.artist, track.title)), taken);
    const out = path.resolve(asked.out || named());
    fs.mkdirSync(path.dirname(out), { recursive: true });
    console.log("rendering");
    await render(dir, asked.fps, out);
    fs.rmSync(work, { recursive: true, force: true });
    console.log(out);
  } catch (error) {
    console.error(`the recording is kept in ${work}`);
    throw error;
  } finally {
    await stop();
  }
}

if (require.main === module) {
  main().then(
    () => process.exit(0),
    (error) => {
      for (const child of running) child.kill();
      console.error(error.message);
      process.exit(process.argv.length < 3 ? 2 : 1);
    }
  );
}

module.exports = { render };
