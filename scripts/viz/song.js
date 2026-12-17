// The decisions of scripts/viz/video.js that need no Music Assistant, no daemon and no app.
"use strict";
const os = require("os");
const path = require("path");

const FRAMES_PER_MS = 48; // 48 kHz
const FRAME = 4; // s16le stereo
const BYTES_PER_MS = FRAMES_PER_MS * FRAME;
const RUN_MS = 200; // a stamp this far off the run's first one begins another run

const USAGE = "usage: node scripts/viz/video.js <track-uri> [--fps 60] [--out <file.mp4>]";

function parseArgs(argv) {
  const out = { uri: null, fps: 60, out: null };
  const fail = (why) => {
    throw new Error(`${why}\n${USAGE}`);
  };
  for (let i = 0; i < argv.length; i++) {
    if (argv[i] === "--fps") {
      out.fps = Number(argv[++i]);
      if (!Number.isInteger(out.fps) || out.fps <= 0) fail("--fps needs a frame rate above 0");
    } else if (argv[i] === "--out") {
      out.out = argv[++i] || fail("--out needs a file");
      const file = path.resolve(out.out);
      if (!file.endsWith(".mp4")) fail("--out must name an .mp4 file");
      // Video builds up to gigabytes, and a temp folder may be memory.
      for (const temp of ["/tmp", os.tmpdir()])
        if (file.startsWith(path.resolve(temp) + path.sep)) fail(`--out must not lie in ${temp}`);
    } else if (argv[i].startsWith("-") || out.uri) {
      fail(`unexpected argument ${argv[i]}`);
    } else {
      out.uri = argv[i];
    }
  }
  if (!out.uri) fail("no track");
  return out;
}

function fileName(artist, title) {
  const name = [artist, title].filter(Boolean).join(" - ") || "song";
  return `${name.replace(/[/\\:*?"<>|\x00-\x1f]/g, "_").slice(0, 120)}.mp4`;
}

// The stretches of the recording the player took without a break: the bytes of each and the time
// at which its byte 0 would have been taken. The stamps are those of scripts/viz/shim/pacat, one
// at the end of each chunk.
function runs(chunks) {
  const out = [];
  let before = 0;
  for (const chunk of chunks) {
    const zero = chunk.t - chunk.bytes / BYTES_PER_MS;
    let run = out[out.length - 1];
    if (!run || Math.abs(zero - run.zeros[0]) > RUN_MS) {
      run = { from: before, to: before, zeros: [] };
      out.push(run);
    }
    run.zeros.push(zero);
    run.to = chunk.bytes;
    before = chunk.bytes;
  }
  return out.map(({ from, to, zeros }) => ({
    from,
    to,
    zero: zeros.sort((a, b) => a - b)[Math.floor(zeros.length / 2)],
  }));
}

// The audio heard from `fromMs` to `toMs`: a byte is heard `offsetMs` after the player took it,
// what was not playing is silence.
function soundtrack(pcm, chunks, fromMs, toMs, offsetMs) {
  const out = Buffer.alloc(Math.round((toMs - fromMs) * FRAMES_PER_MS) * FRAME);
  for (const run of runs(chunks)) {
    const starts = run.zero + run.from / BYTES_PER_MS + offsetMs;
    const at = Math.round((starts - fromMs) * FRAMES_PER_MS) * FRAME;
    const skip = Math.max(0, -at);
    if (run.from + skip < run.to) pcm.copy(out, at + skip, run.from + skip, run.to);
  }
  return out;
}

const playingStatus = (e) => e.name === "status" && e.data.state === "playing";

// What the first title played is, from the first status that names it.
function playingTrack(events) {
  const named = events.find((e) => playingStatus(e) && e.data.title);
  return named ? named.data : null;
}

// From the first sound of the recording to its last, or to the next title.
function videoWindow(events, chunks, offsetMs) {
  if (!events.some(playingStatus)) throw new Error("the recording never reports playing");
  const taken = runs(chunks);
  if (!taken.length) throw new Error("the recording holds no audio");
  const heard = (run, byte) => run.zero + byte / BYTES_PER_MS + offsetMs;
  const title = playingTrack(events)?.title;
  const next = events.find((e) => playingStatus(e) && e.data.title && e.data.title !== title);
  const end = heard(taken[taken.length - 1], taken[taken.length - 1].to);
  return {
    fromMs: Math.max(events[0].t, heard(taken[0], taken[0].from)),
    toMs: next ? Math.min(end, next.t) : end,
  };
}

// `file`, or with a number after its name when `taken` says it is there.
function freeName(file, taken) {
  const { dir, name, ext } = path.parse(file);
  let free = file;
  for (let n = 2; taken(free); n++) free = path.join(dir, `${name} (${n})${ext}`);
  return free;
}

function hasBeats(events) {
  return events.some((e) => e.name === "viz" && (e.data.beats || []).length > 0);
}

// ffmpeg's H.264 encoder at a quality hard to tell from the frames.
function videoCodec(nvenc) {
  const encoder = nvenc
    ? ["h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", "19", "-b:v", "0"]
    : ["libx264", "-crf", "18"];
  // Players read HD video as BT.709; ffmpeg would convert with BT.601 and say nothing.
  const colours = ["-vf", "scale=out_color_matrix=bt709", "-colorspace", "bt709"];
  const tags = ["-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"];
  return ["-c:v", ...encoder, "-pix_fmt", "yuv420p", ...colours, ...tags];
}

// A time for the app's session switches, never later than `ms`.
const appSeconds = (ms) => (Math.floor(ms) / 1000).toFixed(3);

// Where a video is written until it is whole.
const partOf = (file) => file.replace(/\.mp4$/, ".part.mp4");

// Music Assistant numbers a player itself; the daemon's key is among its identifiers.
function ownPlayer(players, clientId) {
  return players.find((p) => p.device_info?.identifiers?.uuid === clientId) || null;
}

// The name of another player that is playing: a streaming service allows one stream at a time.
function busyPlayer(players, ownId) {
  const busy = players.find(
    (p) => p.player_id !== ownId && (p.playback_state || p.state) === "playing"
  );
  return busy ? busy.name : null;
}

module.exports = {
  USAGE,
  appSeconds,
  busyPlayer,
  fileName,
  freeName,
  hasBeats,
  ownPlayer,
  parseArgs,
  partOf,
  playingTrack,
  soundtrack,
  videoCodec,
  videoWindow,
};
