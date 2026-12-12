"""Keep a capture's D-Bus and the clients it activates in a private process group."""

from contextlib import contextmanager
from pathlib import Path
from urllib.parse import quote
import os
import signal
import subprocess


def stop_group(process):
    # The leader may already have exited while its children still hold the X
    # display or the bus. A new leader at a reaped PID belongs to a later run.
    leader = Path(f"/proc/{process.pid}")
    if process.returncode is not None and leader.exists():
        return
    try:
        os.killpg(process.pid, signal.SIGTERM)
    except ProcessLookupError:
        process.wait()
        return
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        pass
    if process.returncode is None or not leader.exists():
        try:
            os.killpg(process.pid, signal.SIGKILL)
        except ProcessLookupError:
            pass
    process.wait()


@contextmanager
def private_bus(env, log_path):
    # Pin the address to this capture's private runtime directory. Every
    # graphical subprocess inherits it, including tools launched before the UI.
    socket = Path(env["XDG_RUNTIME_DIR"]) / "capture-bus"
    address = "unix:path=" + quote(str(socket), safe="/")
    with log_path.open("a") as log:
        bus = subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1",
                                "--address=" + address], env=env, stdout=subprocess.PIPE, stderr=log,
                               text=True, start_new_session=True)
        try:
            with bus.stdout:
                ready = bus.stdout.readline().strip()
            if not ready:
                raise RuntimeError("The capture's D-Bus session could not initialize")
            print(f"Private capture D-Bus pid={bus.pid} socket={socket}", file=log, flush=True)
            yield {**env, "DBUS_SESSION_BUS_ADDRESS": ready}
        finally:
            stop_group(bus)
