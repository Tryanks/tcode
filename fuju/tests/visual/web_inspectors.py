"""Observe the production narrow Web command palette and right-hand tools."""

from io import BytesIO
import time

from PIL import Image

from web_narrow import click_label, observe


def wait_for_palette_icons(page, output):
    # SVG resources that were not used in the thread list decode asynchronously.
    # At the fixture's 390 × 844 viewport the Theme and Terminal rows put a 16 px
    # glyph here. Capture only once both have painted against the flat row fill.
    deadline = time.monotonic() + 6
    while time.monotonic() < deadline:
        pixels = page.screenshot()
        with Image.open(BytesIO(pixels)) as frame:
            gray = frame.convert("L")
            boxes = [gray.crop((30, y - 12, 54, y + 12)) for y in (352, 455)]
            if all((hi - lo) > 24 for lo, hi in (box.getextrema() for box in boxes)):
                (output / "web-narrow-palette.png").write_bytes(pixels)
                return
        page.wait_for_timeout(150)
    raise RuntimeError("The command palette did not paint its Theme and Terminal icons.")


def verify_responsive_menu(page, output):
    if not observe(page, output, 'web-narrow-workspace', ['Add sample'], timeout=90)['captured']:
        raise RuntimeError('The connected fixture did not hydrate its thread list.')
    page.wait_for_timeout(1500)
    page.touchscreen.tap(90, 199)
    page.wait_for_timeout(750)
    page.touchscreen.tap(275, 26)
    page.wait_for_timeout(400)
    if not observe(page, output, 'selected-thread', ['Add sample'], timeout=8, region=(48,0,305,53))['captured']:
        raise RuntimeError('The selected thread did not open.')
    for delay in (130, 30) * 3:
        for press in (page.touchscreen.tap, page.mouse.click):
            press(340, 26)
            page.wait_for_timeout(150)
            page.mouse.move(101, 402)
            # A hover tooltip is also a popup element. Require a real Git action
            # inside the menu before resizing to exercise the relevant frame host.
            if observe(page, output, 'git-menu-before-resize', ['Push'], timeout=2,
                       region=(240, 35, 390, 170))['captured']:
                break
            page.keyboard.press('Escape')
        else:
            raise RuntimeError('The Git action menu did not show its Push entry.')
        for width in (1200, 390, 800, 390, 1200, 390):
            page.set_viewport_size({'width':width, 'height':844})
            page.wait_for_timeout(delay)
        page.keyboard.press('Escape')
        page.wait_for_timeout(250)
        failed = page.locator('[data-fuju-failed]')
        if failed.count():
            raise RuntimeError(failed.inner_text())


def verify_split_widths(page, output, results):
    if not observe(page, output, 'ready', ['Add sample'], timeout=90)['captured']:
        raise RuntimeError('The split fixture did not hydrate the workspace.')
    page.wait_for_timeout(1500)
    # Both live clients render a 640 px-wide palette at these widths. Search for
    # split actions so a missing row cannot be mistaken for one below the fold.
    for width, expected, forbidden in ((744, 'No matches', 'Split down'), (745, 'Split down', 'Split right'),
                                       (910, 'Split down', 'Split right'), (911, 'Split right', 'No matches')):
        page.set_viewport_size({'width':width, 'height':844})
        page.wait_for_timeout(500)
        region = (width // 2 - 318, 96, width // 2 + 310, 535)
        for open_palette in (lambda: page.touchscreen.tap(72, 67), lambda: page.keyboard.press('Control+k')):
            open_palette()
            if observe(page, output, f'palette-{width}', ['Open settings', 'Toggle terminal'],
                       timeout=3, region=region)['captured']:
                break
        else:
            raise RuntimeError(f'The command palette failed to open at {width} px.')
        page.keyboard.type('>split', delay=40)
        name = f'split-width-{width}'
        results[name] = observe(page, output, name, [expected], timeout=5, region=region, forbidden=[forbidden])
        if not results[name]['captured'] or (width == 911 and 'split down' not in (output / (name + '.txt')).read_text().casefold()):
            raise RuntimeError(f'The palette offered the wrong splits at {width} px.')
        page.keyboard.press('Escape')
        page.wait_for_timeout(500)


def capture_palette_and_tools(page, output, results):
    def record(name, words, timeout=5, region=None):
        results[name] = observe(page, output, name, words, timeout=timeout, region=region)
        return results[name]["captured"]

    # The GPUI comparison opens Search over this selected thread, with the
    # sidebar expanded. A welcome screen behind the scrim is a different scene.
    if not observe(page, output, "web-narrow-workspace", ["Add sample"], timeout=60)['captured']:
        raise RuntimeError('The inspector fixture did not hydrate its thread list.')
    page.wait_for_timeout(2500)
    page.touchscreen.tap(90, 199)
    page.wait_for_timeout(850)
    page.touchscreen.tap(275, 26)
    if not observe(page, output, 'palette-thread', ['Add sample'], timeout=5, region=(48, 0, 305, 53))['captured']:
        raise RuntimeError('The underlying conversation did not open.')
    page.touchscreen.tap(20, 26)
    if not observe(page, output, 'palette-sidebar', ['Search'], timeout=5, region=(8, 48, 220, 92))['captured']:
        raise RuntimeError('The selected thread did not retain the expanded sidebar.')
    for enter in (lambda: page.touchscreen.tap(72, 67),
                  lambda: page.keyboard.press("Control+k"),
                  lambda: page.mouse.click(72, 67)):
        enter()
        if record("web-narrow-palette", ["Toggle terminal", "Search commands"], timeout=2,
                  region=(14, 90, 375, 550)):
            wait_for_palette_icons(page, output)
            break
        page.keyboard.press("Escape")
    page.keyboard.press("Escape")
    page.wait_for_timeout(450)
    # The existing empty thread and toolbar are shared with the GPUI comparison.
    # At this viewport the sidebar is 255 pixels wide and has its toggle at x=275.
    page.touchscreen.tap(90, 199)
    page.wait_for_timeout(850)
    page.touchscreen.tap(275, 26)
    page.wait_for_timeout(450)
    # The overflow control and visible third menu row provide a second path to
    # the tools on platforms where the palette briefly overlaps the toolbar.
    for select in (lambda: click_label(page, "Toggle diff panel", timeout=2),
                   lambda: page.touchscreen.tap(260, 126)):
        page.touchscreen.tap(369, 26)
        page.wait_for_timeout(250)
        select()
        if record("web-narrow-diff", ["export const", "searchKey"], timeout=14):
            break
        page.keyboard.press("Escape")
    # The three labeled tabs share one full-width surface when shown at 390 px.
    page.touchscreen.tap(108, 20)
    record("web-narrow-plan", ["No steps", "reports a plan"])
    page.touchscreen.tap(194, 20)
    record("web-narrow-pull-requests", ["No linked pull requests", "Link pull request"])
