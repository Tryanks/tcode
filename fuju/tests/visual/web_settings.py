"""Drive settings through the visible UI of an authenticated original or Fuju browser."""
import csv
import io
import json
import os
import re
import subprocess
import time

from PIL import Image, ImageChops, ImageOps, ImageStat
from playwright.sync_api import TimeoutError as BrowserTimeout

from web_narrow import observe, settled_frame
from web_plugins import PLUGIN_ROUTES, capture_plugin_tabs


# These settings are available on the serving machine from an authenticated Web session.
SECTIONS = {
    'general': ('General', ('Appearance',)),
    'remote': ('Remote', ('Accept new devices',)),
    'spaces': ('Shared spaces', ('New space', 'A space shares only the projects')),
    'group': ('Machine group', ('Remote access is off', 'Group code', 'this group', 'No machines', 'Create group')),
    'threads': ('Threads', ('Delete confirmation',)),
    'control': ('Control', ('Available models',)),
    'collaboration': ('Collaboration', ('decision model', 'Model guides')),
    'harnesses': ('Harnesses', ('Add Harness', 'Add harness', 'Claude Code')),
    'git-platforms': ('Git Platforms', ('pull requests',)),
    'usage': ('Usage', ('Claude Code', 'Codex')),
    'plugins': ('Plugins', ('Claude Code', 'Browse plugins')),
    'archived': ('Archived Threads', ('No archived threads',)),
    'computer-use': ('Computer Use', ('Enable computer use',)),
    'maintenance': ('Maintenance', ('Performance', 'Restore default settings')),
}


def words(pixels, region, page_segmentation=11):
    image = Image.open(io.BytesIO(pixels)).convert('L').crop(region)
    if ImageStat.Stat(image).mean[0] < 100:
        image = ImageOps.invert(image)
    image = ImageOps.autocontrast(image).resize((image.width * 2, image.height * 2))
    buffer = io.BytesIO()
    image.save(buffer, format='PNG')
    result = subprocess.run(['tesseract', 'stdin', 'stdout', '--psm', str(page_segmentation), 'tsv'],
                            input=buffer.getvalue(), capture_output=True, check=True,
                            env=dict(os.environ, OMP_THREAD_LIMIT='1'))
    lines = {}
    for word in csv.DictReader(io.StringIO(result.stdout.decode()), delimiter='\t', quoting=csv.QUOTE_NONE):
        if word['level'] == '5' and word['text']:
            key = word['block_num'], word['par_num'], word['line_num']
            lines.setdefault(key, []).append(word)
    return list(lines.values())


def visible_words(page, region, page_segmentation=11):
    left, top, right, bottom = region
    width, height = right - left, bottom - top
    cropped = page.screenshot(clip={'x': left, 'y': top, 'width': width, 'height': height})
    return words(cropped, (0, 0, width, height), page_segmentation)


def normalize(text):
    return re.sub(r'[^a-z0-9]+', '', text.casefold())


def locate(lines, phrase, region):
    phrase = normalize(phrase)
    for line in lines:
        for start, first in enumerate(line):
            for end in range(start, len(line)):
                text = normalize(' '.join(w['text'] for w in line[start:end + 1]))
                clipped = region[2] - region[0] < 170 and len(phrase) > 5 and len(text) >= 4 and (
                    phrase.startswith(text) or (len(text) >= 6 and phrase.startswith(text[:-1])))
                if text != phrase and not clipped:
                    continue
                last = line[end]
                return (region[0] + (int(first['left']) + int(last['left']) + int(last['width'])) / 4,
                        region[1] + (int(first['top']) + int(first['height']) / 2) / 2)
    return None


