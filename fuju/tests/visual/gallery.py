"""Build a review gallery from the unmodified GPUI and Fuju screenshot directories."""

import argparse
import json
from pathlib import Path

from PIL import Image, ImageDraw, ImageFont

from compare import compare, sha256


# Each row names a real route or a separately exercisable state of that route.
ROUTES = {
    "Workspace": {
        "chat": "Populated conversation", "chat-linked": "Conversation with linked work", "workspace-activity": "Eight activity cards (1500 × 1000)", "empty": "Existing empty thread", "empty-no-project": "Welcome",
        "draft": "New thread", "question": "Question", "worklog-expanded": "Expanded work log", "queue": "Queued messages", "worklog": "Work log", "approval": "Approval",
        "markdown": "Markdown", "palette": "Command palette", "sidebar-grouped": "Grouped sidebar",
        "sidebar-flat": "Flat sidebar", "sidebar-collapsed": "Collapsed sidebar",
        "sidebar-settled-folded": "Settled threads folded", "sidebar-project-folded": "Project folded",
        "panes-columns": "Split right", "panes-rows": "Split down",
        "composer-models": "Model menu", "composer-permissions": "Permission menu", "project-menu": "Project menu",
    },
    "Machines": {
        "machines": "Machines", "pair": "Pairing form", "machines-saved-group": "Saved two-machine group", "sidebar-machine-group": "Group workspace",
    },
    "Tools": {
        "diff": "Changes", "diff-expanded": "Expanded changes", "git-commit": "Commit dialog", "plan": "Plan", "plan-linked": "Plan with linked work", "diff-linked": "Changes with linked work", "terminal": "Terminal", "agents": "Subagents",
        "pull-requests": "Pull requests", "pull-requests-linked": "Linked pull requests", "pull-request-detail": "Pull request detail", "preview": "Preview",
    },
    "Settings": {
        "settings-general": "General", "settings-remote": "Remote", "settings-spaces": "Shared spaces",
        "settings-group": "Machine group", "settings-traverse": "Traverse", "settings-threads": "Threads",
        "settings-project-thread-rules": "Project thread rules", "settings-control": "Control",
        "settings-collaboration": "Collaboration", "settings-harnesses": "Harnesses",
        "settings-harness-install": "Harness installation", "settings-harness-account": "Harness account", "settings-acp-marketplace": "ACP marketplace",
        "settings-git-platforms": "Git platforms", "settings-git-host": "Connect a Git host", "settings-host-managed": "Paused Forgejo host", "settings-add-git-platform": "Add Git platform",
        "settings-usage": "Usage", "settings-plugins": "Plugins", "settings-archived": "Archived threads",
        "settings-new-collaboration": "New collaboration", "settings-edit-collaboration": "Edit a collaboration",
        "settings-model-guide": "Collaboration model guide", "settings-browse-plugins": "Plugin catalog",
        "settings-acp-custom": "Custom ACP harness", "settings-computer-use": "Computer use", "settings-preview": "Preview", "settings-maintenance": "Maintenance",
    },
    "Dialogs": {
        "migration-progress": "Legacy migration in progress", "migration-failure": "Legacy migration failure",
        "archive-confirmation": "Archive confirmation", "settings-restore-confirmation": "Restore defaults confirmation",
    },
}
MOBILE_ROUTES = {
    "Mobile navigation": {
        "machines": "Machines", "pair": "Pair", "compact-machines-saved-group": "Saved machine group",
        "compact-sidebar-machine-group": "Machine group workspace", "threads": "Grouped threads",
        "threads-flat": "Flat threads", "chat": "Thread", "panel": "Panel",
        "pull-request-detail": "Pull request detail", "settings": "Settings",
        "arrange-menu": "Thread context menu", "arrange": "Arrange threads",
    },
    "Settings": {
        **{name: ROUTES["Settings"][name] for name in (
            "settings-general", "settings-threads", "settings-control", "settings-collaboration",
            "settings-harnesses", "settings-git-platforms", "settings-usage", "settings-plugins",
            "settings-archived", "settings-computer-use", "settings-maintenance",
        )},
        "settings-thread-rules": "Project thread rules", "settings-source-control-host": "Git platform",
        "settings-harness-detail": "Harness account",
        "settings-plugins-harness": "Claude Code plugin settings",
    },
}
WEB_ROUTES = {"Browser routes": {
    "browser-sign-in": "Sign in to the host", "web-narrow-workspace": "Workspace", "web-narrow-thread": "Thread",
    "web-narrow-settings": "Settings", "web-narrow-palette": "Command palette", "web-narrow-diff": "Changes",
    "web-narrow-plan": "Plan", "web-narrow-pull-requests": "Pull requests",
    "web-narrow-terminal": "Terminal",
}}
SURFACES = {"linux-x11": "Linux desktop", "linux-compact": "Linux compact window", "mobile-web": "Mobile web", "desktop-web": "Desktop web",
            "linux-wayland": "Linux Wayland desktop"}
