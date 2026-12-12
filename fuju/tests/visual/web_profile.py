"""Give browser captures that display the data directory a matching private path."""

from contextlib import contextmanager
import fcntl
import hashlib
import json
import os
from pathlib import Path
import shutil
import tempfile
import time


@contextmanager
def browser_slot():
    """Share a runner's browser limit across independently launched capture jobs.

    A private `tcode-web-pairs-<uid>/browser-limit` in the temporary directory
    enables the limit. Jobs waiting for a slot own no host or browser process.
    """
    root = Path(tempfile.gettempdir()) / f'tcode-web-pairs-{os.getuid()}'
    limit_file = root / 'browser-limit'
    if not limit_file.is_file():
        yield
        return
    if root.is_symlink() or root.stat().st_uid != os.getuid() or root.stat().st_mode & 0o077:
        raise RuntimeError(f'Expected a private capture directory at {root}.')
    limit = int(limit_file.read_text())
    if not 1 <= limit <= 32:
        raise ValueError('The capture runner browser limit must be between 1 and 32.')
    while True:
        for index in range(limit):
            lock = (root / f'browser-slot-{index}').open('a')
            try:
                fcntl.flock(lock.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            except BlockingIOError:
                lock.close()
                continue
            try:
                yield
            finally:
                lock.close()
            return
        time.sleep(.5)


@contextmanager
def browser_profile(meta, width, stable):
    with browser_slot(), profile_directory(meta, width, stable) as directory:
        yield directory


@contextmanager
def profile_directory(meta, width, stable):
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
