"""Observe a native desktop client using only X11 input, window pixels and OCR."""

import csv
import fcntl
import io
import json
import os
import re
import secrets
import signal
import shutil
import socket
import struct
import subprocess
import time
import tempfile
from contextlib import ExitStack, contextmanager
from pathlib import Path

from PIL import Image, ImageChops, ImageStat

from session_bus import private_bus


def run(args, env=None, **kwargs):
    process = subprocess.run(args, env=env, capture_output=True, **kwargs)
    if process.returncode:
        raise RuntimeError(f"{args[0]} exited {process.returncode}: {process.stderr!s:.300}")
    return process.stdout


def normalize(text):
    return " ".join(re.findall(r"[a-z0-9]+", text.casefold()))


class NativeWindow:
    def __init__(self, kind, identifier, env, output, width, height, process):
        self.kind, self.window, self.env, self.output = kind, identifier, env, output
        self.width, self.height, self.process = width, height, process
        self.targets = None
        self.image = output / ".current.png"
        record = output / "routes.json"
        self.results = json.loads(record.read_text()) if record.exists() else {}

    def input(self, *args):
        run(["xdotool", *map(str, args)], self.env)

    def key(self, chord):
        self.input("key", "--clearmodifiers", chord)
        time.sleep(.22)

    def click(self, x, y):
        self.input("mousemove", x, y, "click", 1)
        self.input("mousemove", self.width + 15, self.height + 15)
        time.sleep(.25)

    def scroll(self, x, y, clicks):
        self.input("mousemove", x, y, "click", "--repeat", abs(clicks), 5 if clicks > 0 else 4)
        self.input("mousemove", self.width + 15, self.height + 15)
        time.sleep(.3)

    def verify_geometry(self):
        details = run(["xwininfo", "-id", self.window], self.env, text=True)
        geometry = {}
        for label in ("Absolute upper-left X", "Absolute upper-left Y", "Width", "Height"):
            match = re.search(rf"^\s*{label}:\s*(-?\d+)", details, re.M)
            if match is None:
                raise RuntimeError(f"unable to read window {label}")
            geometry[label] = int(match[1])
        if tuple(geometry.values()) != (0, 0, self.width, self.height):
            raise RuntimeError(f"native client geometry mismatch: {geometry}")

    def frame(self):
        # A native menu may use a separate top-level window. Capture exactly the
        # client's screen rectangle, including every popup a person can see there.
        run(["import", "-silent", "-window", "root", "-crop",
             f"{self.width}x{self.height}+0+0", str(self.image)], self.env)

    def lines(self, raw=False, refresh=True, region=None):
        if self.process.poll() is not None:
            raise RuntimeError(f"client exited with status {self.process.returncode}")
        if refresh:
            self.frame()
        ocr_input = self.image
        with Image.open(self.image) as frame:
            if frame.size != (self.width, self.height):
                raise RuntimeError(f"client area was {frame.size}, expected {(self.width, self.height)}")
            sample = frame.crop(region) if region else frame
            if region:
                ocr_input = self.output / ".ocr.png"
                sample.save(ocr_input)
            if not raw:
                luminance = sample.convert("L")
                if ImageStat.Stat(luminance).mean[0] < 95:
                    # Only OCR uses this copy. Preserve native pixels in the published frame.
                    ocr_input = self.output / ".ocr.png"
                    luminance.point(lambda value: 0 if value > 105 else 255).save(ocr_input)
        rows = run(["tesseract", str(ocr_input), "stdout", "--psm", "11", "tsv"], self.env, text=True)
        lines = {}
        for word in csv.DictReader(io.StringIO(rows), delimiter="\t", quoting=csv.QUOTE_NONE):
            if word["level"] == "5" and word["text"]:
                key = tuple(word[field] for field in ("block_num", "par_num", "line_num"))
                x, y, w, h = (int(word[field]) for field in ("left", "top", "width", "height"))
                if region:
                    x += region[0]
                    y += region[1]
                lines.setdefault(key, []).append((word["text"], x, y, w, h))
        return list(lines.values())

    def find_text(self, label, x_min=0, x_max=None, y_min=0, y_max=None, timeout=4, region=None):
        phrase = normalize(label).replace(" ", "")
        deadline = time.monotonic() + timeout
        raw = False
        while True:
            for line in self.lines(raw=raw, region=region):
                for i in range(len(line)):
                    for j in range(i + 1, len(line) + 1):
                        words = line[i:j]
                        if normalize(" ".join(word[0] for word in words)).replace(" ", "") != phrase:
                            continue
                        x = (words[0][1] + words[-1][1] + words[-1][3]) // 2
                        y = words[0][2] + words[0][4] // 2
                        if x_min <= x <= (x_max or self.width) and y_min <= y <= (y_max or self.height):
                            return x, y
            if raw and time.monotonic() >= deadline:
                raise LookupError(f"visible text {label!r} missing inside requested area")
            raw = not raw
            time.sleep(.25)

    def click_text(self, label, **bounds):
        self.click(*self.find_text(label, **bounds))

    def capture(self, name, expected=None, x_min=0, region=None):
        deadline = time.monotonic() + 20
        raw = False
        while True:
            lines = self.lines(raw=raw, region=region)
            text = "\n".join(" ".join(word[0] for word in line) for line in lines)
            witness_text = " ".join(word[0] for line in lines for word in line if word[1] >= x_min)
            if not expected or normalize(expected) in normalize(witness_text):
                break
            if time.monotonic() > deadline:
                raise LookupError(f"visible witness {expected!r} missing")
            raw = not raw
            time.sleep(.25)
        # Native icons, text and GPU-backed panels can appear on later frames.
        time.sleep(1.0)
        previous = None
        stable = False
        for _ in range(12):
            self.frame()
            with Image.open(self.image) as image:
                frame = image.convert("RGB")
            if previous is not None:
                error = ImageStat.Stat(ImageChops.difference(previous, frame)).mean
                if max(error) < .09:
                    stable = True
                    break
            previous = frame
            time.sleep(.20)
        if not stable:
            raise RuntimeError("rendering did not settle")
        lines = self.lines(raw=raw, refresh=False, region=region)
        text = "\n".join(" ".join(word[0] for word in line) for line in lines)
        witnessed = " ".join(word[0] for line in lines for word in line if word[1] >= x_min)
        if expected and normalize(expected) not in normalize(witnessed):
            raise LookupError(f"visible witness {expected!r} disappeared")
        self.verify_geometry()
        self.image.replace(self.output / (name + ".png"))
        (self.output / (name + ".txt")).write_text(text + "\n")
        self.results[name] = {"captured": True, "witness": expected}

    def attempt(self, name, operation):
        if self.targets and name not in self.targets and name not in {"chat", "settings-general", "machines"}:
            return
        try:
            operation()
        except (LookupError, RuntimeError) as error:
            self.results[name] = {"captured": False, "error": str(error)}
            if self.image.is_file():
                failure = self.output / "failures"
                failure.mkdir(exist_ok=True)
                shutil.copyfile(self.image, failure / (name + ".png"))
                ocr = run(["tesseract", str(self.image), "stdout", "--psm", "11"], self.env, text=True)
                (failure / (name + ".txt")).write_text(ocr)
        (self.output / "routes.json").write_text(json.dumps(self.results, indent=2) + "\n")

