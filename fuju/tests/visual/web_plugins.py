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


def capture_plugin_tabs(driver, targets):
    tab_bar = (255, 62, driver.width, 126)
    for key, title in HARNESSES.items():
        installed = 'settings-plugins-' + key
        catalog = ('settings-add-plugin-package-' if key in SOURCE_INSTALL else 'settings-browse-plugins-') + key
        if not {installed, catalog} & targets:
            continue
        try:
            driver.select('plugins')
            driver.wheel(driver.width - 40, 560, -12000)
            for scrolling in range(10):
                try:
                    driver.press(title, tab_bar, .5)
                    break
                except LookupError:
                    if driver.width != 390 or scrolling == 9:
                        raise
                    driver.page.mouse.move(325, 95)
                    driver.page.mouse.wheel(64, 0)
                    # A real finger gesture also covers platforms that route horizontal
                    # swipes separately from wheel input. Stay inside the 86px tab strip.
                    cdp = driver.page.context.new_cdp_session(driver.page)
                    try:
                        cdp.send('Input.dispatchTouchEvent', {'type':'touchStart','touchPoints':[{'x':359,'y':95}]})
                        for x in (347,335,323,311,299,287):
                            cdp.send('Input.dispatchTouchEvent', {'type':'touchMove','touchPoints':[{'x':x,'y':95}]})
                        cdp.send('Input.dispatchTouchEvent', {'type':'touchEnd','touchPoints':[]})
                    finally:
                        cdp.detach()
                    driver.page.wait_for_timeout(350)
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
