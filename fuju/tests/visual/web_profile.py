"""Give browser captures that display the data directory a matching private path."""

from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import tempfile


@contextmanager
def browser_profile(meta, width, stable):
    if not stable:
        with tempfile.TemporaryDirectory(prefix='tcode-web-visual-') as directory:
            yield Path(directory)
        return
    signature = hashlib.sha256(json.dumps(meta['profile_sha256'], sort_keys=True).encode()).hexdigest()[:12]
    label = f"tcode-web-visual-{width}-{meta['theme']}-{signature}"
    parent = Path(tempfile.gettempdir()) / f'tcode-web-pairs-{os.getuid()}'
    parent.mkdir(mode=0o700, exist_ok=True)
    if parent.is_symlink() or parent.stat().st_uid != os.getuid() or parent.stat().st_mode & 0o077:
        raise RuntimeError(f'Expected a private capture directory at {parent}.')
    # Each implementation starts from its own fresh copy. Only the human-readable
    # path shown in Maintenance survives across the two separate browser sessions.
    with (parent / (label + '.lock')).open('a') as lock:
        fcntl.flock(lock.fileno(), fcntl.LOCK_EX)
        directory = parent / label
        directory.mkdir(mode=0o700)
        try:
            yield directory
        finally:
            shutil.rmtree(directory)
