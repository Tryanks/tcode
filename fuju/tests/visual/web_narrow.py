"""Capture the production browser client against an isolated authenticated loopback host."""

import argparse
from contextlib import ExitStack
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import secrets
import shutil
import socket
import subprocess
import time
from urllib.request import urlopen

from PIL import Image, ImageChops, ImageOps, ImageStat
from playwright.sync_api import sync_playwright

from capture import digest, fingerprints, isolated_environment
from session_bus import private_bus, stop_group
from web_profile import browser_profile


def free_port():
    with socket.socket() as sock:
        sock.bind(('127.0.0.1', 0))
        return sock.getsockname()[1]


def settled_frame(page):
    # The first frame with text can still be missing asynchronous SVGs or midway
    # through the GPUI tab-strip transition after a resize. Ignore a blinking caret.
    page.wait_for_timeout(700)
    previous = Image.open(io.BytesIO(page.screenshot())).convert('RGB')
    deadline = time.monotonic() + 12
    quiet = samples = 0
    while samples < 4 or time.monotonic() < deadline:
        page.wait_for_timeout(300)
        samples += 1
        pixels = page.screenshot()
        current = Image.open(io.BytesIO(pixels)).convert('RGB')
        delta = ImageChops.difference(previous, current).convert('L')
        # GPUI's hover/focus animation can change a few shades between frames
        # even after every control has reached its final bounds.
        changed = sum(delta.histogram()[16:])
        quiet = quiet + 1 if changed <= current.width * current.height * .001 else 0
        if quiet >= 2:
            return pixels
        previous = current
    raise RuntimeError(f'The browser view still moved at {changed} pixels between frames.')


def observe(page, output, name, alternatives, timeout=60, region=None, forbidden=()):
    deadline = time.monotonic() + timeout
    pixels = page.screenshot()
    settled = False
    while True:
        with Image.open(io.BytesIO(pixels)) as frame:
            im = frame.convert('L')
            if region:
                im = im.crop(region)
            if ImageStat.Stat(im).mean[0] < 100:
                im = ImageOps.invert(im)
            enlarged = ImageOps.autocontrast(im).resize((im.width * 2, im.height * 2))
            stream = io.BytesIO()
            enlarged.save(stream, format='PNG')
        text = subprocess.run(['tesseract', 'stdin', 'stdout', '--psm', '11'], input=stream.getvalue(),
                              env=dict(os.environ, OMP_THREAD_LIMIT='1'), capture_output=True, check=True).stdout.decode()
        witness = next((item for item in alternatives if item.casefold() in ' '.join(text.casefold().split())), None)
        if witness and not any(term.casefold() in text.casefold() for term in forbidden):
            if name.startswith(('web-narrow-', 'web-desktop-')) and not settled:
                pixels = settled_frame(page)
                settled = True
                continue
            (output / (name + '.png')).write_bytes(pixels)
            (output / (name + '.txt')).write_text(text)
            return {'captured': True, 'witness': witness}
        if time.monotonic() > deadline:
            failures = output / 'failures'
            failures.mkdir(exist_ok=True)
            (failures / (name + '.png')).write_bytes(pixels)
            (failures / (name + '.txt')).write_text(text)
            return {'captured': False, 'witness': ' / '.join(alternatives)}
        page.wait_for_timeout(600)
        pixels = page.screenshot()
        settled = False


