#!/usr/bin/env node
// Host harness: runs a scripted session on the TV and reports what the daemon sent and the app did,
// so a behaviour can be reproduced and measured without anyone at the TV. It restarts the app,
// starts music through Music Assistant, skips, waits for a title, records the daemon's /events, and
// ends with one report: the plays (scripts/viz/plays.js), the jumps of the dot and the tilt
// (replay of the recording through the app's engine), the app's frame log and its trace lines.
//
//   TAKT_TV_OK=1 TV_HOST=<tv-ip> MA_WS_URL=ws://<music-assistant-host>:8095/ws \
//   MA_TOKEN_FILE=<token-file> MA_QUEUE=<queue-id> \
//     node scripts/tv/scenario.js restart-app "play <uri>,<uri>" "until-title <title> 240" \
//       previous "wait 10" report
//
// Steps: layers [names] | restart-app | play <uri>[,<uri>...] | next | previous | stop | wait <s> |
//        until-title <title> [timeout s] | report
// The TV is shared: set TAKT_TV_OK=1 only with the person at the TV agreeing to the app being
// closed and the music replaced. The volume is never touched; the report prints it as it was.
"use strict";
const { execFileSync, spawn } = require("child_process");
const fs = require("fs");
const os = require("os");
const path = require("path");

const need = (name) => {
  if (!process.env[name]) {
    console.error(`${name} is required (see the header of this script)`);
    process.exit(2);
  }
  return process.env[name];
};
if (process.env.TAKT_TV_OK !== "1") {
  console.error("TAKT_TV_OK=1 is required: this closes the app and replaces the music on the TV");
  process.exit(2);
}
const tv = need("TV_HOST");
const queue = need("MA_QUEUE");
need("MA_WS_URL");
need("MA_TOKEN_FILE");
const here = __dirname;
const root = path.join(here, "..", "..");
const dir = fs.mkdtempSync(
  path.join(process.env.TAKT_SCENARIO_DIR || os.homedir() + "/.cache/claude-work/", "scenario-")
);

const sleep = (s) => new Promise((r) => setTimeout(r, s * 1000));
const ssh = (cmd) =>
  execFileSync("ssh", ["-o", "BatchMode=yes", `root@${tv}`, cmd], {
    encoding: "utf8",
    stdio: ["ignore", "pipe", "ignore"],
  });
const ma = (command, args) =>
  execFileSync(
    "node",
    [path.join(root, "scripts/ma/ma.mjs"), "call", command, JSON.stringify(args)],
    {
      encoding: "utf8",
    }
  );
const status = () => {
  try {
    return JSON.parse(ssh("curl -s -m 3 http://127.0.0.1:3927/api/status"));
  } catch (e) {
    return {};
  }
};

const recorder = spawn("node", [path.join(here, "../viz/record.js"), dir], {
  env: { ...process.env, TAKT_DAEMON: `${tv}:3927` },
  stdio: "ignore",
});
const volume = status().volume;
const t0 = Date.now();
const stamp = () => ((Date.now() - t0) / 1000).toFixed(0).padStart(4) + " s";
let appLogFrom = 0;

