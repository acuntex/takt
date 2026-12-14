#!/usr/bin/env node
// Host harness: one line per play of a recording (scripts/viz/record.js), to see at a glance what
// the daemon sent the app while a track played: beats (and when the first came), the pulse (share
// locked, tempo), onsets, clears and the artwork revision shown. A play is a stretch with the same
// title; a skip back to a title heard before is a new play.
//   TAKT_DAEMON=<tv-ip>:3927 node scripts/viz/record.js <dir>      (leave running, Ctrl-C to stop)
//   node scripts/viz/plays.js <dir>
// With TV_HOST set (and plain ssh key login), it appends the lines the app logged since the daemon
// started that name beats, clears and covers: the app's own view of the same plays.
"use strict";
const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const dir = process.argv[2];
if (!dir) {
  console.error("usage: node scripts/viz/plays.js <recording-dir>");
  process.exit(2);
}

const plays = [];
let cur = null;
let title = null;
for (const line of fs.readFileSync(path.join(dir, "events.jsonl"), "utf8").split("\n")) {
  if (!line) continue;
  const e = JSON.parse(line);
  const at = e.t / 1000;
  if (e.name === "status") {
    const t = e.data.title || null;
    if (t !== title) {
      title = t;
      cur = {
        title: t,
        from: at,
        to: at,
        beats: 0,
        firstBeat: null,
        pulses: 0,
        locked: 0,
        period: [],
        onsets: 0,
        clears: 0,
        art: e.data.artwork_revision,
        bound: e.data.artwork_bound_revision,
      };
      plays.push(cur);
    }
    if (cur) {
      cur.art = e.data.artwork_revision;
      cur.bound = e.data.artwork_bound_revision;
    }
  }
  if (!cur) continue;
  cur.to = at;
  if (e.name !== "viz") continue;
  const d = e.data;
  if (d.beats && d.beats.length) {
    cur.beats += d.beats.length;
    if (cur.firstBeat === null) cur.firstBeat = at - cur.from;
  }
  if (d.pulse) {
    cur.pulses += 1;
    if (d.pulse.locked) {
      cur.locked += 1;
      cur.period.push(d.pulse.period_ms);
    }
  }
  if (d.onsets) cur.onsets += d.onsets.length;
  if (d.clear) cur.clears += 1;
}

const f = (x, n = 1) => (x === null ? "-" : x.toFixed(n));
console.log(
  "play | title | secs | beats | first beat s | pulse locked % | tempo | onsets | clears | art/bound"
);
plays.forEach((p, i) => {
  const secs = p.to - p.from;
  const tempo = p.period.length
    ? Math.round(60000 / (p.period.reduce((a, b) => a + b, 0) / p.period.length))
    : "-";
  const share = p.pulses ? Math.round((100 * p.locked) / p.pulses) : "-";
  const rate = secs > 5 ? ` (${f(p.beats / secs, 2)}/s)` : "";
  console.log(
    `${i + 1} | ${(p.title || "(none)").slice(0, 24)} | ${f(secs)} | ${p.beats}${rate} | ` +
      `${f(p.firstBeat)} | ${share} | ${tempo} | ${p.onsets} | ${p.clears} | ${p.art}/${p.bound}`
  );
});

if (process.env.TV_HOST) {
  try {
    const out = execFileSync(
      "ssh",
      [
        "-o",
        "BatchMode=yes",
        `root@${process.env.TV_HOST}`,
        "grep -E 'beat [0-9]+ since|clear after|title changed|artwork|early' /tmp/takt-app.log | tail -40",
      ],
      { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }
    );
    console.log("\nthe app's log (last 40 lines about beats, clears and covers):\n" + out);
  } catch (err) {
    console.log("\n(the app's log is not reachable: " + err.message.split("\n")[0] + ")");
  }
}
