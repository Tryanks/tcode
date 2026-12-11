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
                        if 'subagent' in word.casefold():
                            return x + w // 2, y + h // 2
            time.sleep(.25)
        raise LookupError('The child agent shortcut did not appear above the composer.')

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
        x, y = agent_anchor()
        driver.frame()
        with Image.open(driver.image) as image:
            rgb = image.convert('RGB')
            pixels = []
            for cx in range(x + 25, 250):
                for cy in range(y - 10, y + 10):
                    r, g, b = rgb.getpixel((cx, cy))
                    if g > r + 22 and g > b + 10:
                        pixels.append(cx)
                        break
        if not pixels:
            raise LookupError('The open pull request badge did not appear next to the agent shortcut.')
        driver.click((min(pixels) + max(pixels)) // 2, y)
        try:
            driver.find_text('Pull requests', timeout=8)
            driver.capture('compact-activity-pull-requests', 'Linked by you')
        finally:
            driver.key('Escape')

    driver.attempt('compact-activity-shortcuts', shortcuts)
    driver.attempt('compact-activity-agents', agents)
    driver.attempt('compact-activity-pull-requests', pull_requests)
