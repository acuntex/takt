#!/usr/bin/env python3
"""Measures how close the room's dither brings a gradient to the ramp it stands for.

Usage (needs a host with GL; see docs/viz-harness.md, "What the dither does to a gradient"):

    TAKT_GRADIENT_TEST=1 TAKT_DITHER=<mode> TAKT_SHOT=/path/<mode>.png ./app/target/release/takt-app
    python3 scripts/dither-ramp.py /path/off.png /path/pixel.png /path/block.png

Per shot it prints the RMS distance, in levels of 255, between the mean of every column of the
dithered half (the top 540 rows) and the ideal ramp, per channel and over all three. Rounding alone
(`off`) is about 0.29; a dither that works is well below it.
"""
import importlib.util
import os
import sys

WIDTH, HEIGHT = 1920, 1080
# The strip of art::gradient_strip(12).
FROM, TO, STEPS = (11.0, 13.0, 18.0), (23.0, 22.0, 28.0), 12


def read_png(path):
    here = os.path.dirname(os.path.abspath(__file__))
    spec = importlib.util.spec_from_file_location("splash", os.path.join(here, "app-splash.py"))
    splash = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(splash)
    return splash.read_png(path)


def ideal(x):
    """Column x of the room before noise and rounding: the strip as GL_LINEAR with clamping
    stretches it, then the floor (dither::floor)."""
    strip = [[round(f + (t - f) * k / (STEPS - 1)) for f, t in zip(FROM, TO)] for k in range(STEPS)]
    p = min(max((x + 0.5) / WIDTH * STEPS - 0.5, 0.0), STEPS - 1.0)
    k = min(int(p), STEPS - 2)
    c = [a + (b - a) * (p - k) for a, b in zip(strip[k], strip[k + 1])]
    m = max(c)
    g = 16.0 if m <= 12.0 else (m + (20.0 - m) ** 2 / 16.0 if m < 20.0 else m)
    return [v * g / m for v in c]


def distance(path):
    width, height, channels, rows = read_png(path)
    if (width, height) != (WIDTH, HEIGHT):
        sys.exit(f"{path}: the shot must be {WIDTH} x {HEIGHT}, not {width} x {height}")
    half = rows[: HEIGHT // 2]
    squares = [0.0, 0.0, 0.0]
    for x in range(WIDTH):
        want = ideal(x)
        for c in range(3):
            mean = sum(row[x * channels + c] for row in half) / len(half)
            squares[c] += (mean - want[c]) ** 2
    per = [(s / WIDTH) ** 0.5 for s in squares]
    return per, (sum(squares) / (3 * WIDTH)) ** 0.5


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    for path in sys.argv[1:]:
        (r, g, b), total = distance(path)
        print(f"{path}: r {r:.3f} g {g:.3f} b {b:.3f} all {total:.3f}")


if __name__ == "__main__":
    main()
