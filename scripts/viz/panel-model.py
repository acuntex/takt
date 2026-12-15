#!/usr/bin/env python3
"""Models what a TV may do to the room's dither after the app's framebuffer.

Usage (the shots are the gradient test of docs/viz-harness.md, "What the dither does to a gradient"):

    python3 scripts/viz/panel-model.py /path/off.png /path/pixel.png /path/block.png

Each shot's dithered half (the top 540 rows) goes through four downstream stages, and per stage the
script prints the ripple: the distance, in levels of 255, between the mean of every column and the
ideal ramp, as a moving mean over 16 columns (a contour is wide, the grain of the noise is not),
peak to peak, for the worst of the three channels. Rounding alone is about 0.9; a dither that
survives the stage stays well below it.

    none     the shot as it is
    limited  full to limited range (16 to 235), rounded, and back
    smooth   the mean of a 9x9 box, rounded
    quant4   rounded to steps of 4 levels (6 bits)
"""
import importlib.util
import os
import sys

BOX = 9
# The columns one value of the ripple is the mean of.
WINDOW = 16


def load_ramp():
    here = os.path.dirname(os.path.abspath(__file__))
    path = os.path.join(here, os.pardir, "dither-ramp.py")
    spec = importlib.util.spec_from_file_location("dither_ramp", path)
    ramp = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(ramp)
    return ramp


def box_sums(values, reach):
    """Per index, the sum of the values from `reach` before to `reach` after, the ends clamped."""
    last = len(values) - 1
    total = sum(values[min(max(i, 0), last)] for i in range(-reach, reach + 1))
    sums = [total]
    for i in range(1, len(values)):
        total += values[min(i + reach, last)] - values[max(i - reach - 1, 0)]
        sums.append(total)
    return sums


def nearest(value):
    """The whole level nearest to a value that is not negative, halves up."""
    return int(value + 0.5)


def smooth(plane):
    """The plane (rows of one channel) as a 9x9 box mean leaves it, rounded to whole levels."""
    reach = BOX // 2
    across = [box_sums(row, reach) for row in plane]
    down = [box_sums(column, reach) for column in zip(*across)]
    return [[nearest(column[y] / (BOX * BOX)) for column in down] for y in range(len(plane))]


def limited(value):
    return (nearest(16 + value * 219 / 255) - 16) * 255 / 219


def quant4(value):
    return nearest(value / 4) * 4


def staged(plane, stage):
    if stage == "none":
        return plane
    if stage == "smooth":
        return smooth(plane)
    table = [limited(v) if stage == "limited" else quant4(v) for v in range(256)]
    return [[table[v] for v in row] for row in plane]


STAGES = ("none", "limited", "smooth", "quant4")


def ripples(path, ramp):
    width, height, channels, rows = ramp.read_png(path)
    if (width, height) != (ramp.WIDTH, ramp.HEIGHT):
        sys.exit(f"{path}: the shot must be {ramp.WIDTH} x {ramp.HEIGHT}, not {width} x {height}")
    half = rows[: height // 2]
    want = [ramp.ideal(x) for x in range(width)]
    worst = dict.fromkeys(STAGES, 0.0)
    for c in range(3):
        plane = [list(row[c::channels]) for row in half]
        for stage in STAGES:
            columns = zip(*staged(plane, stage))
            off = [sum(column) / len(half) - want[x][c] for x, column in enumerate(columns)]
            total = sum(off[:WINDOW])
            low = high = total
            for x in range(WINDOW, width):
                total += off[x] - off[x - WINDOW]
                low, high = min(low, total), max(high, total)
            worst[stage] = max(worst[stage], (high - low) / WINDOW)
    return worst


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    ramp = load_ramp()
    for path in sys.argv[1:]:
        worst = ripples(path, ramp)
        print(f"{path}: " + " ".join(f"{stage} {worst[stage]:.2f}" for stage in STAGES))


if __name__ == "__main__":
    main()
