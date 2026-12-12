#!/usr/bin/env node
// Host harness: reads a recording made by record.js and the `pacat` stand-in, and prints per
// track how the daemon's visualizer data lines up with the audio it was for.
//   node scripts/viz/analyze.js <recording-dir>
// The dir holds events.jsonl, chunks.jsonl and pcm.raw (48 kHz, s16le, stereo).
"use strict";
const fs = require("fs");
const path = require("path");

const RATE = 48000;
const FRAME = 4; // bytes per stereo frame
const WINDOW = RATE / 100; // 10 ms
const MATCH_MS = 250; // an onset this close to a beat belongs to it for the trailing counts
const SYNC_MS = 120; // and for the offset: close enough that a dense rhythm cannot match by chance
const FLOOR = 0.08; // the app's beat floor on the 0..1 loudness scale

const TYPES = {
  beats: "beat",
  loudness: "loudness",
  f_peak: "f_peak",
  spectrum: "spectrum",
  peaks: "peak",
};

// The milliseconds of the sink clock at which byte `b` of the PCM is handed to the player.
function byteTime(chunks, b) {
  for (let i = 0; i < chunks.length; i++) {
    if (chunks[i].bytes >= b) return chunks[i].t - ((chunks[i].bytes - b) / (RATE * FRAME)) * 1000;
  }
  return null;
}

// Onsets of the audio: where a 10 ms window is much louder than the 200 ms before it.
function onsets(pcm, chunks) {
  const n = Math.floor(pcm.length / FRAME / WINDOW);
  const rms = [];
  for (let w = 0; w < n; w++) {
    let sum = 0;
    for (let i = 0; i < WINDOW; i++) {
      const v = pcm.readInt16LE((w * WINDOW + i) * FRAME);
      sum += v * v;
    }
    rms.push(Math.sqrt(sum / WINDOW));
  }
  const peak = Math.max(0, ...rms);
  const out = [];
  let last = -100;
  for (let w = 20; w < n; w++) {
    const before = rms.slice(w - 20, w).reduce((a, b) => a + b, 0) / 20;
    if (rms[w] > 0.05 * peak && rms[w] > 1.6 * (before + 1) && w - last >= 12) {
      const t = byteTime(chunks, w * WINDOW * FRAME);
      if (t !== null) out.push(t);
      last = w;
    }
  }
  return out;
}

function percentile(sorted, p) {
  return sorted[Math.min(sorted.length - 1, Math.floor(p * sorted.length))];
}

// Splits the events at the stream start and end, and reads the dated frames of each track.
function tracksOf(events) {
  const tracks = [];
  let cur = null;
  const begin = (t) => {
    cur = { start: t, end: null, beats: [], loud: [], types: new Set() };
    tracks.push(cur);
  };
  for (const ev of events) {
    if (ev.name !== "viz") continue;
    const d = ev.data || {};
    if (d.stream) begin(ev.t);
    if (!cur) begin(ev.t);
    for (const [key, name] of Object.entries(TYPES)) {
      if (Array.isArray(d[key]) && d[key].length) cur.types.add(name);
    }
    for (const b of d.beats || []) cur.beats.push(ev.t + b.in_ms);
    for (const l of d.loudness || []) cur.loud.push([ev.t + l.in_ms, l.level / 65535]);
    if (d.stream === null) {
      cur.end = ev.t;
      cur = null;
    }
  }
  return tracks;
}

// Note: a track with the same layout as the one before sends no `stream` object, so tracks that
// follow each other without an end event reaching the recording merge into one row.

function analyze({ events, chunks, pcm }) {
  const all = onsets(pcm, chunks);
  const list = tracksOf(events);
  return list.map((track, i) => {
    // The daemon ends the old player when the next stream opens: the next start is the bound.
    const until = i + 1 < list.length ? list[i + 1].start : Infinity;
    const inTrack = (t) => t >= track.start - MATCH_MS && t < until;
    const hits = all.filter(inTrack);
    const beats = track.beats.slice().sort((a, b) => a - b);
    const deltas = [];
    for (const b of beats) {
      let best = null;
      for (const o of hits) if (best === null || Math.abs(b - o) < Math.abs(b - best)) best = o;
      if (best !== null && Math.abs(b - best) <= SYNC_MS) deltas.push(b - best);
    }
    deltas.sort((a, b) => a - b);
    const lastOnset = hits.length ? Math.max(...hits) : null;
    const loud = track.loud.filter(([, level]) => level >= FLOOR).map(([t]) => t);
    const lastLoud = loud.length ? Math.max(...loud) : null;
    return {
      beats: beats.length,
      onsets: hits.length,
      matched: deltas.length,
      medianMs: deltas.length ? percentile(deltas, 0.5) : null,
      spreadMs: deltas.length ? percentile(deltas, 0.9) - percentile(deltas, 0.1) : null,
      afterLastOnset:
        lastOnset === null ? null : beats.filter((b) => b > lastOnset + MATCH_MS).length,
      afterQuiet: lastLoud === null ? null : beats.filter((b) => b > lastLoud + MATCH_MS).length,
      afterEnd: track.end === null ? null : beats.filter((b) => b > track.end).length,
      types: [...track.types],
    };
  });
}

function readJsonl(file) {
  if (!fs.existsSync(file)) return [];
  return fs
    .readFileSync(file, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => JSON.parse(l));
}

function table(rows) {
  const cell = (v) => (v === null || v === undefined ? "-" : String(v));
  const head = [
    "track",
    "beats",
    "onsets",
    "matched",
    "median ms",
    "spread ms",
    "after last onset",
    "after quiet",
    "after end",
    "types",
  ];
  const lines = [head.join(" | ")];
  rows.forEach((r, i) =>
    lines.push(
      [
        i + 1,
        r.beats,
        r.onsets,
        r.matched,
        cell(r.medianMs),
        cell(r.spreadMs),
        cell(r.afterLastOnset),
        cell(r.afterQuiet),
        cell(r.afterEnd),
        r.types.join(",") || "none",
      ].join(" | ")
    )
  );
  return lines.join("\n");
}

if (require.main === module) {
  const dir = process.argv[2];
  if (!dir) {
    console.error("usage: node scripts/viz/analyze.js <recording-dir>");
    process.exit(2);
  }
  const events = readJsonl(path.join(dir, "events.jsonl"));
  const chunks = readJsonl(path.join(dir, "chunks.jsonl"));
  const pcmFile = path.join(dir, "pcm.raw");
  const pcm = fs.existsSync(pcmFile) ? fs.readFileSync(pcmFile) : Buffer.alloc(0);
  console.log(table(analyze({ events, chunks, pcm })));
}

module.exports = { analyze, table };
