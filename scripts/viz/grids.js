#!/usr/bin/env node
// Host harness: is a beat grid that disagrees with Music Assistant's a syncopation lock (the
// estimator sits on strong off-beat energy) or Music Assistant's dating (its beats are the ones
// off)? Per track it prints the contrast (energy on the grid over energy half a period away) of
// three grids over the stretch where the estimator is locked: the estimator's, Music Assistant's
// minus the output delay, and the estimator's shifted half a period, on the onset-strength curve of
// the whole flux and of the low band alone.
//   node scripts/viz/grids.js <recording-dir> <pulse.txt> <flux.txt> [track]
"use strict";
const fs = require("fs");
const path = require("path");
const { tracksOf, readJsonl, percentile } = require("./analyze");

const RATE = 48000;
const FRAME = 4;
const HOP = 512;
const MA_DELAY_MS = 26;

function byteTime(chunks, b) {
  let lo = 0;
  let hi = chunks.length - 1;
  while (lo < hi) {
    const mid = (lo + hi) >> 1;
    if (chunks[mid].bytes >= b) hi = mid;
    else lo = mid + 1;
  }
  const c = chunks[lo];
  return c.t - ((c.bytes - b) / (RATE * FRAME)) * 1000;
}

// The onset-strength curve: [time in s, value] per hop, the flux minus its 0.5 s mean, half-wave.
function curveOf(chunks, flux, pick) {
  const out = [];
  const win = [];
  let sum = 0;
  for (const f of flux) {
    const v = pick(f);
    win.push(v);
    sum += v;
    if (win.length > 47) sum -= win.shift();
    out.push([byteTime(chunks, f.at * FRAME) / 1000, Math.max(0, v - sum / win.length)]);
  }
  return out;
}

// Mean of the curve (largest of the hop and its neighbours) at `times`.
function meanAt(curve, times) {
  const dt = HOP / RATE;
  const t0 = curve[0][0];
  let total = 0;
  let n = 0;
  for (const t of times) {
    const i = Math.round((t - t0) / dt);
    if (i < 1 || i + 1 >= curve.length) continue;
    total += Math.max(curve[i - 1][1], curve[i][1], curve[i + 1][1]);
    n++;
  }
  return n ? total / n : 0;
}

function contrast(curve, beats, period, from, to) {
  const on = beats.filter((b) => b >= from && b <= to);
  const off = on.map((b) => b + period / 2);
  const mean = curve.reduce((a, c) => a + c[1], 0) / curve.length;
  return meanAt(curve, on) / (meanAt(curve, off) + 0.05 * mean);
}

function run(dir, pulseFile, fluxFile, only) {
  const events = readJsonl(path.join(dir, "events.jsonl"));
  const chunks = readJsonl(path.join(dir, "chunks.jsonl"));
  const flux = fs
    .readFileSync(fluxFile, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [at, low, mid, high] = l.split(" ").map(Number);
      return { at, low, mid, high };
    });
  const states = fs
    .readFileSync(pulseFile, "utf8")
    .split("\n")
    .filter(Boolean)
    .map((l) => {
      const [centre, next, period, , locked] = l.split(" ");
      return {
        t: byteTime(chunks, Number(centre) * FRAME) / 1000,
        beat: byteTime(chunks, Number(next) * FRAME) / 1000,
        period: Number(period),
        locked: locked === "true",
      };
    });
  const all = curveOf(chunks, flux, (f) => f.low + f.mid + f.high);
  const low = curveOf(chunks, flux, (f) => f.low);
  const list = tracksOf(events);
  list.forEach((track, i) => {
    if (only && String(i + 1) !== only) return;
    const until = i + 1 < list.length ? list[i + 1].start / 1000 : Infinity;
    const start = track.start / 1000;
    const beats = track.beats.map((b) => b / 1000 - MA_DELAY_MS / 1000).sort((a, b) => a - b);
    const mine = states.filter((s) => s.locked && s.t >= start && s.t < until);
    if (beats.length < 16 || mine.length < 8) return;
    const from = mine[0].t;
    const to = mine[mine.length - 1].t;
    const period = percentile(
      mine.map((s) => s.period),
      0.5
    );
    // The estimator's grid: the median offset of its predicted beats on the period.
    const offs = mine.map((s) => ((s.beat % period) + period) % period);
    const ref = offs[0];
    const rel = offs.map((o) => ((o - ref + period * 1.5) % period) - period / 2);
    const phase = ref + percentile(rel, 0.5);
    const grid = [];
    for (let t = from - (from % period) + phase - period; t < to + period; t += period)
      grid.push(t);
    const shifted = grid.map((t) => t + period / 2);
    const maGrid = beats.filter((b) => b >= from && b <= to);
    // Where the MA beat falls against the estimator's grid, in ms.
    const lag = maGrid.map((b) => ((((b - phase) % period) + period * 1.5) % period) - period / 2);
    const row = (name, g, curve) =>
      console.log(`${name.padEnd(28)} ${contrast(curve, g, period, from, to).toFixed(2)}`);
    console.log(
      `track ${i + 1}: period ${period.toFixed(3)} s, locked ${from.toFixed(0)}..${to.toFixed(0)} s, MA beat vs estimator grid median ${(percentile(lag, 0.5) * 1000).toFixed(0)} ms`
    );
    for (const [label, curve] of [
      ["all bands", all],
      ["low band", low],
    ]) {
      console.log(` ${label}`);
      row("  estimator grid", grid, curve);
      row("  MA minus output delay", maGrid, curve);
      row("  estimator + half period", shifted, curve);
    }
  });
}

if (require.main === module) {
  if (process.argv.length < 5) {
    console.error(
      "usage: node scripts/viz/grids.js <recording-dir> <pulse.txt> <flux.txt> [track]"
    );
    process.exit(2);
  }
  run(process.argv[2], process.argv[3], process.argv[4], process.argv[5]);
}