SURFACE_ROUTES = {"linux-x11": ROUTES, "linux-compact": MOBILE_ROUTES, "mobile-web": WEB_ROUTES, "desktop-web": {"Browser routes": {"browser-sign-in": "Sign in to the host"}},
                  "linux-wayland": {"Tools": {"preview": "Preview"}}}


def sheet(root, surface, theme, section, pairs, number):
    target = root / "contact-sheets" / f"{surface}-{theme}-{section.lower().replace(' ', '-')}-{number}.jpg"
    target.parent.mkdir(exist_ok=True)
    width, height = (348, 208) if surface in ("linux-x11", "linux-wayland", "desktop-web") else (252, 545)
    gap, margin = 8, 12
    font = ImageFont.load_default(size=15)
    canvas = Image.new("RGB", (2 * width + 3 * margin, len(pairs) * (height + 24 + gap) + 32), "white")
    draw = ImageDraw.Draw(canvas)
    draw.text((margin, 5), "Original (GPUI)", font=font, fill="black")
    draw.text((2 * margin + width, 5), "Fuju", font=font, fill="black")
    for row, (key, title) in enumerate(pairs):
        y = 28 + (height + 24 + gap) * row
        draw.text((margin, y), title, font=font, fill="black")
        for col, side in enumerate(("gpui", "fuju")):
            path = root / surface / theme / side / (key + ".png")
            with Image.open(path) as frame:
                image = frame.convert("RGB")
                image.thumbnail((width, height), Image.Resampling.LANCZOS)
                canvas.paste(image, (margin + (width + margin) * col, y + 21))
    canvas.save(target, quality=84, optimize=True)
    return target.relative_to(root).as_posix()


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("root", type=Path)
    cli.add_argument("--require-complete", action="store_true", help="fail if a named state is missing either frame")
    cli.add_argument("--require-identical", action="store_true",
                     help="require every named screenshot pair and fail on any differing RGB pixel")
    args = cli.parse_args()
    root = args.root.resolve()
    provenance = json.loads((root / "provenance.json").read_text())
    if args.require_complete or args.require_identical:
        missing = []
        for surface, groups in SURFACE_ROUTES.items():
            if surface == "linux-wayland" and not args.require_identical and not (root / surface).exists():
                continue
            for theme in ("light", "dark"):
                for states in groups.values():
                    for route in states:
                        for side in ("gpui", "fuju"):
                            frame = Path(surface) / theme / side / (route + ".png")
                            if not (root / frame).is_file():
                                missing.append(frame.as_posix())
        if missing:
            raise SystemExit("Missing required screenshots:\n" + "\n".join(missing))
    current_sheets = set()
    coverage = []
    metrics, index, complete, incomplete = {}, [], 0, 0
    for surface, name in SURFACES.items():
        source = root / surface
        if not source.is_dir():
            continue
        index += [f"## {name}", ""]
        for theme in ("light", "dark"):
            folder = source / theme
            if not folder.is_dir():
                continue
            expected = SURFACE_ROUTES[surface]
            observed = {path.stem for path in folder.glob("*/*.png")}
            extra = observed.difference(key for routes in expected.values() for key in routes)
            categories = dict(expected)
            if extra:
                categories["Additional states"] = {key: key.replace("-", " ").capitalize() for key in sorted(extra)}
            theme_start = (complete, incomplete)
            index += [f"### {theme.title()}", ""]
            for section, states in categories.items():
                index += [f"#### {section}", ""]
                rows, pairs = [], []
                for key, title in states.items():
                    if "|" in key or "/" in key:
                        raise ValueError(key)
                    before, after = (folder / side / (key + ".png") for side in ("gpui", "fuju"))
                    state_key = f"{surface}/{theme}/{key}"
                    records = provenance.get(state_key, {})
                    for side, path in (("gpui", before), ("fuju", after)):
                        if path.is_file() and records.get(side, {}).get("image_sha256") != sha256(path):
                            raise ValueError(f"capture digest disagrees with its provenance: {path}")
                    if before.exists() and after.exists():
                        for field in ("geometry", "profile_sha256", "source_sha256", "fontconfig_sha256",
                                      "scale", "dpi", "chromium", "touch", "compositor", "preview_port", "legacy_input_sha256", "review_fixture_sha256"):
                            if records["gpui"].get(field) != records["fuju"].get(field):
                                raise ValueError(f"unmatched {field} for {state_key}")
                        result = compare(before, after)
                        metrics[f"{surface}/{theme}/{key}"] = result
                        error = f"{result['different_percent']:.2f}%"
                        mae = f"{result['mean_absolute_channel_error']:.2f}"
                        pairs.append((key, title))
                        complete += 1
                    else:
                        error = mae = "—"
                        incomplete += 1
                    links = [f"[{side}]({path.relative_to(root).as_posix()})" if path.is_file() else "Missing"
                             for side, path in (("Original", before), ("Fuju", after))]
                    rows.append(f"| {title} | {links[0]} | {links[1]} | {error} | {mae} |")
                for start in range(0, len(pairs), 6):
                    number = start // 6 + 1
                    contact = sheet(root, surface, theme, section, pairs[start:start + 6], number)
                    current_sheets.add(contact)
                    index += [f"[![{section} {number}, {theme}, original and Fuju]({contact})]({contact})", ""]
                index += ["| State | Original | Fuju | Changed pixels | Mean RGB error / 255 |",
                          "| --- | --- | --- | ---: | ---: |", *rows, ""]
            coverage.append((name, theme, complete - theme_start[0], incomplete - theme_start[1]))
    for path in (root / "contact-sheets").glob("*.jpg"):
        if path.relative_to(root).as_posix() not in current_sheets and any(
                path.name.startswith(surface + "-") for surface in SURFACES):
            path.unlink()
    if not metrics:
        raise SystemExit("No verified pairs available")
    (root / "metrics.json").write_text(json.dumps(metrics, indent=2) + "\n")
    exact = sum(result["different_pixels"] == 0 for result in metrics.values())
    changed = [result["different_percent"] for result in metrics.values()]
    paired = "pair has" if complete == 1 else "pairs have"
    summary = [f"{complete} state/theme {paired} both full-size frames. {incomplete} entries in this gallery’s "
               "capture list lack one or both frames. Additional dialogs and conditional views are tracked in the [interaction inventory](interaction-coverage.md). Changed pixels and mean absolute per-channel error "
               "compare the original and Fuju PNGs at their captured size.", "",
               f"{exact} {'pair has' if exact == 1 else 'pairs have'} identical RGB pixels. Across the captured pairs, the fraction of pixel "
               f"locations that differ ranges from {min(changed):.2f}% to {max(changed):.2f}%.", ""]
    summary += [" · ".join(f"[{name}](#{name.lower().replace(' ', '-')})"
                          for surface, name in SURFACES.items() if (root / surface).is_dir()), ""]
    summary += ["| Surface | Theme | Paired states | Awaiting one or both images |",
                "| --- | --- | ---: | ---: |"]
    summary.extend(f"| {name} | {theme} | {paired} | {missing} |"
                   for name, theme, paired, missing in coverage)
    summary += ["", "### Largest measured differences", "",
                "| Surface, theme and state | Original | Fuju | Changed pixels | Mean RGB error / 255 |",
                "| --- | --- | --- | ---: | ---: |"]
    for path, value in sorted(metrics.items(), key=lambda item: -item[1]["mean_absolute_channel_error"])[:5]:
        surface, theme, state = path.split("/")
        prefix = f"{surface}/{theme}"
        summary.append(f"| {SURFACES[surface]}, {theme}, {state} | [Original]({prefix}/gpui/{state}.png) | "
                       f"[Fuju]({prefix}/fuju/{state}.png) | {value['different_percent']:.2f}% | "
                       f"{value['mean_absolute_channel_error']:.2f} |")
    summary.append("")
    (root / "gallery.md").write_text("\n".join(["# Screenshot gallery", "", *summary, *index]).rstrip() + "\n")

    if args.require_identical and (incomplete or exact != complete):
        raise SystemExit(f"{exact}/{complete} complete pairs are pixel-identical, {incomplete} pairs are missing. See gallery.md.")


if __name__ == "__main__":
    main()
