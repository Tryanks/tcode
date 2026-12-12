import os
from pathlib import Path
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import unittest

from session_bus import private_bus, stop_group


@unittest.skipUnless(sys.platform.startswith("linux"), "native capture process groups run on Linux")
class CaptureLifecycle(unittest.TestCase):
    @unittest.skipUnless(shutil.which("dbus-daemon"), "requires dbus-daemon")
    def test_bus_is_private_and_exits_on_capture_failure(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            env = {**os.environ, "XDG_RUNTIME_DIR": directory}
            with self.assertRaisesRegex(RuntimeError, "capture failed"):
                with private_bus(env, root / "bus.log") as scoped:
                    self.assertIn("unix:path=" + directory, scoped["DBUS_SESSION_BUS_ADDRESS"])
                    with socket.socket(socket.AF_UNIX) as connected:
                        connected.connect(str(root / "capture-bus"))
                        owner, uid, _ = struct.unpack("3i", connected.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
                        self.assertEqual(uid, os.getuid())
                    raise RuntimeError("capture failed")
            self.assertFalse(Path(f"/proc/{owner}").exists())
            self.assertFalse((root / "capture-bus").exists())

    def test_reaped_leader_does_not_leave_its_group_running(self):
        # This test owns both children, so it can also reap the surviving member.
        parent = subprocess.Popen([sys.executable, "-c", "import sys;sys.stdin.read()"],
                                  stdin=subprocess.PIPE, preexec_fn=os.setpgrp)
        member = subprocess.Popen([sys.executable, "-c", "import time;time.sleep(60)"], preexec_fn=lambda: os.setpgid(0, parent.pid))
        try:
            parent.stdin.close()
            parent.wait(timeout=5)
            stop_group(parent)
            self.assertLess(member.wait(timeout=5), 0)
        finally:
            member.kill()
            member.wait()
            if parent.stdin and not parent.stdin.closed:
                parent.stdin.close()
            parent.wait()


if __name__ == "__main__":
    unittest.main()
