"""Add a witnessed, same-fixture GPUI/Fuju capture to the gallery."""

import argparse
import fcntl
import hashlib
import json
import os
import re
import shutil
import tempfile
from pathlib import Path
from urllib.request import urlopen

from PIL import Image

from compare import sha256


MATCH = ("source_sha256", "geometry", "fontconfig_sha256", "scale", "dpi", "chromium", "touch", "compositor", "preview_port",
         "attachment_sha256", "displayed_profile_path", "review_fixture_sha256")
DIGEST_MAPS = {"profile_sha256": "profile_sha256", "legacy_fixture_sha256": "legacy_input_sha256"}
METADATA = (*MATCH, "scene", "fixture_scene", "client_sha256", "executed_image_sha256", "Tcode.dll_sha256",
            "tcode-fuju-host_sha256", "libtcode_wayland_preview.so_sha256", "libtcode_fuju_text.so_sha256", "web_modules_sha256")


def read_capture(directory, side, route, theme):
    environment = json.loads((directory / "environment.json").read_text())
    result = json.loads((directory / "routes.json").read_text()).get(route)
    if environment.get("kind") != side or environment.get("theme") != theme:
        raise ValueError(f"{directory} does not contain the requested {side} {theme} capture")
    if not result or result.get("captured") is not True or not result.get("witness"):
        raise ValueError(f"{directory} has no successful visual witness for {route}")

    frame = directory / (route + ".png")
    with Image.open(frame) as image:
        if list(image.size) != environment["geometry"]:
            raise ValueError(f"Recorded geometry disagrees with {frame}")
    record = {key: environment[key] for key in METADATA if key in environment}
    for raw, name in DIGEST_MAPS.items():
        if raw in environment:
            encoded = json.dumps(environment[raw], sort_keys=True).encode()
            record[name] = hashlib.sha256(encoded).hexdigest()
    if "assembly_sha256" in environment:
        record["Tcode.dll_sha256"] = environment["assembly_sha256"]
    record.update(image_sha256=sha256(frame), witness=result["witness"])
    for field in ("acknowledged", "input"):
        if field in result:
            record[field] = result[field]
    return frame, record


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    for name in ("gpui", "fuju", "gallery"):
        cli.add_argument("--" + name, required=True, type=Path)
    cli.add_argument("--route", required=True)
    cli.add_argument("--name", help="gallery label for a separate scenario using the same route")
    cli.add_argument("--theme", choices=("light", "dark"), required=True)
    cli.add_argument("--surface", choices=("linux-x11", "linux-compact", "mobile-web", "desktop-web", "linux-wayland"), required=True)
    cli.add_argument("--supersede-reference", nargs=2, metavar=("PREVIOUS_SHA256", "PINNED_RAW_URL"),
                     help="replace a mistimed original after verifying its immutable public copy")
    cli.add_argument("--reference-reason", help="explain which reference state was corrected")
    args = cli.parse_args()
    if bool(args.supersede_reference) != bool(args.reference_reason and args.reference_reason.strip()):
        cli.error("--supersede-reference and --reference-reason must be supplied together")
    name = args.name or args.route
    if not all(re.fullmatch("[a-z0-9-]+", item) for item in (args.route, name)):
        cli.error("route names must contain lowercase letters, digits and hyphens")

    images = {side: read_capture(getattr(args, side), side, args.route, args.theme) for side in ("gpui", "fuju")}
    records = {side: record for side, (_, record) in images.items()}
    for field in (*MATCH, *DIGEST_MAPS.values()):
        if records["gpui"].get(field) != records["fuju"].get(field):
            cli.error(f"the two captures have different {field}")
    if not all(records["gpui"].get(field) for field in ("source_sha256", "profile_sha256", "geometry")):
        cli.error("the capture is missing its fixture fingerprint or viewport")

    root = args.gallery.resolve()
    root.mkdir(exist_ok=True, parents=True)
    key = "/".join((args.surface, args.theme, name))
    manifest = root / "provenance.json"
    # Lock the directory: there is no extra file to commit, and replacing the manifest is safe.
    lock = os.open(root, os.O_RDONLY)
    try:
        fcntl.flock(lock, fcntl.LOCK_EX)
        provenance = json.loads(manifest.read_text()) if manifest.exists() else {}
        for side, (frame, record) in images.items():
            target = root / args.surface / args.theme / side / (name + ".png")
            previous = provenance.get(key, {}).get(side, {})
            if side == "gpui" and previous.get("image_sha256") not in (None, record["image_sha256"]) and not target.exists():
                cli.error(f"the frozen original for {key} is missing from the gallery")
            if side == "gpui" and target.exists() and sha256(target) != record["image_sha256"]:
                if not args.supersede_reference:
                    cli.error(f"the original is already frozen for {key}; use a separate scenario name")
                old_hash, old_url = args.supersede_reference
                if not re.fullmatch(r"[a-f0-9]{64}", old_hash) or previous.get("image_sha256") != old_hash or sha256(target) != old_hash:
                    cli.error("the specified previous SHA does not match the archived reference and manifest")
                raw_path = "docs/fuju-comparison/" + target.relative_to(root).as_posix()
                if not re.fullmatch(r"https://raw\.githubusercontent\.com/[\w.-]+/[\w.-]+/[a-f0-9]{40}/" + re.escape(raw_path), old_url):
                    cli.error("the old reference must have a GitHub URL pinned to a complete commit at the same gallery path")
                fields = (*METADATA, *DIGEST_MAPS.values())
                if not previous.get("client_sha256") or any(previous.get(field) != record.get(field) for field in fields):
                    cli.error("a corrected reference must use the same original binary, fixture and capture environment")
                with urlopen(old_url, timeout=15) as response:
                    if hashlib.file_digest(response, "sha256").hexdigest() != old_hash:
                        cli.error("the immutable public PNG does not match the archived reference")
                record["previous_references"] = [*previous.get("previous_references", []), {
                    "image_sha256": old_hash, "url": old_url, "reason": args.reference_reason,
                }]
            elif side == "gpui" and previous.get("image_sha256") == record["image_sha256"] and previous.get("previous_references"):
                record["previous_references"] = previous["previous_references"]
            target.parent.mkdir(exist_ok=True, parents=True)
            if not target.exists() or sha256(target) != record["image_sha256"]:
                with tempfile.NamedTemporaryFile(dir=target.parent, delete=False) as temp:
                    temporary = Path(temp.name)
                    with frame.open("rb") as source:
                        shutil.copyfileobj(source, temp)
                temporary.replace(target)
        previous = provenance.get(key, {})
        for side, record in records.items():
            if previous.get(side, {}).get("image_sha256") == record["image_sha256"]:
                records[side] = {**previous[side], **record}
        provenance[key] = records
        with tempfile.NamedTemporaryFile(mode="w", dir=root, delete=False) as temp:
            json.dump(provenance, temp, indent=2, sort_keys=True)
            temp.write("\n")
        Path(temp.name).replace(manifest)
    finally:
        os.close(lock)


if __name__ == "__main__":
    main()