def window_owner(window, env):
    properties = run(["xprop", "-id", window, "_NET_WM_PID", "WM_CLASS", "_NET_WM_NAME", "WM_NAME"], env, text=True)
    pid = re.search(r"^_NET_WM_PID\(CARDINAL\) = (\d+)$", properties, re.M)
    identity = re.search(r'^(WM_CLASS|_NET_WM_NAME|WM_NAME)\([^)]*\) = (".+")$', properties, re.M)
    return (int(pid[1]), identity[0]) if pid and identity else None


class X11IdentityError(Exception):
    pass


class PrivateX11Window(NativeWindow):
    def verify_target(self):
        if self.server.poll() is not None or self.process.poll() is not None:
            raise X11IdentityError("The private X11 server or the application exited")
        try:
            socket_id = self.socket_path.stat()
        except FileNotFoundError as error:
            raise X11IdentityError("The private X11 display no longer exists") from error
        if (socket_id.st_dev, socket_id.st_ino) != self.socket_id:
            raise X11IdentityError("The private X11 display changed")
        try:
            owner = window_owner(self.window, self.env)
        except RuntimeError as error:
            raise X11IdentityError("The capture window is no longer accessible") from error
        if owner is None or owner[0] != self.process.pid or (
            self.window_identity.startswith("WM_CLASS(") and owner[1] != self.window_identity
        ):
            raise X11IdentityError("The capture window is no longer owned by the launched application")

    def input(self, *args):
        self.verify_target()
        super().input(*args)

    def frame(self):
        self.verify_target()
        super().frame()