const steps = {
  // Leaves layers out at the next app start (docs/viz-harness.md); "layers" alone puts them all back.
  layers: async (arg) => {
    ssh(
      arg ? `echo '${arg.replace(/[^a-z, ]/g, "")}' > /tmp/takt-layers` : "rm -f /tmp/takt-layers"
    );
  },
  "restart-app": async () => {
    appLogFrom = Number(ssh("wc -l < /tmp/takt-app.log").trim()) || 0;
    const id = '{"id":"com.github.acuntex.takt"}';
    // The pids of the running app: its command line holds the binary's path.
    const pids = () =>
      ssh(
        'for p in /proc/[0-9]*; do c=$(tr "\\0" " " < $p/cmdline 2>/dev/null); case "$c" in /media/*/takt-app*) echo ${p#/proc/};; esac; done'
      )
        .split("\n")
        .filter(Boolean);
    const old = pids();
    ssh(`sleep 2 | luna-send -n 1 -f luna://com.webos.applicationManager/closeByAppId '${id}'`);
    for (let i = 0; i < 10 && pids().some((p) => old.includes(p)); i++) await sleep(1);
    const left = pids().filter((p) => old.includes(p));
    if (left.length) {
      console.log(`  (the app did not close; killing ${left.join(" ")})`);
      ssh(`kill -9 ${left.join(" ")}`);
      await sleep(1);
    }
    ssh(`sleep 2 | luna-send -n 1 -f luna://com.webos.applicationManager/launch '${id}'`);
    for (let i = 0; i < 15 && !pids().length; i++) await sleep(1);
    await sleep(5);
    const now = pids();
    console.log(`  app pids ${old.join(",") || "-"} -> ${now.join(",") || "none"}`);
  },
  play: async (arg) => {
    ma("players/cmd/stop", { player_id: queue });
    await sleep(2);
    const before = status().metadata_revision || 0;
    ma("player_queues/play_media", { queue_id: queue, media: arg.split(","), option: "replace" });
    // The title is the new one only once the daemon has seen new metadata.
    for (let i = 0; i < 30 && (status().metadata_revision || 0) <= before; i++) await sleep(1);
  },
  next: async () => ma("players/cmd/next", { player_id: queue }),
  previous: async () => ma("players/cmd/previous", { player_id: queue }),
  stop: async () => ma("players/cmd/stop", { player_id: queue }),
  wait: async (arg) => sleep(Number(arg)),
  "until-title": async (arg) => {
    const m = arg.match(/^(.*?)(?: (\d+))?$/);
    const [want, limit] = [m[1], Number(m[2] || 180)];
    for (let i = 0; i < limit; i += 2) {
      if ((status().title || "") === want) return;
      await sleep(2);
    }
    console.log(`  (the title "${want}" did not come within ${limit} s)`);
  },
  report: async () => {
    recorder.kill();
    await sleep(1);
    console.log(`\n== report (recording: ${dir}) ==`);
    console.log(`volume was ${volume}, is ${status().volume}`);
    console.log(
      execFileSync("node", [path.join(here, "../viz/plays.js"), dir], { encoding: "utf8" })
    );
    try {
      const out = execFileSync(
        "cargo",
        ["test", "--locked", "--release", "a_recording_is_replayed", "--", "--nocapture"],
        {
          cwd: path.join(root, "app"),
          env: { ...process.env, TAKT_VIZ_RECORDING: path.join(dir, "events.jsonl") },
          encoding: "utf8",
          stdio: ["ignore", "pipe", "ignore"],
        }
      );
      const lines = out.split("\n").filter((l) => /^(STEPS|JUMP)/.test(l));
      console.log(
        "the engine on this recording (largest frame steps, then jumps):\n" + lines.join("\n")
      );
    } catch (e) {
      console.log("(the replay did not run: " + String(e.message).split("\n")[0] + ")");
    }
    const log = ssh(`tail -n +${appLogFrom + 1} /tmp/takt-app.log`).split("\n");
    const trace = log.filter((l) =>
      /beat [0-9]+ since|clear after|title changed|artwork|early/.test(l)
    );
    console.log(
      `\nthe app's trace lines (${trace.length}), the last 30:\n` + trace.slice(-30).join("\n")
    );
    const frames = log.filter((l) => l.startsWith("frames "));
    console.log(
      `\nframe log: ${frames.length} lines, the last:\n` +
        (frames.slice(-3).join("\n") || "(none: the app did not render)")
    );
  },
};

(async () => {
  for (const raw of process.argv.slice(2)) {
    const [name, ...rest] = raw.split(" ");
    if (!steps[name]) {
      console.error(`unknown step ${name}`);
      recorder.kill();
      process.exit(2);
    }
    console.log(`${stamp()}  ${raw}`);
    await steps[name](rest.join(" "));
  }
  if (!process.argv.slice(2).includes("report")) recorder.kill();
})();
