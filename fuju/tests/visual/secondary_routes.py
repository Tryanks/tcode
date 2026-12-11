"""Compare the original and Fuju startup failure and archive confirmation on the same synthetic profile."""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import time

from PIL import Image, ImageOps, ImageStat
from capture import digest, fingerprints, isolated_environment
from native_x11 import open_client


def witnessed_dialog(window, theme, output, route, witness, action):
    # OCR the card itself. Whole-screen OCR often drops the red error on a dark scrim.
    for _ in range(12):
        window.capture(route)
        with Image.open(output / f'{route}.png') as frame:
            if route == 'archive-confirmation':
                rgb = frame.convert('RGB')
                clean = ImageStat.Stat(rgb.crop((90, 700, 185, 740))).mean
                under_menu = ImageStat.Stat(rgb.crop((120, 310, 215, 540))).mean
                if max(abs(left - right) for left, right in zip(clean, under_menu)) > 14:
                    continue
        full = (output / f'{route}.txt').read_text().lower()
        if witness.lower() in full and action.lower() in full:
            window.results[route] = {'captured': True, 'witness': witness + ' and ' + action}
            return
        with Image.open(output / f'{route}.png') as image:
            card = image.convert('L').crop((360, 70, 840, 350))
        if theme == 'dark':
            card = ImageOps.invert(card)
        with tempfile.NamedTemporaryFile(suffix='.png') as sample:
            ImageOps.autocontrast(card).resize((960, 560)).save(sample.name)
            result = subprocess.run(['tesseract', sample.name, 'stdout', '--psm', '6'],
                                    env=window.env, check=True, capture_output=True, text=True).stdout
        if witness.lower() in result.lower() and action.lower() in result.lower():
            (output / f'{route}.txt').write_text(result)
            window.results[route] = {'captured': True, 'witness': witness + ' and ' + action}
            return
    raise RuntimeError(f'{witness!r} and {action} did not appear.')


def archive_dialog(window, theme, output):
    if not shutil.which('xcompmgr', path=window.env['PATH']):
        raise RuntimeError('Install xcompmgr to composite the native X11 menu surface.')
    compositor = subprocess.Popen(['xcompmgr','-n'], env=window.env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        time.sleep(.25)
        archived_thread_dialog(window, theme, output)
    finally:
        compositor.terminate()
        compositor.wait(timeout=5)


def archived_thread_dialog(window, theme, output):
    window.find_text('Search', x_max=255, timeout=55)
    # At this width the grouped seed places its first active thread below the Field Notes project header.
    try:
        point = window.find_text('Add sample', x_max=252, timeout=2)
    except LookupError:
        point = (90, 199)
    window.click(*point)
    for _ in range(3):
        window.input('mousemove', *point, 'click', 3)
        try:
            window.click_text('Archive thread', x_max=800, timeout=5)
            break
        except LookupError:
            window.key('Escape')
    witnessed_dialog(window, theme, output, 'archive-confirmation', 'restore it', 'Cancel')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for option in ('gpui', 'fuju', 'seed', 'output'):
        parser.add_argument('--' + option, type=Path, required=True)
    parser.add_argument('--kind', choices=('gpui', 'fuju'))
    parser.add_argument('--routes', default='migration,progress,archive')
    args = parser.parse_args()
    seed = args.seed.resolve()
    meta = json.loads((seed / 'seed.json').read_text())
    if meta['geometry'] != [1200, 800]:
        parser.error('This comparison uses the 1200×800 desktop fixture.')
    with tempfile.TemporaryDirectory(prefix='field-notes-upgrade-') as temporary:
        broken = Path(temporary) / 'profile'
        broken.mkdir()
        for file in ('settings.json', 'mobile.json'):
            shutil.copyfile(seed / 'profile' / file, broken / file)
        (broken / 'sessions.json').write_text('invalid legacy index')
        (broken / 'saved.jsonl').write_text('{"ts":1,"event":{"type":"turn_started","turn_id":"existing"}}\n')
        fixture_hashes = fingerprints(broken)
        for kind, executable in [('gpui', args.gpui), ('fuju', args.fuju)]:
            if args.kind and args.kind != kind:
                continue
            executable = executable.resolve()
            out = args.output.resolve() / kind
            out.mkdir(parents=True, exist_ok=True)
            for route in args.routes.split(','):
                with tempfile.TemporaryDirectory() as temp:
                    sandbox = Path(temp)
                    if route == 'migration':
                        profile = broken
                    elif route == 'progress':
                        # A named pipe simulates delayed storage. The regular JSONL starts the real importer;
                        # it reports Scanning before reading sessions.json and continues when the test writes the index.
                        profile = Path(temporary) / 'waiting'
                        if profile.exists():
                            shutil.rmtree(profile)
                        profile.mkdir()
                        for file in ('settings.json', 'mobile.json', 'saved.jsonl'):
                            shutil.copyfile(broken / file, profile / file)
                        os.mkfifo(profile / 'sessions.json')
                    elif route == 'archive':
                        profile = sandbox / 'profile'
                        shutil.copytree(seed / 'profile', profile)
                    else:
                        parser.error('Unknown route ' + route)
                    env = isolated_environment(sandbox, profile)
                    with open_client(kind, executable, env, out, 1200, 800) as window:
                        if route == 'migration':
                            window.attempt('migration-failure', lambda: witnessed_dialog(window, meta['theme'], out, 'migration-failure', 'upgrade could not finish', 'Quit'))
                        elif route == 'progress':
                            try:
                                window.attempt('migration-progress', lambda: witnessed_dialog(window, meta['theme'], out, 'migration-progress', 'Looking for threads', 'Quit'))
                            finally:
                                with os.fdopen(os.open(profile / 'sessions.json', os.O_RDWR | os.O_NONBLOCK), 'wb') as fifo:
                                    fifo.write(b'{"projects":[],"sessions":[]}')
                        else:
                            window.attempt('archive-confirmation', lambda: archive_dialog(window, meta['theme'], out))
            evidence = {**meta, 'scene': 'secondary', 'kind': kind, 'client': executable.name, 'client_sha256': digest(executable),
                        'legacy_fixture_sha256': fixture_hashes}
            for file in ('Tcode.dll', 'libtcode_fuju_text.so'):
                sidecar = executable.with_name(file)
                if kind == 'fuju' and sidecar.is_file():
                    evidence[file + '_sha256'] = digest(sidecar)
            (out / 'environment.json').write_text(json.dumps(evidence, indent=2) + '\n')


if __name__ == '__main__':
    main()
