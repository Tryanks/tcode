"""Observe the production narrow Web command palette and right-hand tools."""

from web_narrow import click_label, observe


def capture_palette_and_tools(page, output, results):
    def record(name, words, timeout=5, region=None):
        results[name] = observe(page, output, name, words, timeout=timeout, region=region)
        return results[name]["captured"]

    # Start from the loaded, grouped thread list and open the ordinary search field.
    observe(page, output, "web-narrow-workspace", ["Add sample"], timeout=60)
    page.wait_for_timeout(2500)
    for enter in (lambda: page.touchscreen.tap(72, 67),
                  lambda: page.keyboard.press("Control+k"),
                  lambda: page.mouse.click(72, 67)):
        enter()
        if record("web-narrow-palette", ["Toggle terminal", "Search commands"], timeout=2,
                  region=(14, 90, 375, 550)):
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
        if record("web-narrow-diff", ["Uncommitted changes", "search.ts"], timeout=4):
            break
        page.keyboard.press("Escape")
    # The three labeled tabs share one full-width surface when shown at 390 px.
    page.touchscreen.tap(108, 20)
    record("web-narrow-plan", ["No steps", "reports a plan"])
    page.touchscreen.tap(194, 20)
    record("web-narrow-pull-requests", ["No linked pull requests", "Link pull request"])
