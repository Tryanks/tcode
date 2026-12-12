"""Exercise both compact activity shortcuts using a conversation with a child and linked PR."""

import time

from PIL import Image


def capture_activity(driver):
    def agent_anchor():
        # OCR often joins the numeric count to "subagent" on this 28 px button.
        deadline = time.monotonic() + 55
        while time.monotonic() < deadline:
            for raw in (False, True):
                for line in driver.lines(raw=raw, region=(0, 440, 250, 780)):
                    for word, x, y, w, h in line:
                        if 'subagent' in word.casefold() and 'subagents' not in word.casefold():
                            return x + w // 2, y + h // 2
            time.sleep(.25)
        raise LookupError('The child agent shortcut did not appear above the composer.')

    # A thread is initially represented by a header and loading skeleton. If the
    # initial subscription did not settle, reopen the same thread from its list.
    from compact import threads, conversation
    for attempt in range(3):
        try:
            driver.find_text('Extra spaces', timeout=12)
            break
        except LookupError:
            if attempt == 2:
                raise
            driver.click(22, 26)
            threads(driver)
            conversation(driver)
            driver.find_text('Search notebook titles', y_max=60, timeout=12)

    def shortcuts():
        agent_anchor()
        driver.capture('compact-activity-shortcuts', 'subagent', region=(0, 440, 250, 780))

    def agents():
        driver.click(*agent_anchor())
        try:
            driver.find_text('Subagents', timeout=8)
            driver.capture('compact-activity-agents', 'Waiting to be settled')
        finally:
            driver.key('Escape')

    def pull_requests():
        deadline = time.monotonic() + 12
        while True:
            driver.frame()
            # The linked, open PR is the green icon and number in the toolbar
            # directly above this fixture's composer. A focused agent button
            # changes the neighboring text's OCR after its sheet is dismissed.
            with Image.open(driver.image) as image:
                rgb = image.convert('RGB')
                pixels = []
                for y in range(565, 700):
                    for x in range(120, 245):
                        r, g, b = rgb.getpixel((x, y))
                        if g > r + 22 and g > b + 10:
                            pixels.append((x, y))
            if pixels:
                xs, ys = zip(*pixels)
                driver.click((min(xs) + max(xs)) // 2, (min(ys) + max(ys)) // 2)
                break
            if time.monotonic() >= deadline:
                raise LookupError('The open pull request badge did not appear next to the agent shortcut.')
            time.sleep(.25)
        try:
            driver.find_text('Pull requests', timeout=8)
            driver.capture('compact-activity-pull-requests', 'Link pull request')
        finally:
            driver.key('Escape')

    driver.attempt('compact-activity-shortcuts', shortcuts)
    driver.attempt('compact-activity-agents', agents)
    driver.attempt('compact-activity-pull-requests', pull_requests)