def older_waiter(slots, ticket):
    for path in sorted(slots.glob("wait-*")):
        if path >= ticket:
            break
        try:
            with path.open("r") as earlier:
                try:
                    fcntl.flock(earlier, fcntl.LOCK_EX | fcntl.LOCK_NB)
                except BlockingIOError:
                    return True
                # Its capturer exited before removing the ticket.
                path.unlink(missing_ok=True)
        except FileNotFoundError:
            continue
    return False


@contextmanager
def open_client(kind, executable, env, output, width, height, arguments=('--open-latest',), compositor=False):
    # A slow full-suite run rejoins at the back for every new route group. Serializing
    # admission by ticket prevents a short probe from losing every slot-release race.
    slots = Path(tempfile.gettempdir()) / f"tcode-visual-displays-{os.getuid()}"
    slots.mkdir(mode=0o700, exist_ok=True)
    # A release capture may reserve admission to the next available slots for
    # its output tree. Never preempt a mapped client. Keep FIFO within the tree.
    preferred = False
    for priority in slots.glob("priority-output*"):
        try:
            root = Path(priority.read_text().strip())
        except FileNotFoundError:
            continue
        if root.is_absolute() and output.resolve().is_relative_to(root):
            preferred = True
            break
    rank = "00000000000000000000-" if preferred else ""
    ticket = slots / f"wait-{rank}{time.monotonic_ns():020d}-{os.getpid()}"
    lock = None
    with tempfile.NamedTemporaryFile(dir=slots, prefix=".waiting-", delete=False) as owner:
        fcntl.flock(owner, fcntl.LOCK_EX)
        os.replace(owner.name, ticket)
        try:
            while lock is None:
                if not older_waiter(slots, ticket):
                    for number in range(2):
                        slot = (slots / str(number)).open("a")
                        try:
                            fcntl.flock(slot, fcntl.LOCK_EX | fcntl.LOCK_NB)
                        except BlockingIOError:
                            slot.close()
                            continue
                        lock = slot
                        break
                if lock is None:
                    time.sleep(.20)
        finally:
            ticket.unlink(missing_ok=True)
    try:
        with launch_client(kind, executable, env, output, width, height, arguments, compositor) as driver:
            yield driver
    finally:
        lock.close()


