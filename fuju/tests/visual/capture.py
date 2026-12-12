"""Prepare one isolated profile, then render either application from an identical copy."""

import argparse
import hashlib
import json
import os
import shutil
import tempfile
from pathlib import Path

from fixture import write_fixture
from native_x11 import open_client, run


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def fingerprints(root):
    return {str(path.relative_to(root)): digest(path) for path in sorted(root.rglob("*")) if path.is_file()}


def isolated_environment(root, profile):
    # Keep toolchain/display configuration without inheriting service credentials or sign-in state.
    allowed = ("PATH", "LD_LIBRARY_PATH", "DOTNET_ROOT", "FONTCONFIG_FILE", "FONTCONFIG_PATH", "XDG_DATA_DIRS",
               "VK_DRIVER_FILES", "VK_ICD_FILENAMES", "LIBGL_ALWAYS_SOFTWARE", "GI_TYPELIB_PATH",
               "SSL_CERT_FILE", "LANG", "WEBKIT_FORCE_SANDBOX")
    env = {name: os.environ[name] for name in allowed if name in os.environ}
    # Tools required by the two clients are available here; omit signed-in provider CLIs
    # and the user-level configuration they can discover through their executable paths.
    bins = {str(Path(command).parent) for tool in ("Xvfb", "xdotool", "dotnet")
            if (command := shutil.which(tool))}
    env["PATH"] = os.pathsep.join([*sorted(bins), "/usr/bin", "/bin"])
    for name in ("HOME", "XDG_CONFIG_HOME", "XDG_DATA_HOME", "XDG_RUNTIME_DIR", "XDG_CACHE_HOME",
                 "XDG_STATE_HOME", "DOTNET_CLI_HOME"):
        path = root / name.lower()
        path.mkdir(mode=0o700)
        env[name] = str(path)
    env.update(TCODE_DATA_DIR=str(profile), LANG="C.UTF-8", LC_ALL="C.UTF-8", TZ="UTC",
               HOSTNAME="fixture-desktop", OMP_THREAD_LIMIT="1", LP_NUM_THREADS="2", TERM="dumb", GIT_CONFIG_NOSYSTEM="1", SHELL="/bin/bash")
    prompt = "PS1='tcode-visual-terminal$ '\n"
    home = Path(env["HOME"])
    (home / ".bashrc").write_text(prompt)
    (home / ".bash_profile").write_text(prompt)
    return env


def prepare(args):
    root = args.seed.resolve()
    root.mkdir(parents=True, exist_ok=False)
    project = root / "Field Notes"
    project.mkdir()
    with tempfile.TemporaryDirectory() as temp:
        env = isolated_environment(Path(temp), root / "profile")
        run(["git", "init", "--quiet", "--initial-branch=main", str(project)], env)
        source = project / "search.ts"
        source.write_text("export const searchKey = (value: string) => value.toLowerCase();\n")
        run(["git", "-C", str(project), "add", "--", "search.ts"], env)
        commit_env = dict(env, GIT_AUTHOR_DATE="2024-01-01T00:00:00Z", GIT_COMMITTER_DATE="2024-01-01T00:00:00Z")
        run(["git", "-C", str(project), "-c", "user.email=fixture@example.invalid", "-c",
             "user.name=Fixture", "commit", "--quiet", "-m", "Initial search helper"], commit_env)
        source.write_text("export const searchKey = (value: string) => value.trim().toLowerCase();\n")
        write_fixture(root / "profile", args.theme, args.width, args.height, project)
        if args.scene == "image-viewer":
            from image_viewer import write_image_fixture
            write_image_fixture(root / "profile", project)
        elif args.scene in {"tools-linked", "tools-rail"}:
            from tool_fixture import write_tools_fixture
            write_tools_fixture(root / "profile", project, overview=args.scene == "tools-rail")
        elif args.scene in {"settings-web-device", "settings-web-group", "settings-hosted-space"}:
            from settings_fixture import write_browser_devices
            write_browser_devices(root / "profile", args.scene == "settings-web-group", args.scene == "settings-hosted-space")
        elif args.scene in {"settings-conditional", "settings-guide", "settings-acp-installed"}:
            from settings_fixture import write_settings_fixture
            write_settings_fixture(root / "profile", args.scene, args.provider_cli)
        elif args.scene == "context-edit":
            # Claude Code's bundled catalog advertises Auto, 1M, and a custom minimum of 100k.
            profile = root / "profile"
            index = profile / "sessions.json"
            data = json.loads(index.read_text())
            session = next(row for row in data["sessions"] if row["id"] == "filter-notes")
            session.update(provider="claude_code", model="claude-opus-5-5")
            index.write_text(json.dumps(data))
            journal = profile / "filter-notes.jsonl"
            events = [json.loads(line) for line in journal.read_text().splitlines()]
            events[-1]["event"]["usage"] = {"freshness":"current", "used_tokens":46000, "context_window":200000,
                                           "total_processed_tokens":56000}
            journal.write_text("".join(json.dumps(event) + "\n" for event in events))
        elif args.scene == "move-target":
            target = root / "Archive Notebooks"
            target.mkdir()
            index = root / "profile" / "sessions.json"
            fixture = json.loads(index.read_text())
            fixture["projects"].append({"id": "archive-notebooks", "name": target.name,
                                        "root": str(target), "created_at": 1704060001})
            index.write_text(json.dumps(fixture))
        elif args.scene != "default":
            from conversations import write_scene
            write_scene(root / "profile", args.scene, project)
        provider = None
        if args.scene == "settings-conditional":
            executable = args.provider_cli.resolve()
            provider = {"sha256": digest(executable), "version": run([str(executable), "--version"], env, text=True).strip()}
        response = run([str(args.host.resolve())], env,
                       input='{"id":1,"payload":{"type":"query","content":{"type":"ping"}}}\n',
                       text=True, timeout=45)
        if json.loads(response)["content"]["result"]["Ok"]["type"] != "pong":
            raise RuntimeError("profile migration did not finish")
    metadata = {"scene": args.scene, "theme": args.theme, "geometry": [args.width, args.height],
                "profile_sha256": fingerprints(root / "profile"), "source_sha256": digest(source)}
    if provider is not None:
        metadata["provider_cli"] = provider
    (root / "seed.json").write_text(json.dumps(metadata, indent=2) + "\n")


