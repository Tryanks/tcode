"""Arrange the gallery's comparison sheets for GitHub's pull request form."""

import argparse
import math
from pathlib import Path

from PIL import Image

from gallery import SURFACES


def build(root):
    output = root / "review-sheets"
    output.mkdir(exist_ok=True)
    for surface in SURFACES:
        for theme in ("light", "dark"):
            name = f"{surface}-{theme}"
            sheets = sorted((root / "contact-sheets").glob(f"{name}-*.jpg"))
            if not sheets:
                continue
            columns = math.ceil(math.sqrt(len(sheets)))
            rows = [sheets[i:i + columns] for i in range(0, len(sheets), columns)]
            sizes = {}
            for path in sheets:
                with Image.open(path) as image:
                    sizes[path] = image.size
            gap = 12
            width = max(sum(sizes[p][0] for p in row) + gap * (len(row) - 1) for row in rows)
            heights = [max(sizes[p][1] for p in row) for row in rows]
            canvas = Image.new("RGB", (width, sum(heights) + gap * (len(rows) - 1)), "white")
            y = 0
            for row, height in zip(rows, heights):
                x = 0
                for path in row:
                    with Image.open(path) as image:
                        canvas.paste(image, (x, y))
                    x += sizes[path][0] + gap
                y += height + gap
            canvas.save(output / f"{name}.webp", lossless=True, method=2)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("root", type=Path)
    build(cli.parse_args().root)