def click_label(page, label, timeout=7, locate_only=False, mouse=False):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        image = Image.open(io.BytesIO(page.screenshot())).convert('L')
        if ImageStat.Stat(image).mean[0] < 100:
            image = ImageOps.invert(image)
        data = io.BytesIO()
        ImageOps.autocontrast(image).resize((image.width * 2, image.height * 2)).save(data, 'PNG')
        tsv = subprocess.run(['tesseract','stdin','stdout','--psm','11','tsv'], input=data.getvalue(),
                             env=dict(os.environ, OMP_THREAD_LIMIT='1'), capture_output=True, check=True).stdout.decode()
        lines = {}
        for item in csv.DictReader(io.StringIO(tsv), delimiter='\t', quoting=csv.QUOTE_NONE):
            if item['level'] == '5':
                lines.setdefault((item['block_num'],item['par_num'],item['line_num']), []).append(item)
        for words in lines.values():
            for pos in range(len(words)):
                end = pos + len(label.split())
                subset = words[pos:end]
                if ' '.join(w['text'] for w in subset).casefold().strip('.,;') == label.casefold():
                    x0 = int(subset[0]['left'])
                    x1 = int(subset[-1]['left']) + int(subset[-1]['width'])
                    y = int(subset[0]['top']) + int(subset[0]['height']) / 2
                    if not locate_only:
                        press = page.mouse.click if mouse else page.touchscreen.tap
                        press((x0 + x1) / 4, y / 2)
                    return True
        page.wait_for_timeout(350)
    return False


def inspect_fuju_panels(page, output, results):
    # Keep the original touch viewport throughout: the toolbar and its PTY do
    # not need a desktop-size transition to open a drawer on narrow Web.
    if click_label(page, 'Search', timeout=1, locate_only=True):
        page.touchscreen.tap(275, 26)
    def choose(command):
        page.keyboard.press('Control+k')
        if click_label(page, command, timeout=4):
            return True
        page.keyboard.press('Escape')
        if not click_label(page, 'Search', timeout=1):
            page.touchscreen.tap(20, 26)
            page.wait_for_timeout(500)
            page.touchscreen.tap(72, 67)
        if not click_label(page, command, timeout=4):
            return False
        if click_label(page, 'Search', timeout=1, locate_only=True):
            page.touchscreen.tap(275, 26)
        return True

    def capture(name, witnesses, timeout=10):
        results[name] = observe(page, output, name, witnesses, timeout=timeout)
        return results[name]['captured']

    if choose('Toggle terminal'):
        if not capture('web-narrow-terminal', ['tcode-visual-terminal', 'bash'], timeout=3):
            # The split reserves 245 pixels at the bottom. New PTY is beside its Close button.
            page.touchscreen.tap(338, 624)
            capture('web-narrow-terminal', ['tcode-visual-terminal', 'bash'], timeout=18)
        page.touchscreen.tap(369, 624)
    if choose('Toggle diff panel'):
        capture('web-narrow-diff', ['Uncommitted changes', 'search.ts', 'export const'])
        if click_label(page, 'Plan'):
            capture('web-narrow-plan', ['No plan', 'Plan steps', 'No steps'])
        if click_label(page, 'Pull requests'):
            capture('web-narrow-pull-requests', ['No linked pull requests', 'Link pull request'])


