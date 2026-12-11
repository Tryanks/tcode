"""Check each non-default harness tab and catalog through the browser's visible controls."""
from playwright.sync_api import TimeoutError as BrowserTimeout

HARNESSES = {'codex': 'Codex', 'pi': 'Pi', 'opencode': 'OpenCode', 'grok': 'Grok', 'antigravity': 'Antigravity'}
# PluginManagement.source_install opens the package form instead of the catalog.
SOURCE_INSTALL = {'pi', 'opencode', 'antigravity'}
PLUGIN_ROUTES = {}
for key, title in HARNESSES.items():
    PLUGIN_ROUTES['settings-plugins-' + key] = ('plugins', (title,), (
        'No ' + title + ' account has plugins installed yet', title + ': could not list plugins',
        title + ' keeps its plugins', title + ' shares one'))
    if key in SOURCE_INSTALL:
        PLUGIN_ROUTES['settings-add-plugin-package-' + key] = ('plugins', (title, 'Add package'), ('Add a package', 'npm:name'))
    else:
        PLUGIN_ROUTES['settings-browse-plugins-' + key] = ('plugins', (title, 'Browse plugins'), ('Browse ' + title + ' plugins',))


def select_provider(driver, title):
    if driver.width != 390:
        driver.press(title, (255, 62, driver.width, 126))
        return

    from web_settings import locate, normalize, visible_words
    # The original puts a horizontally scrollable 86px viewport in the settings
    # column. Restore its start before searching each tab. A long touch swipe can
    # skip Pi completely, and the final Antigravity title is clipped on the left.
    area = (278, 80, 366, 112)
    driver.page.mouse.move(324, 96)
    driver.page.mouse.wheel(-2000, 0)
    driver.page.wait_for_timeout(300)
    previous = None
    for _ in range(38):
        rows = visible_words(driver.page, area, page_segmentation=7)
        position = locate(rows, title, area)
        if not position:
            for row in rows:
                for word in row:
                    label = normalize(word['text']).strip('0')
                    if len(label) >= 4 and (title.lower().startswith(label) or title.lower().endswith(label)):
                        if label == 'code' and title == 'OpenCode':
                            continue
                        position = (area[0] + (int(word['left']) + int(word['width']) / 2) / 2, 96)
                        break
        if position:
            driver.tap(*position)
            driver.page.wait_for_timeout(400)
            return
        # Stop only after the same pixels persist at the right edge. Later
        # providers remain reachable when a previous session left the bar there.
        current = driver.page.screenshot(clip={'x':278, 'y':80, 'width':88, 'height':32})
        if current == previous:
            break
        previous = current
        driver.page.mouse.wheel(24, 0)
        driver.page.wait_for_timeout(225)
    raise LookupError(f'{title} was not visible while scrolling the 390px provider tab bar.')


def capture_plugin_tabs(driver, targets):
    for key, title in HARNESSES.items():
        installed = 'settings-plugins-' + key
        catalog = ('settings-add-plugin-package-' if key in SOURCE_INSTALL else 'settings-browse-plugins-') + key
        if not {installed, catalog} & targets:
            continue
        try:
            driver.select('plugins')
            driver.wheel(driver.width - 40, 560, -12000)
            select_provider(driver, title)
            if not driver.capture(installed, PLUGIN_ROUTES[installed][2]):
                raise LookupError('The selected harness page did not show ' + title + ' plugin settings.')
            if catalog not in targets:
                continue
            for direction in (0, 420, 440, -1600):
                if direction:
                    driver.wheel(driver.width-38, 540, direction)
                try:
                    driver.press(PLUGIN_ROUTES[catalog][1][1], driver.body, .8)
                    break
                except LookupError:
                    pass
            else:
                from web_settings import visible_narrow_action
                if not visible_narrow_action(driver, 'plugins', PLUGIN_ROUTES[catalog][1][1]):
                    raise LookupError(PLUGIN_ROUTES[catalog][1][1] + ' is missing from the selected ' + title + ' page.')
            driver.capture(catalog, PLUGIN_ROUTES[catalog][2], modal=key in SOURCE_INSTALL)
            if key in SOURCE_INSTALL:
                driver.page.keyboard.press('Escape')
            else:
                driver.wheel(driver.width - 38, 540,-12000)
                driver.press(title, (255,42,driver.width,150), 3)
        except (LookupError, RuntimeError, BrowserTimeout) as error:
            for name in (installed, catalog):
                if name in targets and name not in driver.status:
                    driver.status[name] = {'captured':False, 'witness':str(error)}
                    directory = driver.output / 'failures'
                    directory.mkdir(exist_ok=True)
                    driver.page.screenshot(path=directory/(name + '.png'))
                    (directory/(name + '.txt')).write_text(str(error))
            driver.page.keyboard.press('Escape')
        finally:
            driver.write_results()
