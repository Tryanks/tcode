"""Capture the GPUI phone example and Fuju compact-layout build in a 390×844 Linux client window."""

import argparse
import json
from pathlib import Path
import shutil
import tempfile
import time

from capture import digest, fingerprints, isolated_environment
from native_x11 import open_client


def threads(driver):
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        text = ' '.join(' '.join(word[0] for word in line) for line in driver.lines()).lower()
        if 'draft the release' in text or 'add sample' in text:
            return
        if 'filter now' in text or 'extra spaces' in text or 'type a message' in text:
            driver.click(22, 26)
        elif 'no machines added' in text or 'invitation a machine' in text or 'general' in text and 'collaboration' in text:
            driver.click(22, 26)
        time.sleep(.35)
    raise LookupError('The synthetic compact threads did not finish loading.')


def record(driver, name, label, action):
    def run():
        action()
        driver.capture(name, label)
    driver.attempt(name, run)


def conversation(driver):
    try:
        point = driver.find_text('Search notebook titles', timeout=1)
    except LookupError:
        driver.click_text('Settled', timeout=6)
        point = driver.find_text('Search notebook titles', timeout=6)
    driver.click(*point)


def open_panels(driver):
    for _ in range(3):
        driver.click(359, 26)
        try:
            driver.find_text('Panels', region=(90, 0, 285, 56), timeout=8)
            return
        except LookupError:
            driver.find_text('Search notebook titles', y_max=55, timeout=3)
    raise LookupError('The compact Panels page did not open.')


def capture_group(driver, group):
    if group in {"harness-acp", "harness-permissions"}:
        from harness_routes import capture_harness_permissions, capture_installed_acp, open_compact_harnesses
        open_compact_harnesses(driver)
        capture = capture_installed_acp if group == "harness-acp" else capture_harness_permissions
        capture(driver, compact=True)
        return
    if group in ('settings-details', 'settings-sections', 'plugins'):
        from settings_routes import capture_compact_details
        capture_compact_details(driver, sections=group == "settings-sections", plugins=group == "plugins")
        return
    threads(driver)
    if group == 'activity':
        from compact_activity import capture_activity
        conversation(driver)
        driver.find_text('Search notebook titles', y_max=60, timeout=25)
        capture_activity(driver)
        return
    if group == 'checkout':
        conversation(driver)
        driver.find_text('Search notebook titles', y_max=60, timeout=25)
        open_panels(driver)
        def open_branches():
            x, y = driver.find_text('main', region=(180, 85, 390, 205), timeout=15)
            driver.click(x, y)
            driver.input('mousemove', driver.width + 15, driver.height + 15)
            try:
                driver.capture('composer-branches', 'main', region=(max(0, x-220), y+18, driver.width, y+120))
            finally:
                driver.key('Escape')
        driver.attempt('composer-branches', open_branches)
        return
    if group in ('context', 'context-edit'):
        conversation(driver)
        driver.find_text('Search notebook titles', y_max=60, timeout=12)
        from context_routes import capture_editable, meter
        if group == 'context-edit':
            capture_editable(driver)
            return
        def open_context():
            meter(driver)
            driver.find_text('Waiting for context observation', y_min=370, timeout=12)
            driver.capture('composer-context-window', 'automatically compacts', region=(0, 360, 390, 844))
            driver.key('Escape')
            driver.find_text('Search notebook titles', y_max=60, timeout=10)
        driver.attempt('composer-context-window', open_context)
    elif group == 'tools':
        conversation(driver)
        driver.find_text('Search notebook titles', y_max=60, timeout=12)
        record(driver, 'panel', 'Uncommitted changes', lambda: open_panels(driver))
        try:
            driver.click_text('Pull requests', timeout=2)
        except LookupError:
            # At 390px the original segmented tab strip scrolls horizontally; PR is partially exposed.
            driver.click(364,84)
        record(driver, 'pull-request-detail', 'Files', lambda: driver.click_text('Normalize notebook search', timeout=8))
    elif group == 'threads':
        record(driver, 'threads', 'Draft the release', lambda: None)
        record(driver, 'threads-flat', 'Draft the release', lambda: driver.click(352, 132))
        driver.click(352, 132)
        # The settled synthetic thread has a real archived turn pair and markdown transcript.
        record(driver, 'chat', 'Extra spaces', lambda: conversation(driver))
    elif group == 'machines':
        record(driver, 'machines', 'No machines added yet', lambda: driver.click(28, 26))
        record(driver, 'pair', 'Paste the invitation', lambda: driver.click_text('Paste an invitation link'))
    elif group == 'settings':
        record(driver, 'settings', 'Collaboration', lambda: driver.click(360, 26))
        record(driver, 'settings-general', 'Language', lambda: driver.click_text('General'))


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    for key in ('client', 'seed', 'output'):
        cli.add_argument('--' + key, type=Path, required=True)
    cli.add_argument('--source-binary', type=Path)
    cli.add_argument('--kind', choices=('gpui', 'fuju'), required=True)
    cli.add_argument('--groups', default='threads,machines,settings')
    cli.add_argument('--only', help='Comma-separated independent destinations within a group')
    args = cli.parse_args()
    client, seed, output = args.client.resolve(), args.seed.resolve(), args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    meta = json.loads((seed / 'seed.json').read_text())
    evidence = {**meta, 'scene':'compact-layout', 'geometry':[390,844], 'kind':args.kind, 'client':client.name,
                'client_sha256':digest(args.source_binary or client), 'scale':1, 'dpi':96}
    for file in ('Tcode.dll', 'libtcode_fuju_text.so'):
        sidecar = client.with_name(file)
        if args.kind == 'fuju' and sidecar.is_file():
            evidence[file + '_sha256'] = digest(sidecar)
    (output / 'environment.json').write_text(json.dumps(evidence, indent=2) + '\n')
    with tempfile.TemporaryDirectory() as tmp:
        sandbox = Path(tmp)
        profile = sandbox / 'profile'
        # SQLite's -shm is a transient WAL index. The database and WAL are fingerprinted.
        ignore = None if any(key.endswith('-shm') for key in meta['profile_sha256']) else shutil.ignore_patterns('*-shm')
        shutil.copytree(seed / 'profile', profile, ignore=ignore)
        if fingerprints(profile) != meta['profile_sha256']:
            raise RuntimeError('seed changed')
        with open_client(args.kind, client, isolated_environment(sandbox, profile), output, 390, 844, arguments=()) as driver:
            for group in args.groups.split(','):
                driver.targets = set(args.only.split(',')) if args.only else None
                time.sleep(.6)
                capture_group(driver, group)



if __name__ == '__main__':
    main()