def render(args):
    root, output = args.seed.resolve(), args.output.resolve()
    seed = json.loads((root / "seed.json").read_text())
    output.mkdir(parents=True, exist_ok=False)
    width, height = seed["geometry"]
    from routes import capture_routes
    binary = args.client.resolve()
    groups = list(dict.fromkeys(args.routes.split(",")))
    for group in groups:
        if group not in {"chat", "queue", "empty", "palette", "settings", "machines", "tools", "sidebar", "scene", "panes", "machine-group", "overlays", "tool-preview", "pr-link", "compact-arrange", "compact-machine-group", "workspace-actions", "image-viewer", "project-forms", "workspace-interactions"}:
            raise ValueError(f"unknown route group: {group}")
        with tempfile.TemporaryDirectory() as temp:
            sandbox = Path(temp)
            profile = sandbox / "profile"
            shutil.copytree(root / "profile", profile)
            if fingerprints(profile) != seed["profile_sha256"]:
                raise RuntimeError("the original seed or its copy changed")
            env = isolated_environment(sandbox, profile)
            if group in {"compact-arrange", "compact-machine-group"}:
                width, height = 390, 844
            else:
                width, height = seed["geometry"]
            if group == "queue" or group == "scene" and seed["scene"] in {"approval", "question", "queue"}:
                # Starting a real scheduled turn may boot its provider worker. Keep the
                # protocol local, with the same deterministic peer used for interactive requests.
                from conversations import configure_live_scene
                configure_live_scene(sandbox, env, "queue" if group == "queue" else seed["scene"])
            installed_fonts = sorted(run(["fc-list"], env).splitlines())
            metadata = {**seed, "kind": args.kind, "client": binary.name, "client_sha256": digest(binary),
                        "fontconfig_sha256": hashlib.sha256(b"\n".join(installed_fonts)).hexdigest(),
                        "dpi": 96, "scale": 1}
            if args.compositor:
                metadata["compositor"] = "xcompmgr -n"
            binaries = [binary]
            def fingerprints_for_files():
                return [(f.stat().st_ino, f.stat().st_mtime_ns, f.stat().st_size) for f in binaries]
            for sidecar in ("Tcode.dll", "tcode-fuju-host", "libtcode_fuju_text.so"):
                if args.kind == "fuju" and (binary.parent / sidecar).is_file():
                    binaries.append(binary.parent / sidecar)
                    metadata[sidecar + "_sha256"] = digest(binary.parent / sidecar)
            build_fingerprints = fingerprints_for_files()
            (output / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n")
            arguments = () if group == "compact-arrange" or (group == "image-viewer" and width < 500) else ("--open-latest",)
            with open_client(args.kind, binary, env, output, width, height, arguments=arguments, compositor=args.compositor) as driver:
                if fingerprints_for_files() != build_fingerprints:
                    raise RuntimeError("client build changed while waiting for a display, retry with a frozen installation")
                driver.scene = seed.get("scene", "default")
                driver.targets = set(args.only.split(",")) if args.only else None
                if group in {"compact-arrange", "compact-machine-group"}:
                    metadata.update(geometry=[width, height], scene="compact-layout",
                                    executed_image_sha256=digest(Path(f"/proc/{driver.process.pid}/exe")))
                    (output / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n")
                    if group == "compact-arrange":
                        from compact_arrange import capture_arrange
                        capture_arrange(driver)
                    else:
                        from sidebar_routes import capture_compact_machine_group
                        capture_compact_machine_group(driver)
                elif group == "workspace-interactions":
                    from workspace_interactions import capture_workspace_interactions
                    capture_workspace_interactions(driver, root / "Field Notes")
                elif group == "project-forms":
                    from project_forms import capture_project_forms
                    capture_project_forms(driver, root / "Field Notes")
                elif group == "workspace-actions":
                    from workspace_actions import capture_actions
                    capture_actions(driver)
                elif group == "sidebar":
                    from sidebar_routes import capture_sidebar
                    capture_sidebar(driver)
                elif group == "machine-group":
                    from sidebar_routes import capture_machine_group
                    capture_machine_group(driver)
                elif group == "tools" and driver.scene == "tools-rail":
                    from tool_routes import capture_overview
                    capture_overview(driver)
                elif group == "tool-preview":
                    from tool_routes import capture_preview
                    capture_preview(driver)
                elif group == "image-viewer":
                    from image_viewer import capture_viewer
                    metadata["executed_image_sha256"] = digest(Path(f"/proc/{driver.process.pid}/exe"))
                    metadata["attachment_sha256"] = digest(root / "Field Notes" / "Notebook cover.png")
                    (output / "environment.json").write_text(json.dumps(metadata, indent=2) + "\n")
                    capture_viewer(driver)
                elif group == "pr-link":
                    from pr_link import capture_pr_link
                    capture_pr_link(driver)
                elif group == "overlays":
                    from workspace_overlays import capture_workspace_overlays
                    capture_workspace_overlays(driver)
                elif group == "panes":
                    from pane_routes import capture_panes
                    capture_panes(driver)
                elif group == "scene":
                    from conversations import capture_conversation
                    capture_conversation(driver, seed["scene"])
                else:
                    capture_routes(driver, [group])
            if fingerprints_for_files() != build_fingerprints:
                raise RuntimeError("client build changed during capture, retry with a frozen installation")
            for log in ("client", "display"):
                (output / (log + ".log")).replace(output / (group + "-" + log + ".log"))
    (output / ".current.png").unlink(missing_ok=True)
    (output / ".ocr.png").unlink(missing_ok=True)
    results = json.loads((output / "routes.json").read_text())
    incomplete = [name for name, record in results.items() if not record["captured"]]
    if incomplete:
        raise SystemExit("Unverified routes: " + ", ".join(incomplete))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    commands = cli.add_subparsers(dest="mode", required=True)
    seed = commands.add_parser("prepare")
    seed.add_argument("--scene", default="default")
    seed.add_argument("--provider-cli", type=Path, help="Codex executable for the isolated settings-conditional fixture")
    seed.add_argument("--seed", type=Path, required=True)
    seed.add_argument("--host", type=Path, required=True)
    seed.add_argument("--theme", choices=["light", "dark"], required=True)
    seed.add_argument("--width", type=int, default=1200)
    seed.add_argument("--height", type=int, default=800)
    capture = commands.add_parser("render")
    capture.add_argument("--seed", type=Path, required=True)
    capture.add_argument("--kind", choices=["gpui", "fuju"], required=True)
    capture.add_argument("--client", type=Path, required=True)
    capture.add_argument("--output", type=Path, required=True)
    capture.add_argument("--routes", default="chat,empty,palette,queue,machines,settings,tools")
    capture.add_argument("--compositor", action="store_true", help="Composite X11 popup surfaces with xcompmgr")
    capture.add_argument("--only", help="comma-separated independent destinations within a route group")
    args = cli.parse_args()
    (prepare if args.mode == "prepare" else render)(args)


if __name__ == "__main__":
    main()
