#!/usr/bin/env python3
"""Writes packaging/splash.png from the app's own frame 0, so the OS splash and the app's first
frame are the same picture by construction.

Usage (needs a host with GL; <repo> is the repository root):

    cd app && cargo build --release --locked
    TAKT_SHOT=/path/splash-0ms.png TAKT_SHOT_SPLASH_MS=0 ./target/release/takt-app
    python3 scripts/app-splash.py /path/splash-0ms.png packaging/splash.png

The picture is the shot with its alpha dropped: 1920 x 1080 RGB. With `--square <side>` the shot is
one of `TAKT_SHOT_ICON=<side>`, and the icon is its top-left square of 4 x <side>, each 4 x 4 block
averaged into one pixel:

    TAKT_SHOT=/path/icon-80.png TAKT_SHOT_ICON=80 ./target/release/takt-app
    python3 scripts/app-splash.py /path/icon-80.png packaging/icon.png --square 80
"""
import struct
import sys
import zlib


def read_png(path):
    data = open(path, "rb").read()[8:]
    pos, idat = 0, b""
    while pos < len(data):
        (length,) = struct.unpack(">I", data[pos : pos + 4])
        kind, body = data[pos + 4 : pos + 8], data[pos + 8 : pos + 8 + length]
        if kind == b"IHDR":
            width, height, _depth, colour = struct.unpack(">IIBB", body[:10])
        elif kind == b"IDAT":
            idat += body
        pos += 12 + length
    channels = {2: 3, 6: 4}[colour]
    raw = zlib.decompress(idat)
    stride = width * channels
    rows, prev, at = [], bytearray(stride), 0
    for _ in range(height):
        kind = raw[at]
        line = bytearray(raw[at + 1 : at + 1 + stride])
        at += 1 + stride
        for i in range(stride):
            a = line[i - channels] if i >= channels else 0
            b = prev[i]
            c = prev[i - channels] if i >= channels else 0
            if kind == 1:
                line[i] = (line[i] + a) & 255
            elif kind == 2:
                line[i] = (line[i] + b) & 255
            elif kind == 3:
                line[i] = (line[i] + (a + b) // 2) & 255
            elif kind == 4:
                p = a + b - c
                pa, pb, pc = abs(p - a), abs(p - b), abs(p - c)
                line[i] = (line[i] + (a if pa <= pb and pa <= pc else b if pb <= pc else c)) & 255
        rows.append(line)
        prev = line
    return width, height, channels, rows


def write_png(path, width, height, rows):
    def chunk(kind, body):
        crc = zlib.crc32(kind + body) & 0xFFFFFFFF
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", crc)

    raw = b"".join(b"\x00" + bytes(row) for row in rows)
    png = b"\x89PNG\r\n\x1a\n"
    png += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    png += chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")
    open(path, "wb").write(png)


SUPERSAMPLE = 4


def square(rows, channels, side):
    """The top-left square of SUPERSAMPLE x side, box-filtered down to side x side RGB."""
    n = SUPERSAMPLE
    out = []
    for y in range(side):
        line = bytearray()
        for x in range(side):
            for c in range(3):
                total = sum(
                    rows[y * n + j][(x * n + i) * channels + c] for j in range(n) for i in range(n)
                )
                line.append((total + n * n // 2) // (n * n))
        out.append(line)
    return out


def main():
    source, target = sys.argv[1], sys.argv[2]
    width, height, channels, rows = read_png(source)
    assert (width, height) == (1920, 1080), "the shot must be 1920 x 1080"
    if len(sys.argv) == 5 and sys.argv[3] == "--square":
        side = int(sys.argv[4])
        assert 0 < side * SUPERSAMPLE <= height, "the square must fit in the shot"
        write_png(target, side, side, square(rows, channels, side))
        return
    rgb = []
    for row in rows:
        out = bytearray()
        for x in range(width):
            out += row[x * channels : x * channels + 3]
        rgb.append(out)
    write_png(target, width, height, rgb)


if __name__ == "__main__":
    main()
