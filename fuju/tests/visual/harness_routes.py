"""Open an installed ACP Harness and its removal confirmation through the visible controls."""
import time


def open_compact_harnesses(driver):
    deadline = time.monotonic() + 75
    raw = False
    while time.monotonic() < deadline:
        lines = driver.lines(raw=raw)
        raw = not raw
        content = [''.join(c for word in line for c in word[0].lower() if c.isalnum()) for line in lines]
        def visible(term):
            return any(term in line for line in content)
        if visible('searchcommands') or (visible('toggletheme') and
                (visible('opensettings') or visible('checkforharnessupdates') or visible('quickthread'))):
            # Use the command sheet's own Settings action when available.
            # Its focused search editor can consume Escape on native phones.
            try:
                driver.click_text('Open settings', timeout=2)
            except LookupError:
                driver.click(190, 85)
            time.sleep(.4)
            continue
        if visible('addharness') and (visible('codex') or visible('notebookhelper')):
            return
        if visible('general') and (visible('harnesses') or visible('sharedspaces') or
                visible('collaboration') or visible('control')):
            try:
                driver.click_text('Harnesses', y_min=52, timeout=3)
            except LookupError:
                driver.scroll(180, 460, 4)
        elif visible('searchthreads') or visible('addsamplenotebooks') or visible('drafttherelease'):
            driver.click(360, 26)
        elif visible('askanything') or visible('extraspaces') or visible('typeamessage'):
            driver.click(22, 26)
        elif visible('gitplatforms') and visible('maintenance'):
            driver.scroll(180, 460, -14)
        time.sleep(.4)
    raise LookupError('The compact Harnesses list did not open.')


def capture_harness_permissions(driver, compact):
    def open_menu():
        driver.click_text("Codex", x_min=0 if compact else 255, y_min=52, timeout=12)
        region = (0, 50, driver.width, driver.height) if compact else (driver.width // 2 - 380, 60, driver.width // 2 + 380, driver.height)
        driver.find_text("Default permissions", region=region, timeout=12)
        driver.click_text("Approve for me", region=region, timeout=12)
        driver.find_text("Read Only", timeout=10)
        driver.capture("settings-harness-permissions", "Full access")
    driver.attempt("settings-harness-permissions", open_menu)


def capture_installed_acp(driver, compact):
    left = 0 if compact else 255
    region = (left, 52, driver.width, driver.height)
    def scroll_to(label, bounds=region):
        for _ in range(10):
            try:
                return driver.find_text(label, region=bounds, timeout=.8)
            except LookupError:
                driver.scroll((bounds[0] + bounds[2]) // 2, bounds[3] - 100, 3)
        raise LookupError(f'The installed Harness did not show {label!r}.')

    def open_harness():
        driver.click(*scroll_to("Notebook helper"))
        driver.find_text("Launch arguments", region=region, timeout=12)
        driver.capture("settings-harness-acp-installed", "Environment variables", region=region)
    driver.attempt("settings-harness-acp-installed", open_harness)

    def remove_confirmation():
        if not driver.results.get("settings-harness-acp-installed", {}).get("captured"):
            raise LookupError("The installed Harness overview did not open.")
        bounds = (0 if compact else driver.width // 2 - 360, 52,
                  driver.width if compact else driver.width // 2 + 360, driver.height)
        _, y = scroll_to("Remove Notebook helper", bounds)
        # Use the destructive button's actual pixels, since both the row title
        # and its button contain "Remove" and the pink button can evade OCR.
        from PIL import Image
        driver.frame()
        left = driver.width - 150 if compact else driver.width // 2 + 160
        right = driver.width - 12 if compact else driver.width // 2 + 309
        top = max(0, y - 16)
        with Image.open(driver.image) as frame:
            region = frame.convert("RGB").crop((left, top, right, min(driver.height, y + 32)))
            points = [(x, row) for row in range(region.height) for x in range(region.width)
                      if (color := region.getpixel((x, row)))[0] - max(color[1:]) > 14]
        if not points:
            raise LookupError("No destructive action was visible at the end of the installed Harness row.")
        xs, ys = (sorted(values) for values in zip(*points))
        driver.click(left + xs[len(xs) // 2], top + ys[len(ys) // 2])
        driver.find_text("its downloaded files", region=bounds, timeout=8)
        driver.capture("settings-harness-acp-remove", "Cancel", region=bounds)
        driver.key('Escape')
    driver.attempt("settings-harness-acp-remove", remove_confirmation)