@contextmanager
def launch_client(kind, executable, env, output, width, height, arguments=('--open-latest',), compositor=False):
    number = str(1024 + secrets.randbelow(16000))
    display = ":" + number
    socket_path = Path("/tmp/.X11-unix") / ("X" + number)
    if socket_path.exists():
        raise RuntimeError(f"X11 display {display} is already in use")
    authority = Path(env["XDG_RUNTIME_DIR"]) / "capture.xauthority"
    authority.touch(mode=0o600, exist_ok=False)
    run(["xauth", "-f", str(authority), "add", display, ".", secrets.token_hex(16)], env)
    read_fd, write_fd = os.pipe()
    with (output / "display.log").open("w") as log:
        server = subprocess.Popen(["Xvfb", display, "-auth", str(authority), "-displayfd", str(write_fd), "-screen", "0",
                                   f"{width + 64}x{height + 64}x24", "-dpi", "96", "-nolisten", "tcp"],
                                  stdout=log, stderr=log, pass_fds=(write_fd,))
    os.close(write_fd)
    manager = None
    resources = ExitStack()
    try:
        with os.fdopen(read_fd) as pipe:
            ready = pipe.readline().strip()
        if ready != number:
            raise RuntimeError("Xvfb could not initialize")
        with socket.socket(socket.AF_UNIX) as connection:
            connection.connect(str(socket_path))
            peer_pid, peer_uid, _ = struct.unpack("3i", connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
        if (peer_pid, peer_uid) != (server.pid, os.getuid()):
            raise RuntimeError("The private X11 socket is not owned by the launched Xvfb server")
        socket_stat = socket_path.stat()
        env = {**env, "DISPLAY": display, "XAUTHORITY": str(authority), "XDG_SESSION_TYPE": "x11", "GDK_BACKEND": "x11",
               "FUJU_DISPLAY_SERVER": "x11", "GDK_SCALE": "1", "QT_SCALE_FACTOR": "1"}
        env.pop("WAYLAND_DISPLAY", None)
        # GTK and WebKit otherwise autolaunch a detached daemon per temporary profile.
        # Keep the application as the direct child for the executed-image provenance.
        env = resources.enter_context(private_bus(env, output / "display.log"))
        run(["xset", "s", "off"], env)
        if compositor:
            manager = subprocess.Popen(["xcompmgr", "-n"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
            time.sleep(.3)
            if manager.poll() is not None:
                raise RuntimeError("The X11 compositor failed to start")
        data_path = Path(env["TCODE_DATA_DIR"])
        # Use the same public data-directory label even when comparing two concurrent instances.
        # Each process has its own temporary working directory containing an independent copy.
        launch_env = {**env, "TCODE_DATA_DIR": data_path.name}
        with (output / "client.log").open("w") as log:
            app = subprocess.Popen([str(executable), *arguments], env=launch_env, cwd=data_path.parent, stdout=log,
                                   stderr=log, start_new_session=True)
        try:
            deadline = time.monotonic() + 40
            while True:
                if app.poll() is not None:
                    raise RuntimeError(f"client exited {app.returncode} before mapping a window")
                tree = run(["xwininfo", "-root", "-tree"], env, text=True)
                windows = re.findall(r"^\s*(0x[0-9a-f]+) [^\n]*?\b(\d{3,4})x(\d{3,4})\+", tree, re.M)
                for wid, w, h in sorted(windows, key=lambda row: -int(row[1]) * int(row[2])):
                    if int(w) >= min(width, 600) and int(h) >= min(height, 400) and "Map State: IsViewable" in run(
                            ["xwininfo", "-id", wid], env, text=True):
                        owner = window_owner(wid, env)
                        if owner and owner[0] != app.pid:
                            raise RuntimeError("A different application mapped a window on the private X11 display")
                        if owner:
                            break
                else:
                    if time.monotonic() > deadline:
                        raise RuntimeError("no mapped application window")
                    time.sleep(.2)
                    continue
                break
            driver = PrivateX11Window(kind, wid, env, output, width, height, app)
            driver.server = server
            driver.socket_path = socket_path
            driver.socket_id = (socket_stat.st_dev, socket_stat.st_ino)
            driver.window_identity = owner[1]
            (output / "display-identity.json").write_text(json.dumps({
                "display": display, "server_pid": server.pid, "socket_peer_pid": peer_pid,
                "socket_inode": socket_stat.st_ino, "window": wid, "window_pid": owner[0],
                "application_pid": app.pid, "window_identity": owner[1], "private_authority": True,
            }, indent=2) + "\n")
            driver.input("windowsize", wid, width, height)
            driver.input("windowmove", wid, 0, 0)
            driver.input("windowfocus", wid)
            driver.input("mousemove", width + 15, height + 15)
            yield driver
        finally:
            if app.poll() is None:
                os.killpg(app.pid, signal.SIGTERM)
                try:
                    app.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    os.killpg(app.pid, signal.SIGKILL)
                    app.wait()
    finally:
        resources.close()
        if manager is not None and manager.poll() is None:
            manager.terminate()
            manager.wait(timeout=5)
        server.terminate()
        server.wait(timeout=10)