class Settings:
    def __init__(self, page, output, status, width):
        self.page, self.output, self.status, self.width = page, output, status, width
        self.tap = page.touchscreen.tap if width == 390 else page.mouse.click
        self.nav = (0, 45, 250, 802)
        self.body = (255, 52, width, 844)
        self.advanced = False

    def write_results(self):
        pending = self.output / 'routes.json.tmp'
        pending.write_text(json.dumps(self.status, indent=2) + '\n')
        pending.replace(self.output / 'routes.json')

    def find(self, phrase, region, timeout=2):
        deadline = time.monotonic() + timeout
        while True:
            pos = locate(visible_words(self.page, region), phrase, region)
            if pos:
                return pos
            if time.monotonic() >= deadline:
                raise LookupError(f'{phrase!r} is not visible within {region}')
            self.page.wait_for_timeout(180)

    def press(self, phrase, region, timeout=2):
        pos = self.find(phrase, region, timeout)
        self.tap(*pos)
        self.page.wait_for_timeout(350)

    def wheel(self, x, y, amount):
        self.page.mouse.move(x, y)
        self.page.mouse.wheel(0, amount)
        self.page.wait_for_timeout(450)

    def ensure_open(self):
        footer = (0, 795, 248, 844)
        for _ in range(3):
            lines = visible_words(self.page, footer)
            if locate(lines, 'Back', footer):
                return
            settings = locate(lines, 'Settings', footer)
            if settings:
                self.tap(*settings)
                self.page.wait_for_timeout(500)
                self.advanced = False
                return
            self.page.keyboard.press('Escape')
            self.page.wait_for_timeout(250)

    def select(self, section):
        self.ensure_open()
        label, _ = SECTIONS[section]
        if section in ('computer-use', 'maintenance') and not self.advanced:
            self.press('Advanced', self.nav)
            self.advanced = True
        for amount in (0, 500, -1200):
            if amount:
                self.wheel(160, 600, amount)
            try:
                x, y = self.find(label, self.nav, .8)
                self.tap(x, y)
                self.page.mouse.move(245, 25)
                # The selected row is filled across the sidebar. A desktop pointer over
                # a row also paints it, so move the pointer away before checking it.
                deadline = time.monotonic() + 30
                while time.monotonic() < deadline:
                    pixels = Image.open(io.BytesIO(self.page.screenshot())).convert('RGB')
                    fill = pixels.getpixel((12, round(y)))
                    outer = pixels.getpixel((2, round(y)))
                    if max(abs(a-b) for a,b in zip(fill, outer)) >= 8:
                        break
                    self.page.wait_for_timeout(240)
                self.page.wait_for_timeout(520)
                return
            except LookupError:
                pass
        raise LookupError(f'{label!r} is missing from the settings sidebar')

    def capture(self, name, witnesses, modal=False):
        # With 255 px of navigation, the 390 px client physically clips body labels.
        # Preserve that exact frame first and verify the active body after widening only
        # when its text cannot fit. No additional action changes the selected route.
        pixels = settled_frame(self.page)
        region = (0, 50, self.width, 844) if modal else self.body
        def witness(pixels, region):
            text = '\n'.join(' '.join(w['text'] for w in line) for line in words(pixels, region))
            match = next((v for v in witnesses if normalize(v) in normalize(text)), None)
            if name == 'settings-restore-confirmation' and not re.search(r'(?im)^Cancel$', text):
                match = None
            return match, text
        def verify(pixels, width, region):
            match, text = witness(pixels, region)
            if not match and modal:
                # Isolate the dialog paper from the dimmed workspace. Dark GPUI dialogs
                # otherwise disappear into the page-wide adaptive OCR threshold.
                half_width = 320 if name == 'settings-hosted-space' else 224
                left = max(0, width // 2 - half_width)
                right = min(width, width // 2 + half_width)
                bottom = 840 if name == 'settings-hosted-space' else 744
                match, dialog_text = witness(pixels, (left, 78, right, min(bottom, region[3])))
                text += '\n\nDialog region\n' + dialog_text
            return match, text
        match, text = verify(pixels, self.width, region)
        resized = False
        if not match and self.width == 390:
            self.page.set_viewport_size({'width':1200, 'height':844})
            try:
                full = settled_frame(self.page)
                match, wide_text = verify(full, 1200, (0 if modal else 255, 52, 1200, 844))
                text += '\n\nSame open destination at 1200 × 844\n' + wide_text
                resized = bool(match)
            finally:
                self.page.set_viewport_size({'width':390, 'height':844})
                self.page.wait_for_timeout(550)
            if resized:
                pixels = settled_frame(self.page)
        directory = self.output if match else self.output / 'failures'
        directory.mkdir(exist_ok=True)
        (directory / (name + '.png')).write_bytes(pixels)
        (directory / (name + '.txt')).write_text(text)
        self.status[name] = {'captured':bool(match), 'witness':(match or ' / '.join(witnesses)) +
                             (' (same selected page widened after capture)' if resized else '')}
        self.write_results()
        return bool(match)


def capture_settings(page, output, results, width, targets, fixture_scene, profile):
    driver = Settings(page, output, results, width)
    if not observe(page, output, 'ready', ['Add sample'], timeout=100)['captured']:
        raise RuntimeError('The connected browser did not hydrate the seeded workspace.')
    page.wait_for_timeout(950)
    for attempt in range(3):
        driver.ensure_open()
        try:
            driver.find('General', driver.nav, 5)
            break
        except LookupError:
            page.keyboard.press('Control+,')
            page.wait_for_timeout(700)
    else:
        raise RuntimeError('The connected browser did not enter settings.')
    for section, (label, witnesses) in SECTIONS.items():
        name = 'settings-' + section
        if targets and name not in targets:
            continue
        try:
            driver.select(section)
            driver.capture(name, witnesses)
        except (LookupError, RuntimeError, BrowserTimeout) as error:
            results[name] = {'captured':False, 'witness':str(error)}
            path = output / 'failures'
            path.mkdir(exist_ok=True)
            page.screenshot(path=path / (name + '.png'), timeout=60000)
            (path / (name + '.txt')).write_text(str(error))
            driver.write_results()
    capture_children(driver, targets, fixture_scene, profile)
    capture_plugin_tabs(driver, targets)

# Open child pages using the actual controls at the capture width. A failed entry
# remains a failed capture rather than substituting an image from another viewport.
DETAILS = {
    'settings-device-revoke': ('remote', ('Spare tablet',), ('The device is disconnected', 'Remove «Spare tablet»')),
    'settings-group-device-revoke': ('remote', ('Spare tablet',), ('Remove everywhere', 'from every machine')),
    'settings-hosted-space': ('spaces', ('Notebook space',), ('The link is paused.', 'Delete space')),
    'settings-rename-space': ('spaces', ('Notebook space', 'Rename'), ('Rename space',)),
    'settings-delete-space': ('spaces', ('Notebook space', 'Delete space'), ('The link stops working',)),
    'settings-group-leave': ('group', ('Leave group',), ('The other machines stop admitting devices',)),
    'settings-group-label': ('group', ('Rename',), ('Everyone in the group sees this label.',)),
    'settings-create-space': ('spaces', ('New space',), ('Space name', 'Members run commands')),
    'settings-create-group': ('group', ('Create group',), ('Create a machine group', 'Group name')),
    'settings-join-group': ('group', ('Join group',), ('Join a machine group', 'IP address')),
    'settings-acp-marketplace': ('harnesses', ('Add Harness',), ('Search Harnesses', 'Notebook Assistant')),
    'settings-acp-custom': ('harnesses', ('Add Harness', 'Custom'), ('standard input', 'My Harness')),
    'settings-harness-install': ('harnesses', ('Claude Code',), ('on PATH', 'Install Claude Code')),
    'settings-add-git-platform': ('git-platforms', ('Add Git platform',), ('Azure DevOps',)),
    'settings-git-host': ('git-platforms', ('github.com',), ('Create a personal access token', 'Open the token page', 'Paste a token')),
    'settings-new-collaboration': ('collaboration', ('New collaboration',), ('Choose the decision model', 'Restore template', 'Takes the task')),
    'settings-browse-plugins': ('plugins', ('Browse plugins',), ('No plugins available','Search plugins')),
    'settings-project-thread-rules': ('threads', ('Add project', 'Field Notes'), ('Thread rules for',)),
    'settings-restore-confirmation': ('maintenance', ('Restore defaults',), ('Restore default settings?',)),
    'settings-edit-collaboration': ('collaboration', ('Notebook release review',), ('Coordinate the notebook release',)),
    'settings-model-guide': ('collaboration', ('Notebook reviewer',), ('Start from the expected behavior',)),
    'settings-harness-account': ('harnesses', ('Codex',), ('Field Notes account',)),
    'settings-host-managed': ('git-platforms', ('forgejo.example.invalid',), ('Use this Git platform',)),
}
DETAILS.update(PLUGIN_ROUTES)
CONDITIONAL = set(PLUGIN_ROUTES) | {'settings-device-revoke', 'settings-group-device-revoke', 'settings-edit-collaboration','settings-model-guide','settings-harness-account','settings-host-managed',
    'settings-hosted-space','settings-rename-space','settings-delete-space','settings-group-leave','settings-group-label'}


def capture_children(driver, targets, fixture_scene, profile):
    for name, (section, actions, witnesses) in DETAILS.items():
        if name in PLUGIN_ROUTES or (targets and name not in targets) or (name in CONDITIONAL and name not in targets):
            continue
        try:
            driver.select(section)
            for i, action in enumerate(actions):
                area = driver.body if i == 0 or action == 'Field Notes' else (0, 16, driver.width, 840)
                if i and name in ('settings-rename-space', 'settings-delete-space'):
                    area = (max(0, driver.width // 2 - 320), 78, min(driver.width, driver.width // 2 + 320), 840)
                if action == 'Notebook space' and fixture_scene != 'settings-hosted-space':
                    raise RuntimeError('The separate disposable space fixture is required.')
                if name in ('settings-group-leave','settings-group-label') and fixture_scene != 'settings-web-group':
                    raise RuntimeError('The disposable Notebook team group is required.')
                if action == 'Spare tablet':
                    expected = 'settings-web-group' if name == 'settings-group-device-revoke' else 'settings-web-device'
                    if fixture_scene != expected:
                        raise RuntimeError('The separate disposable device fixture is required.')
                    spare = fixture_spare(profile, expected)
                    open_spare_removal(driver)
                    continue
                choices = {
                    'New collaboration': ('New collaboration','New'),
                    'New space': ('New space','New'),
                    # This fixture contains one paused space. Its status pill stays
                    # visible when the narrow name column has collapsed entirely.
                    'Notebook space': ('Paused', 'Notebook space') if driver.width == 390 else ('Notebook space', 'Paused'),
                    'Add Git platform': ('Add Git platform','Add Git'),
                    'github.com': ('github.com','GitHub','Connect'),
                    'forgejo.example.invalid': ('forgejo.example.invalid', 'Manage', 'Paused'),
                    'Field Notes': ('Field Notes','Quick Chat','Visual fixture'),
                    'Notebook reviewer': ('Written', 'Notebook reviewer'),
                }.get(action, (action,))
                movements = (16000, 900, -700, -16000) if action in ('Add project', 'Restore defaults', 'Leave group') else (0, 520, 520, 520, -1900)
                if driver.width == 390 and action in ('Add project', 'Restore defaults', 'Leave group'):
                    movements = (4000,) * 28
                if driver.width == 390 and section == 'group' and action == 'Rename':
                    # A single-letter-wide warning precedes the fixture's one machine.
                    # Its rename control sits above the Leave group card at the end.
                    movements = (16000, -220, -220, -220, -300, -300)
                previous = None
                for move in movements:
                    if move: driver.wheel(driver.width-35, 645, move)
                    visible = visible_words(driver.page, area)
                    pos = next((point for choice in choices if (point := locate(visible, choice, area))), None)
                    if pos:
                        driver.tap(*pos)
                        driver.page.wait_for_timeout(650)
                        break
                    if visible_narrow_action(driver, section, action):
                        break
                    if driver.width == 390 and action in ('Add project', 'Restore defaults', 'Leave group'):
                        current = driver.page.screenshot(clip={'x':279, 'y':54, 'width':87, 'height':784})
                        if current == previous:
                            raise LookupError(f'{action} remained outside the visible settings column at its lower edge.')
                        previous = current
                else:
                    raise LookupError(f'No visible {action} in {section} at {driver.width} px')
            captured = driver.capture(name, witnesses, modal=True)
            if captured and name in ('settings-device-revoke', 'settings-group-device-revoke'):
                verify_spare_removal(driver, name, profile, spare)
        except (LookupError, RuntimeError, BrowserTimeout) as error:
            driver.status[name] = {'captured':False, 'witness':str(error)}
            path = driver.output / 'failures'
            path.mkdir(exist_ok=True)
            driver.page.screenshot(path=path / (name + '.png'))
            (path / (name + '.txt')).write_text(str(error))
        finally:
            driver.write_results()
            driver.page.keyboard.press('Escape')
            if name in ('settings-rename-space','settings-delete-space'):
                driver.page.keyboard.press('Escape')
            driver.page.wait_for_timeout(240)


def fixture_spare(profile, scene):
    # web_narrow.py cloned this profile into a fresh TemporaryDirectory, verified its
    # hashes and started the loopback host against only that clone.
    if profile.name != 'profile' or not profile.parent.name.startswith('tcode-web-visual-'):
        raise RuntimeError('A temporary browser capture profile is required.')
    document = json.loads((profile / 'traverse.json').read_text())
    devices = document['devices']
    if (len(devices) != 1 or devices[0].get('name') != 'Spare tablet'
            or devices[0].get('platform') != 'Test OS' or document.get('host_name') != 'Field Notes'):
        raise RuntimeError('Unexpected device records in the isolated fixture.')
    if bool(document.get('group')) != (scene == 'settings-web-group'):
        raise RuntimeError('The disposable group fixture does not match this scenario.')
    return devices[0]['id']


def open_spare_removal(driver):
    driver.wheel(driver.width - 32, 640, 1200)
    try:
        _, y = driver.find('Spare tablet', driver.body)
        row = (255, max(53, int(y)-13), driver.width, min(842, int(y)+20))
        driver.press('Remove', row)
    except LookupError:
        if driver.width != 390:
            raise
        # In the 86px card the name runs down one character at a time. The fixture's
        # only offline device is the spare. Click the visible edge of that row's
        # danger button, then independently read its full modal title before submission.
        x, y = driver.find('Offline', driver.body)
        image = Image.open(io.BytesIO(driver.page.screenshot())).convert('RGB')
        red = []
        for px in range(int(x) + 16, driver.width - 12):
            r, g, b = image.getpixel((px, int(y) + 3))
            if r-g > 14 and r-b > 8:
                red.append(px)
        if len(red) < 4:
            raise LookupError('The offline device has no visible Remove control at this width.')
        driver.tap((red[0]+red[-1])/2, y)
        driver.page.wait_for_timeout(650)


def spare_title(driver):
    def named_title(width):
        region = (max(0, width//2-224), 76, min(width, width//2+224), 168)
        text = ' '.join(w['text'] for line in visible_words(driver.page, region) for w in line)
        return 'removesparetablet' in normalize(text)
    if named_title(driver.width):
        return
    if driver.width == 390:
        driver.page.set_viewport_size({'width':1200,'height':844})
        try:
            settled_frame(driver.page)
            if named_title(1200):
                return
        finally:
            driver.page.set_viewport_size({'width':390,'height':844})
            settled_frame(driver.page)
    raise RuntimeError('The title of this alert does not name the disposable Spare tablet.')


def verify_spare_removal(driver, name, profile, device_id):
    area = (0, 50, driver.width, 844)
    spare_title(driver)
    driver.page.keyboard.press('Escape')
    driver.page.wait_for_timeout(500)
    grouped = name == 'settings-group-device-revoke'
    scene = 'settings-web-group' if grouped else 'settings-web-device'
    if fixture_spare(profile, scene) != device_id:
        raise RuntimeError('Cancellation changed the identity of the disposable device.')
    open_spare_removal(driver)
    spare_title(driver)
    cancel_x, y = driver.find('Cancel', area)
    buttons = (0, max(50, int(y)-12), driver.width, min(844, int(y)+14))
    try:
        driver.press('Remove everywhere' if grouped else 'Remove', buttons, 1)
    except LookupError:
        # Some Chromium software renderers paint white-on-red button labels too faint
        # for OCR. The only filled danger control beside Cancel belongs to this alert.
        frame = Image.open(io.BytesIO(driver.page.screenshot())).convert('RGB')
        matches = []
        for x in range(int(cancel_x) + 20, min(int(cancel_x) + 310, driver.width)):
            tones = (frame.getpixel((x, int(y) + offset)) for offset in (-3, 0, 3, 6))
            if any(r > g + 50 and r > b + 35 for r, g, b in tones):
                matches.append(x)
        if len(matches) < 25 or matches[-1] - matches[0] > 200:
            raise LookupError('The named device alert has no single visible danger action.')
        driver.tap((matches[0] + matches[-1]) / 2, y)
    deadline = time.monotonic() + 30
    while True:
        identity = json.loads((profile / 'traverse.json').read_text())
        if grouped:
            removed = any(d['id'] == device_id and d['entry']['state'] == 'removed'
                          for d in identity['group']['devices'])
        else:
            removed = all(d['id'] != device_id for d in identity['devices'])
        if removed:
            break
        if time.monotonic() >= deadline:
            raise RuntimeError('The private host did not persist the named device removal.')
        driver.page.wait_for_timeout(250)
    driver.status[name]['witness'] += '; cancellation preserved Spare tablet and confirmation revoked only the fixture device'


def visible_narrow_action(driver, section, action):
    if section == 'maintenance' and action == 'Restore defaults':
        # This is the only outlined danger control on Maintenance. Use its actual
        # bounds when red-on-white (or red-on-black) text is too faint for OCR.
        left = 255 if driver.width == 390 else driver.width // 2
        region = (left, 52, driver.width, 844)
        frame = Image.open(io.BytesIO(driver.page.screenshot())).crop(region).convert('RGB')
        red, green, blue = frame.split()
        tone = ImageChops.darker(ImageChops.subtract(red, green), ImageChops.subtract(red, blue))
        bounds = tone.point(lambda channel: 255 if channel > 48 else 0).getbbox()
        if bounds:
            x1, y1, x2, y2 = bounds
            if 12 <= x2 - x1 <= 180 and 14 <= y2 - y1 <= 42:
                driver.tap(left + (x1 + x2) / 2, 52 + (y1 + y2) / 2)
                driver.page.wait_for_timeout(550)
                return True
    if driver.width != 390:
        return False
    if section == 'harnesses' and action in ('Claude Code', 'Codex'):
        # The actual provider logos and switch tracks remain visible in the 86px card,
        # even when the adjacent text is completely clipped. Tap the logo, not its switch.
        image = Image.open(io.BytesIO(driver.page.screenshot())).convert('RGB')
        runs = []
        for y in range(155, min(image.height, 670)):
            colored = sum(b > r + 65 and b > g + 30 for r, g, b in
                          (image.getpixel((x, y)) for x in range(295, 362)))
            if colored >= 9:
                if not runs or runs[-1][-1] < y - 2:
                    runs.append([])
                runs[-1].append(y)
        bands = [band for band in runs if 8 <= len(band) <= 35]
        index = 0 if action == 'Claude Code' else 1
        if len(bands) >= 5:
            driver.tap(298, (bands[index][0] + bands[index][-1]) / 2)
            driver.page.wait_for_timeout(550)
            return True
    if (section, action) in (('git-platforms', 'Add Git platform'), ('plugins', 'Browse plugins'), ('plugins', 'Add package')):
        # Read the complete colored band. A 32px Connect control has blue pixels
        # in its last 10 rows too, but it is a different control from the 10px plus.
        image = Image.open(io.BytesIO(driver.page.screenshot())).convert('RGB')
        git = section == 'git-platforms'
        rows = []
        for y in range(75, 795):
            hits = sum(b > r + 55 and b > g + 25 for r,g,b in
                       (image.getpixel((x,y)) for x in (range(284,316) if git else range(281,290))))
            if hits >= (1 if git else 5):
                if not rows or y != rows[-1][-1] + 1:
                    rows.append([])
                rows[-1].append(y)
        min_height, max_height = (7, 13) if git else (24, 38)
        for band in rows:
            if min_height <= len(band) <= max_height:
                driver.tap(297, (band[0] + band[-1]) / 2)
                driver.page.wait_for_timeout(550)
                return True
    return False
