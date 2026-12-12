#!/usr/bin/env node
// Host harness: records the daemon's /events with a monotonic clock, one JSON line per event.
//   TAKT_DAEMON=<host:port> node scripts/viz/record.js <recording-dir>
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

function frame(block) {
  let name = null;
  const data = [];
  for (const line of block.split("\n")) {
    if (line.startsWith("event:")) name = line.slice(6).trim();
    else if (line.startsWith("data:")) data.push(line.slice(5).trim());
  }
  if (!data.length) return;
  try {
    out.write(
      JSON.stringify({ t: now(), name: name || "status", data: JSON.parse(data.join("\n")) }) + "\n"
    );
  } catch (_) {
    // a malformed event is not worth stopping for
  }
}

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
