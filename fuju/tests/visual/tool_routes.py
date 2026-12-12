"""Capture native workspace panels using the active thread and its real working tree."""

from contextlib import contextmanager
import fcntl
import subprocess

from PIL import Image, ImageOps
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import tempfile
from threading import Event, Thread
import time


@contextmanager
def preview_page(port=43819, required_host=None):
    # Serialize this short route so before/after captures show the same loopback URL.
    requested = Event()

    class Page(BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path == "/" and (required_host is None or
                    self.headers.get("Host") == f"{required_host}:{self.server.server_port}"):
                requested.set()
            body = b"""<!doctype html><meta charset="utf-8"><title>Field Notes</title>
            <style>:root{color-scheme:light dark}body{margin:40px;font:16px/1.6 sans-serif}
            h1{font-size:30px}p{max-width:25em}</style>
            <h1>Notebook preview</h1><p>Open the notebook to review your search results.</p>"""
            self.send_response(200)
            self.send_header("Content-Type", "text/html; charset=utf-8")
            self.send_header("Content-Length", str(len(body)))
            self.end_headers()
            self.wfile.write(body)

        def log_message(self, *_):
            pass

    lock_file = Path(tempfile.gettempdir()) / "tcode-visual-preview.lock"
    with lock_file.open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        with ThreadingHTTPServer(("127.0.0.1", port), Page) as server:
            worker = Thread(target=server.serve_forever, daemon=True)
            worker.start()
            try:
                yield f"http://127.0.0.1:{server.server_port}", requested
                if not requested.is_set():
                    raise LookupError("The embedded browser did not request the fixture page at its loopback address.")
            finally:
                server.shutdown()
                worker.join()


def capture_tools(driver):
    from native_x11 import normalize

    def row_center(label, bounds):
        wanted = " " + normalize(label) + " "
        deadline = time.monotonic() + 12
        raw = False
        while time.monotonic() < deadline:
            for line in driver.lines(raw=raw, region=bounds):
                text = normalize(" ".join(word[0] for word in line))
                if wanted in " " + text + " ":
                    return line[0][2] + line[0][4] // 2
            raw = not raw
            time.sleep(.2)
        raise LookupError(f"{label!r} did not appear inside {bounds}")

    def palette_action(label):
        center = driver.width // 2
        actions = (center - 312, 143, center + 312, 540)
        driver.click(94, 67)
        row_center("Quick thread", actions)
        driver.input("type", "--clearmodifiers", label)
        driver.key("Return")

    linked = driver.scene == "tools-linked"

    def open_changes():
        toolbar = (driver.width // 2, 0, driver.width, 54)
        row_center("Commit", toolbar)
        palette_action("Toggle diff panel")
        row_center("Plan", toolbar)

    if not linked and driver.targets == {"terminal"}:
        def focused_terminal():
            driver.find_text("Commit", x_min=500, y_max=60, timeout=30)
            open_changes()
            driver.click(driver.width - 350, 20)
            driver.find_text("No linked pull requests", x_min=600, timeout=10)
            palette_action("Toggle terminal")
            driver.capture("terminal", "tcode visual terminal", x_min=260)
        driver.attempt("terminal", focused_terminal)
        return

    if not linked:
        def commit():
            driver.click_text("Commit", x_min=500, y_max=64, timeout=6)
            driver.capture("git-commit", "Commit message", x_min=255)
        driver.attempt("git-commit", commit)
        if driver.results["git-commit"]["captured"]:
            driver.click_text("Cancel", x_min=255, y_min=120)
        else:
            driver.key("Escape")
        time.sleep(.9)

    def diff():
        open_changes()
        # The first native syntax worker loads its grammar lazily. Wait for a blue
        # TypeScript token in the patch, not just the initial plain-text paint.
        deadline = time.monotonic() + 60
        while True:
            driver.frame()
            with Image.open(driver.image) as frame:
                code = frame.convert("RGB").crop((780, 149, 1178, 315))
                if sum(1 for r, g, b in code.getdata() if b > r + 45 and b > g + 20) >= 12:
                    break
            if time.monotonic() >= deadline:
                raise LookupError("The working-tree patch did not finish syntax highlighting")
            time.sleep(.35)
        driver.capture("diff", "export const", x_min=600)
    if driver.targets and "diff" not in driver.targets:
        open_changes()
    else:
        driver.attempt("diff", diff)
        if not driver.results["diff"]["captured"]:
            return

    if not linked:
        def expanded():
            driver.click(driver.width - 48, 20)
            driver.find_text("Uncommitted changes", x_min=255, x_max=550, y_max=90)
            driver.capture("diff-expanded", "export const", x_min=260)
        driver.attempt("diff-expanded", expanded)
        if driver.results["diff-expanded"]["captured"]:
            driver.click(driver.width - 48, 20)

    def plan():
        driver.click_text("Plan", x_min=350, y_max=95)
        driver.capture("plan", "No steps yet", x_min=260)
    driver.attempt("plan", plan)

    if linked:
        def agents():
            driver.click_text("Subagents", x_min=600, y_max=48)
            driver.capture("agents", "Review notebook matching", x_min=600)
        driver.attempt("agents", agents)

    def pull_requests():
        driver.click(driver.width - (230 if linked else 350), 20)
        if linked:
            driver.capture("pull-requests-linked", "Normalize notebook search", x_min=600)
        else:
            driver.capture("pull-requests", "No linked pull requests", x_min=600)
    if linked and driver.targets and "pull-request-detail" in driver.targets and "pull-requests-linked" not in driver.targets:
        driver.click(driver.width - 230, 20)
    else:
        driver.attempt("pull-requests-linked" if linked else "pull-requests", pull_requests)

    if linked:
        def details():
            driver.click_text("Normalize notebook search", x_min=600)
            driver.capture("pull-request-detail", "load the files", x_min=600)
        driver.attempt("pull-request-detail", details)
        return

    def terminal():
        palette_action("Toggle terminal")
        driver.capture("terminal", "tcode visual terminal", x_min=260)
    driver.attempt("terminal", terminal)



def capture_preview(driver, port=43819, submit_address=None, startup_timeout=40, required_host=None, document_region=None):
    """Use a fresh chat window to verify an actual page inside the native browser."""
    def preview():
        driver.find_text("Commit", x_min=500, y_max=60, timeout=startup_timeout)
        driver.click(driver.width - 76, 26)
        with preview_page(port, required_host) as (address, requested):
            # The browser fills its own X11 child. OCR its native address bar separately
            # so the first blank page cannot hide the toolbar from full-window OCR.
            def address_text():
                driver.frame()
                with Image.open(driver.image) as source:
                    region = source.crop((718, 2, 1052, 38)).convert("L").resize((1002, 108))
                    if region.getpixel((6, 5)) < 100:
                        region = ImageOps.invert(region)
                    path = driver.output / ".address.png"
                    region.save(path)
                scan = subprocess.run(["tesseract", str(path), "stdout", "--psm", "7"],
                                      env=driver.env, capture_output=True, text=True, check=True)
                path.unlink(missing_ok=True)
                return scan.stdout.casefold()

            deadline = time.monotonic() + 20
            while "localhost" not in address_text():
                if time.monotonic() >= deadline:
                    raise LookupError("The preview address bar was not visible")
            # On first use WebKit may transfer focus while mapping its child window.
            # Retry a complete URL and verify its port in place before navigating.
            if submit_address is not None:
                submit_address(address, requested)
            else:
                address = address.replace("127.0.0.1", "localhost")
                expected_port = address.rsplit(":", 1)[1]
                for _ in range(3):
                    driver.click(855, 20)
                    driver.key("ctrl+a")
                    driver.input("type", "--clearmodifiers", "--delay", "48", address)
                    time.sleep(.5)
                    if expected_port in address_text().replace(" ", ""):
                        break
                else:
                    raise LookupError("The preview address bar did not receive its URL")
                driver.key("Return")
            driver.capture("preview", "Notebook preview", x_min=600, region=document_region)
        driver.results["preview"]["http_request"] = "GET /"
    driver.attempt("preview", preview)


def capture_overview(driver):
    def overview():
        rail = 1000
        # Check both ends of the rail and the fetched thumbnail, not just card headings.
        driver.find_text("filtered", x_min=rail, timeout=25)
        driver.find_text("Forked", x_min=rail, timeout=15)
        deadline = time.monotonic() + 25
        while True:
            driver.frame()
            with Image.open(driver.image) as frame:
                pixels = frame.convert("RGB").crop((rail, 45, driver.width, driver.height))
                if sum(c == (48, 89, 113) for c in pixels.getdata()) > 240:
                    break
            if time.monotonic() >= deadline:
                raise LookupError("Observed-screen thumbnail did not load in the workspace overview")
            time.sleep(.3)
        # The completed step is struck through. Check the accompanying plan text
        # and agent title directly in the same rail instead of OCR across a strike.
        region = (rail, 45, driver.width, driver.height)
        driver.find_text("Review the change", region=region, timeout=15)
        driver.capture("workspace-activity", "Review notebook matching", region=region)
    driver.attempt("workspace-activity", overview)