def inspect_panels(page, output, results):
    def palette(command):
        # Each tool is activated through the visible Actions list on both clients.
        page.touchscreen.tap(20, 26)
        page.wait_for_timeout(400)
        page.touchscreen.tap(72, 67)
        page.wait_for_timeout(400)
        if not click_label(page, command):
            page.keyboard.press('Escape')
            return False
        page.wait_for_timeout(400)
        page.touchscreen.tap(275, 26)
        page.wait_for_timeout(400)
        return True

    def snapshot(name, witnesses):
        page.set_viewport_size({'width':390, 'height':844})
        page.wait_for_timeout(800)
        results[name] = observe(page, output, name, witnesses, timeout=5)
        page.set_viewport_size({'width':1200, 'height':844})
        page.wait_for_timeout(500)

    # Full desktop toolbars help select routes even when a mobile web viewport clips a label.
    # All evidence is then observed from the same 390×844 viewport used on entry.
    page.set_viewport_size({'width':1200, 'height':844})
    page.wait_for_timeout(600)
    palette('Toggle terminal')
    snapshot('web-narrow-terminal', ['terminal','bash','tcode-visual-terminal'])
    if not results['web-narrow-terminal']['captured']:
        # A new remote terminal may initially have no PTY. Create it through the real toolbar.
        page.set_viewport_size({'width':390,'height':844})
        page.wait_for_timeout(500)
        page.touchscreen.tap(338, 18)
        page.wait_for_timeout(1500)
        page.set_viewport_size({'width':1200, 'height':844})
        snapshot('web-narrow-terminal', ['terminal','bash','tcode-visual-terminal'])
    palette('Toggle terminal')
    palette('Toggle diff panel')
    snapshot('web-narrow-diff', ['export const', 'searchKey'])
    if click_label(page, 'Plan'):
        snapshot('web-narrow-plan', ['No plan', 'Plan steps', 'No steps'])
    if click_label(page, 'Pull requests'):
        snapshot('web-narrow-pull-requests', ['No linked pull requests', 'Link pull request'])
    page.set_viewport_size({'width':390, 'height':844})


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--kind', choices=('gpui', 'fuju'), required=True)
    for arg in ('client', 'seed', 'output'):
        cli.add_argument('--' + arg, required=True, type=Path)
    cli.add_argument('--panels', action='store_true')
    cli.add_argument('--auth-states', action='store_true', help='record login to an already configured disposable host')
    cli.add_argument('--review-workspace', action='store_true', help='visit a linked pull request using a local read fixture')
    cli.add_argument('--review-width', type=int, choices=(390, 1200), help='viewport for the linked PR fixture')
    cli.add_argument('--desktop-workspace', action='store_true', help='visit the 1200 × 844 non-touch browser workspace and tools')
    cli.add_argument('--desktop-draft-picker', action='store_true', help='visit project selection on the wide browser welcome page')
    cli.add_argument('--settings-width', type=int, choices=(390, 1200), help='visit connected browser settings at this viewport width')
    cli.add_argument('--settings-routes', help='optional comma-separated browser settings destinations')
    cli.add_argument('--stable-settings-profile', action='store_true', help='use an exclusive repeatable path for views that display the data directory')
    cli.add_argument('--dock-boundaries', action='store_true', help='measure covered and docked Web panels around the 648 px breakpoint')
    cli.add_argument('--split-boundaries', action='store_true', help='check the real command palette at the original split-pane limits')
    cli.add_argument('--inspectors-only', action='store_true', help='capture the narrow toolbar and palette')
    cli.add_argument('--terminal-only', action='store_true', help='verify a real shell and commands from dismissed Fuju menus')
    cli.add_argument('--terminal-input', choices=('mouse', 'touch'), default='mouse')
    cli.add_argument('--resize-only', action='store_true', help='resize the connected Web app with its native header menu open')
    cli.add_argument('--chromium', default=shutil.which('chromium'))
    cli.add_argument('--verify-site', type=Path, help='verify the two loaded Fuju WebAssembly modules against a published wwwroot')
    cli.add_argument('--source-binary', type=Path, help='Underlying executable when --client is a loader wrapper')
    args = cli.parse_args()
    if args.verify_site and args.kind != 'fuju':
        cli.error('--verify-site applies to the Fuju WebAssembly client')
    if args.review_width and not args.review_workspace:
        cli.error("--review-width requires --review-workspace")
    width = args.review_width or args.settings_width or (1200 if args.desktop_workspace or args.desktop_draft_picker or args.review_workspace else 390)
    touch = width == 390
    output, seed, executable = (value.resolve() for value in (args.output, args.seed, args.client))
    output.mkdir(parents=True, exist_ok=True)
    meta = json.loads((seed / 'seed.json').read_text())
    status = {}
    with browser_profile(meta, width, args.stable_settings_profile) as base, ExitStack() as resources:
        profile = base / 'profile'
        # SQLite's -shm is a transient WAL index. The database and WAL are fingerprinted.
        ignore = None if any(key.endswith('-shm') for key in meta['profile_sha256']) else shutil.ignore_patterns('*-shm')
        shutil.copytree(seed / 'profile', profile, ignore=ignore)
        if fingerprints(profile) != meta['profile_sha256']:
            raise RuntimeError('seed has changed')
        env = resources.enter_context(private_bus(isolated_environment(base, profile), output / 'session-bus.log'))
        tcp = free_port()
        origin = f'http://127.0.0.1:{tcp}'
        command = [str(executable), 'serve', '--name', 'Field Notes', '--data-dir', str(profile),
                   '--traverse', 'off', '--port', str(free_port()), '--browser-listen', f'127.0.0.1:{tcp}']
        host = subprocess.Popen(command, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                                start_new_session=True)
        try:
            for _ in range(100):
                try:
                    with urlopen(origin + '/auth/state', timeout=1) as reply:
                        assert not json.load(reply)['configured']
                    break
                except OSError:
                    time.sleep(.2)
            else:
                raise RuntimeError('headless did not start')
            with sync_playwright() as pw:
                # Chromium and the host share the private capture bus. Keep the browser's
                # usual font and OS environment when choosing its renderer.
                browser_env = {**os.environ, 'DBUS_SESSION_BUS_ADDRESS': env['DBUS_SESSION_BUS_ADDRESS'],
                               'XDG_RUNTIME_DIR': env['XDG_RUNTIME_DIR']}
                browser = pw.chromium.launch(executable_path=args.chromium, env=browser_env, args=[
                    '--enable-unsafe-swiftshader', '--use-angle=swiftshader', '--disable-webgpu', '--ignore-gpu-blocklist'])
                options = dict(viewport={'width':width, 'height':844}, device_scale_factor=1,
                               is_mobile=touch, has_touch=touch, color_scheme=meta['theme'], locale='en-US')
                context = browser.new_context(**options)
                # GPUI supports both WebGPU and WebGL2. Select its software-supported renderer in CI.
                context.add_init_script("Object.defineProperty(navigator,'gpu',{get:()=>undefined})")
                preferences = json.dumps({'appearance':meta['theme'], 'language':'en', 'sidebar_layout':'grouped'})
                context.add_init_script('localStorage.setItem("tcode.preferences",' + json.dumps(preferences) + ')')
                page = context.new_page()
                page.set_default_timeout(60000)
                expected = {}
                loaded = set()
                if args.verify_site:
                    framework = args.verify_site / '_framework'
                    for pattern in ('Tcode.*.wasm', 'dotnet.native.*.wasm'):
                        module, = framework.glob(pattern)
                        expected[f'{origin}/_framework/{module.name}'] = module

                    def saw_module(reply):
                        if reply.ok and reply.url in expected:
                            loaded.add(reply.url)

                    page.on('response', saw_module)
                if args.terminal_only:
                    from web_terminal import TerminalCommands, capture_terminal
                    commands = TerminalCommands(page)
                if args.review_workspace:
                    from web_review_fixture import ReviewFixture, fingerprint as review_fingerprint
                    review = ReviewFixture(page)
                page.goto(origin, wait_until='domcontentloaded')
                form = page.locator('#auth')
                password = form.locator('input[name=password]')
                password.wait_for()
                page.screenshot(path=output / 'browser-sign-in.png')
                status['browser-sign-in'] = {'captured':True, 'witness':'password setup form visible'}
                value = secrets.token_urlsafe(24)
                password.fill(value)
                form.locator('input[name=confirm]').fill(value)
                form.locator('button').click()
                form.wait_for(state='detached', timeout=60000)
                page.locator('canvas').first.wait_for(timeout=60000)

                if args.verify_site:
                    deadline = time.monotonic() + 60
                    while loaded != expected.keys() and time.monotonic() < deadline:
                        page.wait_for_timeout(250)
                    if loaded != expected.keys():
                        raise RuntimeError(f'The page did not load the published modules: {expected.keys() - loaded}')
                    module_hashes = {}
                    for url, module in expected.items():
                        response = context.request.get(url)
                        try:
                            actual = hashlib.sha256(response.body()).hexdigest()
                            if not response.ok or actual != digest(module):
                                raise RuntimeError(f'The serving headless binary contains a different {module.name}')
                            module_hashes[module.name] = actual
                        finally:
                            response.dispose()

                evidence = {**meta, 'kind':args.kind, 'geometry':[width,844], 'client_sha256':digest(args.source_binary or executable),
                            'fixture_scene':meta.get('scene'), 'scene':('browser-authentication' if args.auth_states else 'browser-settings' if args.settings_width else 'browser-review-fixture' if args.review_workspace else 'desktop-web' if args.desktop_workspace or args.desktop_draft_picker else 'narrow-web'), 'touch':touch, 'scale':1, 'chromium':browser.version}
                if args.review_workspace:
                    evidence['review_fixture_sha256'] = review_fingerprint()
                if args.verify_site:
                    evidence['web_modules_sha256'] = module_hashes
                if args.stable_settings_profile:
                    evidence['displayed_profile_path'] = str(profile)
                (output / 'environment.json').write_text(json.dumps(evidence, indent=2) + '\n')

                def capture(name, words, **options):
                    status[name] = observe(page, output, name, words, **options)

                if args.auth_states:
                    from web_auth import capture_auth
                    capture_auth(browser, origin, options, output, status)
                elif args.review_workspace:
                    from web_review import capture_review
                    try:
                        capture_review(page, output, status, review, width)
                    except Exception:
                        page.screenshot(path=output / 'review-debug.png')
                        raise
                    finally:
                        (output / 'review-reads.json').write_text(json.dumps(review.reads, indent=2) + '\n')
                elif args.desktop_draft_picker:
                    from web_desktop import capture_draft_project_picker
                    capture_draft_project_picker(page, output, status)
                elif args.desktop_workspace:
                    from web_desktop import capture_desktop
                    capture_desktop(page, output, status)
                elif args.settings_width:
                    from web_settings import capture_settings
                    targets = (args.settings_routes or '').split(',')
                    capture_settings(page, output, status, width, set(filter(None, targets)), meta.get('scene'), profile)
                elif args.split_boundaries:
                    from web_inspectors import verify_split_widths
                    verify_split_widths(page, output, status)
                elif args.resize_only:
                    from web_inspectors import verify_responsive_menu
                    verify_responsive_menu(page, output)
                elif args.terminal_only:
                    capture_terminal(page, output, status, commands, args.terminal_input)
                elif args.inspectors_only or args.dock_boundaries:
                    from web_inspectors import capture_palette_and_tools
                    capture_palette_and_tools(page, output, status)
                    if args.dock_boundaries:
                        from web_dock import verify_boundaries
                        verify_boundaries(page, output, status)
                else:
                    capture('web-narrow-workspace', ['Add sample','Draft the release'], timeout=150)
                    # Rows can arrive before hydration and role negotiation have finished.
                    page.wait_for_timeout(3500)
                    capture('web-narrow-workspace', ['continue','build','ask','checkout'], timeout=45,
                            region=(255,130,390,800), forbidden=('view only','no active','devices view'))
                    page.touchscreen.tap(45, 823)
                    capture('web-narrow-settings', ['Archived Threads','Collaboration'], timeout=15)
                    page.touchscreen.tap(45, 823)
                    page.wait_for_timeout(450)
                    if not click_label(page,'Add sample',timeout=4):
                        page.touchscreen.tap(95, 198)
                    page.wait_for_timeout(800)
                    page.touchscreen.tap(275, 26)
                    page.wait_for_timeout(650)
                    if args.kind == 'fuju':
                        # On a fresh machine a draft may temporarily own the title while the index loads.
                        # The recent-thread item opens the very same seeded thread from that screen.
                        click_label(page, 'Add sample notebooks', timeout=2)
                    capture('web-narrow-thread', ['sample note','sample','search notebook'], timeout=9,region=(0,0,390,125))
                    page.touchscreen.tap(20, 26)
                    page.wait_for_timeout(450)
                    page.touchscreen.tap(72, 67)
                    capture('web-narrow-palette', ['Toggle terminal', 'Search threads','command'], timeout=8)
                    page.keyboard.press('Escape')
                    page.wait_for_timeout(400)
                    page.touchscreen.tap(275, 26)
                    if args.panels:
                        if args.kind == 'fuju':
                            inspect_fuju_panels(page, output, status)
                        else:
                            inspect_panels(page, output, status)
                browser.close()
        finally:
            stop_group(host)
            (output / 'routes.json').write_text(json.dumps(status, indent=2) + '\n')



if __name__ == '__main__':
    main()
