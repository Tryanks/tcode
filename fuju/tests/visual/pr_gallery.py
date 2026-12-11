"""Prepare a GitHub PR that displays every captured frame at its original resolution."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import tempfile

from PIL import Image, ImageChops

from gallery import SURFACES, SURFACE_ROUTES


def frame_pair(root, key, stats):
    surface, theme, route = key.split("/")
    frames = []
    for side, field in (("gpui", "reference_sha256"), ("fuju", "actual_sha256")):
        file = root / surface / theme / side / f"{route}.png"
        with file.open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != stats[field]:
                raise ValueError(f"Frame changed since measurement: {file}")
        with Image.open(file) as image:
            if list(image.size) != stats["size"]:
                raise ValueError(f"Wrong viewport: {file}")
            frames.append(image.convert("RGB"))
    return frames


def render(root):
    metrics = json.loads((root / "metrics.json").read_text())
    receipts = json.loads((root / "provenance.json").read_text())
    if set(metrics) != set(receipts):
        raise ValueError("The metrics must include every recorded pair")
    pages = {}
    for key, stats in metrics.items():
        surface, theme, route = key.split("/")
        if theme not in ("light", "dark"):
            raise ValueError(key)
        pages.setdefault((surface, route), {})[theme] = stats
    index = {}
    for (surface, route), themes in sorted(pages.items()):
        rows = []
        for theme in ("light", "dark"):
            if theme in themes:
                rows.append((theme, frame_pair(root, f"{surface}/{theme}/{route}", themes[theme])))
        width = max(pair[0].width for _, pair in rows)
        canvas = Image.new("RGB", (2 * width, sum(pair[0].height for _, pair in rows)), "white")
        top = 0
        for _, pair in rows:
            for column, frame in enumerate(pair):
                canvas.paste(frame, (column * width, top))
            top += pair[0].height
        output = root / "pr-images" / surface / f"{route}.webp"
        output.parent.mkdir(exist_ok=True, parents=True)
        def same_pixels(file):
            with Image.open(file) as checked:
                return checked.size == canvas.size and not ImageChops.difference(canvas, checked.convert("RGB")).getbbox()

        if not output.exists() or not same_pixels(output):
            # A staged comparison can share immutable files with a previously published gallery.
            # Replace this path only after its new image has been decoded and compared.
            with tempfile.TemporaryDirectory(dir=output.parent) as temporary:
                updated = Path(temporary) / "comparison.webp"
                canvas.save(updated, lossless=True, method=1)
                if not same_pixels(updated):
                    raise ValueError(f"Lossy comparison image: {output}")
                updated.replace(output)
        path = output.relative_to(root).as_posix()
        index[f"{surface}/{route}"] = {"path": path, "themes": [theme for theme, _ in rows],
                                         "sha256": hashlib.sha256(output.read_bytes()).hexdigest()}
    (root / "pr-images" / "index.json").write_text(json.dumps(index, sort_keys=True, indent=2) + "\n")


def write_body(root, repository, revision, checks):
    if not re.fullmatch(r"[a-zA-Z0-9_.-]+/[a-zA-Z0-9_.-]+", repository) or not re.fullmatch(r"[a-f0-9]{40}", revision):
        raise ValueError("Supply a GitHub owner/repository and the full capture commit")
    index = json.loads((root / "pr-images" / "index.json").read_text())
    metrics = json.loads((root / "metrics.json").read_text())
    prefix = f"https://raw.githubusercontent.com/{repository}/{revision}/docs/fuju-comparison"
    tree = f"https://github.com/{repository}/blob/{revision}/docs/fuju-comparison"
    exact = sum(result["different_pixels"] == 0 for result in metrics.values())
    largest = max(result["different_percent"] for result in metrics.values())
    lines = ["## GUI migration", "",
             "Desktop, mobile and Web use Fuju. The Rust host continues to provide sessions, storage, Git and terminals.", "",
             "## Screenshot comparison", "",
             f"{len(metrics)} matched state and theme pairs. GPUI is on the left and Fuju on the right. "
             "Where both themes have been captured, light appears above dark. Each image contains the original full-resolution pixels.", "",
             f"{exact} pairs have identical RGB pixels. The largest changed-pixel fraction is {largest:.2f}%.", "",
             f"[Full-size PNGs and measurements]({tree}/gallery.md) · [Capture records]({tree}/provenance.json) · "
             f"[Interaction inventory]({tree}/interaction-coverage.md)", "", "## Verification", "", checks.read_text().strip(), ""]
    seen = set()
    for surface, name in SURFACES.items():
        groups = SURFACE_ROUTES[surface]
        titles = {key: title for states in groups.values() for key, title in states.items()}
        frames = [(key.split("/", 1)[1], value) for key, value in index.items() if key.startswith(surface + "/")]
        if not frames:
            continue
        lines.extend([f"<details><summary>{name} ({len(frames)} views)</summary>", ""])
        for route, row in frames:
            image = root / row["path"]
            if hashlib.sha256(image.read_bytes()).hexdigest() != row["sha256"]:
                raise ValueError(f"Changed comparison: {image}")
            for theme in row["themes"]:
                seen.add(f"{surface}/{theme}/{route}")
            title = titles.get(route, route.replace("-", " ").capitalize())
            themes = " then ".join(row["themes"])
            lines += [f"**{title}** · {themes}", "", f"![{title}]({prefix}/{row['path']})", ""]
        lines.extend(["</details>", ""])
    if seen != set(metrics):
        raise ValueError("Missing pairs in the PR body")
    body = "\n".join(lines).rstrip() + "\n"
    if len(body) > 65536:
        raise ValueError("GitHub PR body exceeds the 65,536 character limit")
    (root / "pull-request.md").write_text(body)
    print(f"{len(index)} lossless comparison images, {len(metrics)} pairs, {len(body)} PR characters")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path)
    action = parser.add_subparsers(dest="action", required=True)
    action.add_parser("render")
    body = action.add_parser("body")
    body.add_argument("--repository", required=True)
    body.add_argument("--commit", required=True)
    body.add_argument("--checks", type=Path, required=True)
    args = parser.parse_args()
    if args.action == "render":
        render(args.root)
    else:
        write_body(args.root, args.repository, args.commit, args.checks)


if __name__ == "__main__":
    main()
