#!/usr/bin/env node
// Tests the judgement of scripts/picture-test.js; no app and no GL needed.
"use strict";
const assert = require("assert");
const zlib = require("zlib");
const { decode, judge, WIDTH, HEIGHT, MAX_COLOURS } = require("./picture-test");

// A picture whose pixel n has the colour `colour(n)` as 0xRRGGBB.
function picture(colour, width = WIDTH, height = HEIGHT) {
  const pixels = Buffer.alloc(width * height * 3);
  for (let n = 0; n < width * height; n++) pixels.writeUIntBE(colour(n), n * 3, 3);
  return { width, height, channels: 3, pixels };
}

assert.match(judge(picture(() => 0x102030)), /empty/);
assert.match(judge(picture((n) => n % (MAX_COLOURS + 1))), /colours/);
assert.strictEqual(judge(picture((n) => n % MAX_COLOURS)), null);
assert.strictEqual(judge(picture((n) => n % 2)), null);
assert.match(judge(picture((n) => n % 2, 1280, 720)), /size/);

// A PNG of `rows` (RGBA), every row written with the filter `filter`.
function png(width, height, rows, filter) {
  const stride = width * 4;
  const raw = Buffer.alloc((stride + 1) * height);
  for (let y = 0; y < height; y++) {
    raw[y * (stride + 1)] = filter;
    for (let x = 0; x < stride; x++) {
      const left = x >= 4 ? rows[y * stride + x - 4] : 0;
      const up = y ? rows[(y - 1) * stride + x] : 0;
      const corner = x >= 4 && y ? rows[(y - 1) * stride + x - 4] : 0;
      const p = left + up - corner;
      const [a, b, c] = [left, up, corner].map((v) => Math.abs(p - v));
      const paeth = a <= b && a <= c ? left : b <= c ? up : corner;
      const guess = [0, left, up, (left + up) >> 1, paeth][filter];
      raw[y * (stride + 1) + 1 + x] = (rows[y * stride + x] - guess) & 255;
    }
  }
  const chunk = (name, data) => {
    const out = Buffer.alloc(data.length + 12); // the reader does not check the CRC
    out.writeUInt32BE(data.length, 0);
    out.write(name, 4);
    data.copy(out, 8);
    return out;
  };
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 6, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from("89504e470d0a1a0a", "hex"),
    chunk("IHDR", header),
    chunk("IDAT", zlib.deflateSync(raw)),
    chunk("IEND", Buffer.alloc(0)),
  ]);
}

const rows = Buffer.from(Array.from({ length: 5 * 4 * 4 }, (_, i) => (i * 37) % 251));
for (let filter = 0; filter <= 4; filter++) {
  const got = decode(png(5, 4, rows, filter));
  assert.deepStrictEqual([got.width, got.height, got.channels], [5, 4, 4], `filter ${filter}`);
  assert.ok(got.pixels.equals(rows), `filter ${filter}`);
}
assert.throws(() => decode(Buffer.from("not a picture, but long enough to have a header")));

console.log("picture test: judgement and reader ok");
