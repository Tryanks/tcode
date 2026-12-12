"""Visit the linked PR and inspect results received from the deterministic forge fixture."""
import io
import time
import os
import subprocess
from PIL import Image, ImageOps

from web_narrow import observe
from web_settings import Settings


def capture_review(page, output, status, fixture, width=1200):
    driver = Settings(page, output, status, width)
    narrow = width == 390
    # A 390px browser can clip the desktop dock's tab titles. Navigate through
    # the full toolbar, then return to the requested viewport before recording.
    if narrow:
        page.set_viewport_size({'width': 1200, 'height': 844})
        page.wait_for_timeout(600)
    toolbar = (600, 0, 1200, 54)
    panel = (0 if narrow else 600, 45, width, 844)
    def files():
        # OCR the exact painted filename. In this panel a full-page sparse text
        # search groups the filename, counts, branch names and patch as one line.
        deadline = time.monotonic() + 65
        while time.monotonic() < deadline:
            pixels = page.screenshot()
            with Image.open(io.BytesIO(pixels)) as image:
                for region in ([(0, 160, width, 430), panel] if narrow else [(650,303,744,333), (921,241,1200,378), panel]):
                    crop = ImageOps.autocontrast(image.convert('L').crop(region))
                    if crop.getpixel((0,0)) < 110:
                        crop = ImageOps.invert(crop)
                    crop = crop.resize((crop.width * 3, crop.height * 3))
                    out = io.BytesIO()
                    crop.save(out, format='PNG')
                    result = subprocess.run(['tesseract','stdin','stdout','--psm','6'], input=out.getvalue(),
                                            env=dict(os.environ, OMP_THREAD_LIMIT='1'), capture_output=True, check=True)
                    text = result.stdout.decode()
                    if 'search.ts' in text.lower() or 'export const searchable' in text.lower():
                        (output / 'web-review-files.png').write_bytes(pixels)
                        (output / 'web-review-files.txt').write_text(text)
                        status['web-review-files'] = dict(captured=True, witness='search.ts or its loaded diff from the local PR read fixture')
                        driver.write_results()
                        return
            page.wait_for_timeout(350)
        raise LookupError('The fixture filename and diff were absent from the PR panel.')

    def record(name, words, region=panel):
        status[name] = observe(page, output, name, words, region=region, timeout=60)
        driver.write_results()
        if not status[name]['captured']:
            raise LookupError(f'{name}: {words} were not visible')

    sidebar = (0,110,252,790)
    observe(page, output, 'review-workspace-ready', ['Add sample', 'Search notebook'], region=sidebar, timeout=50)
    try:
        driver.press('Search', sidebar, 8)
    except LookupError:
        driver.press('Settled', sidebar, 40)
        driver.press('Search', sidebar, 20)
    driver.press('Search', (0,30,247,125), 12)
    driver.press('Toggle diff panel', (278,95,921,555), 60)
    driver.press('Pull requests', toolbar, 20)
    driver.press('Normalize notebook search', (600,45,1200,844), 25)
    if narrow:
        # The chat header's sidebar button removes the 256px navigator.
        navigator_header = (0, 0, 250, 51)
        for click in (driver.tap, page.mouse.click):
            click(275, 26)
            try:
                driver.find('Field Notes', navigator_header, 5)
                break
            except LookupError:
                continue
        else:
            raise LookupError('The thread header did not move to the left edge after collapsing the sidebar.')
        page.set_viewport_size({'width': width, 'height': 844})
        page.wait_for_timeout(650)
    files()
    review_bar = (0, 198, width, 241) if narrow else (679, 196, 926, 243)
    review_at = driver.find('Review', review_bar, 18)
    for click in ([driver.tap, page.mouse.click] if narrow else [driver.tap]):
        click(*review_at)
        try:
            driver.find('Summarize your review', (0, 12, width, 844), 6)
            break
        except LookupError:
            continue
    record('web-review-summary', ['Submit general feedback', 'Summarize your review'], region=(0, 60, width, 844))
    driver.press('Approve', (0, 60, width, 844), 15)
    record('web-review-approve', ['Give your approval'], region=(0, 60, width, 844))
    page.keyboard.press('Escape')
    driver.press('Conversation', panel, 18)
    record('web-review-conversation', ['Make notebook titles searchable'])
    for y, match, state in (
        (219, 'field-reader', 'web-review-reviewers'),
        (243, 'documentation', 'web-review-labels'),
    ):
        if narrow:
            row = 'Reviewers' if state.endswith('reviewers') else 'Labels'
            _, y = driver.find(row, (0, 100, width, 500), 15)
        driver.press('Edit', (0 if narrow else 720, y - 12, width if narrow else 912, y + 12), 15)
        record(state, [match], region=(0 if narrow else 570, 55, width, 830))
        page.keyboard.press('Escape')
        driver.find('Make notebook titles searchable', panel, 12)
    assert {'files', 'conversation', 'action_state', 'label_candidates', 'reviewer_candidates'} <= set(fixture.reads), fixture.reads
