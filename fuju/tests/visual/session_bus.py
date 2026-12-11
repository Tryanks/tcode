"""Keep a capture's D-Bus and the clients it activates in a private process group."""

from contextlib import contextmanager
import os
import signal
import subprocess


def stop_group(process):
    if process.poll() is not None:
        return
    try:
        os.killpg(process.pid, signal.SIGTERM)
        process.wait(timeout=5)
    except ProcessLookupError:
        process.wait()
    except subprocess.TimeoutExpired:
        os.killpg(process.pid, signal.SIGKILL)
        process.wait()


@contextmanager
def private_bus(env, log_path):
    with log_path.open("a") as log:
        bus = subprocess.Popen(["dbus-daemon", "--session", "--nofork", "--print-address=1",
                                "--address=unix:tmpdir=" + env["XDG_RUNTIME_DIR"]],
                               env=env, stdout=subprocess.PIPE, stderr=log, text=True, start_new_session=True)
    try:
        with bus.stdout:
            address = bus.stdout.readline().strip()
        if not address:
            raise RuntimeError("The capture's D-Bus session could not initialize")
        yield {**env, "DBUS_SESSION_BUS_ADDRESS": address}
    finally:
        stop_group(bus)
