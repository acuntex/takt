#!/usr/bin/env node
// Host harness: records the daemon's /events with a monotonic clock, one JSON line per event.
//   TAKT_DAEMON=<host:port> node scripts/viz/record.js <recording-dir>
// The cover of each artwork revision lands beside the events as `cover-<revision>.png|jpg`, which
// is where the app's session replay looks for it.
// Stop it with Ctrl-C. Run the daemon with `scripts/viz/shim` first in its PATH and VIZ_OUT set to
// the same directory, then `node scripts/viz/analyze.js <recording-dir>`.
"use strict";
const fs = require("fs");
const http = require("http");
const path = require("path");

const addr = process.env.TAKT_DAEMON;
const dir = process.argv[2];
if (!addr || !dir) {
  console.error("usage: TAKT_DAEMON=<host:port> node scripts/viz/record.js <recording-dir>");
  process.exit(2);
}
fs.mkdirSync(dir, { recursive: true });
const out = fs.createWriteStream(path.join(dir, "events.jsonl"), { flags: "a" });
const [host, port] = addr.split(":");

const now = () => Number(process.hrtime.bigint()) / 1e6; // CLOCK_MONOTONIC in ms

let revision = 0;

// Saves the cover the daemon serves now, under the revision it serves it as.
function cover(wanted) {
  http
    .get({ host, port: Number(port), path: "/api/artwork" }, (res) => {
      const parts = [];
      res.on("data", (part) => parts.push(part));
      res.on("end", () => {
        const image = Buffer.concat(parts);
        if (res.statusCode !== 200) return;
        const served = /\d+/.exec(res.headers.etag || "");
        const ext = image[0] === 0x89 ? "png" : "jpg";
        fs.writeFileSync(path.join(dir, `cover-${served ? served[0] : wanted}.${ext}`), image);
      });
    })
    .on("error", (error) => console.error(`no cover: ${error.message}`));
}

function frame(block) {
  let name = null;
  const data = [];
  for (const line of block.split("\n")) {
    if (line.startsWith("event:")) name = line.slice(6).trim();
    else if (line.startsWith("data:")) data.push(line.slice(5).trim());
  }
  if (!data.length) return;
  let event;
  try {
    event = { t: now(), name: name || "status", data: JSON.parse(data.join("\n")) };
  } catch (_) {
    return; // a malformed event is not worth stopping for
  }
  out.write(JSON.stringify(event) + "\n");
  const next = event.name === "status" ? event.data.artwork_revision : 0;
  if (next && next !== revision) {
    revision = next;
    cover(next);
  }
}

// A stopped recording keeps every line written so far.
for (const signal of ["SIGINT", "SIGTERM"])
  process.on(signal, () => out.end(() => process.exit(0)));

http
  .get({ host, port: Number(port), path: "/events" }, (res) => {
    let buffer = "";
    res.setEncoding("utf8");
    res.on("data", (chunk) => {
      buffer += chunk;
      let end;
      while ((end = buffer.indexOf("\n\n")) >= 0) {
        frame(buffer.slice(0, end));
        buffer = buffer.slice(end + 2);
      }
    });
    res.on("end", () => process.exit(0));
  })
  .on("error", (error) => {
    console.error(`cannot reach the daemon: ${error.message}`);
    process.exit(1);
  });
