"""Compare equal-sized native frames without scaling, masking or updating references."""

import argparse
import hashlib
import json
from pathlib import Path

from PIL import Image, ImageChops


def sha256(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def compare(expected, actual, difference=None):
    with Image.open(expected) as left, Image.open(actual) as right:
        if left.size != right.size:
            raise ValueError(f"{expected.name}: original {left.size} / candidate {right.size}")
        delta = ImageChops.difference(left.convert("RGB"), right.convert("RGB"))
        red, green, blue = delta.split()
        maximum = ImageChops.lighter(ImageChops.lighter(red, green), blue)
        unchanged = maximum.histogram()[0]
        pixels = delta.width * delta.height
        error = sum((index % 256) * count for index, count in enumerate(delta.histogram()))
        if difference:
            # Brighter differences help locate even a small color error; the numbers use raw delta.
            delta.point(lambda value: min(255, value * 4)).save(difference)
        return {"size": list(left.size), "different_pixels": pixels - unchanged, "total_pixels": pixels,
                "different_percent": round(100 * (pixels - unchanged) / pixels, 4),
                "mean_absolute_channel_error": round(error / (3 * pixels), 4),
                "reference_sha256": sha256(expected), "actual_sha256": sha256(actual)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--actual", type=Path, required=True)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--require-identical", action="store_true")
    options = parser.parse_args()
    options.output.mkdir(parents=True, exist_ok=False)
    results = {}
    names = {p.stem for p in options.reference.glob("*.png") if not p.name.startswith(".")}
    names.update(p.stem for p in options.actual.glob("*.png") if not p.name.startswith("."))
    missing = False
    for name in sorted(names):
        reference, actual = (root / (name + ".png") for root in (options.reference, options.actual))
        if reference.is_file() and actual.is_file():
            results[name] = compare(reference, actual, options.output / (name + "-delta.png"))
        else:
            missing = True
            results[name] = {"missing": "reference" if not reference.is_file() else "candidate"}
    (options.output / "comparison.json").write_text(json.dumps(results, indent=2) + "\n")
    if not results:
        parser.error("neither directory contains native screenshots")
    if missing or options.require_identical and any(row["different_pixels"] > 0 for row in results.values()):
        raise SystemExit(1)


if __name__ == "__main__":
    main()
