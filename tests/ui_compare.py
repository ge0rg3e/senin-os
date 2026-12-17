"""Compare unscaled Senin QEMU captures with the approved 1600 x 900 references."""

import argparse
from pathlib import Path

from PIL import Image, ImageChops


# Rectangles include live text, photos, controls and overlapping windows.
SCENES = [
    ("MENU", "08 Start", [
        ("Start", 526, 405, 548, 435),
        ("Taskbar", 0, 852, 1600, 48),
    ]),
    ("CAL", "08a Calendar", [("Calendar", 1198, 388, 390, 452)]),
    ("FILES", "06 Senin", [
        ("Files", 46, 82, 849, 557),
        ("Settings", 837, 225, 707, 527),
    ]),
    ("APPS", "07 Senin", [
        ("Terminal", 52, 51, 697, 345),
        ("Editor", 52, 416, 697, 389),
        ("Media", 770, 122, 778, 604),
    ]),
]


def read(path):
    with Image.open(path) as image:
        if image.size != (1600, 900):
            raise ValueError(f"{path} has size {image.size}, expected 1600 x 900")
        return image.convert("RGB")


def measure(area):
    red, green, blue = area.split()
    equal = ImageChops.lighter(red, ImageChops.lighter(green, blue)).histogram()[0]
    count = area.width * area.height
    error = sum((i % 256) * n for i, n in enumerate(area.histogram()))
    return 100 * equal / count, error / (3 * count)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("references", type=Path)
    parser.add_argument("captures", type=Path)
    parser.add_argument("--diff", type=Path, help="directory for absolute RGB differences")
    parser.add_argument("--exact", action="store_true", help="fail if any region differs")
    args = parser.parse_args()
    if args.diff:
        args.diff.mkdir(parents=True, exist_ok=True)
    mismatch = False
    print("Region         Equal RGB      MAE / 255")
    for scene, name, regions in SCENES:
        reference = read(args.references / (name + ".png"))
        capture = read(args.captures / ("studio" + scene + ".png"))
        difference = ImageChops.difference(reference, capture)
        if args.diff:
            difference.save(args.diff / (scene + "-diff.png"))
        for label, x, y, w, h in regions:
            exact, mae = measure(difference.crop((x, y, x + w, y + h)))
            print(f"{label:13} {exact:8.2f}% {mae:12.3f}")
            mismatch |= mae != 0
    return int(args.exact and mismatch)


if __name__ == "__main__":
    raise SystemExit(main())
