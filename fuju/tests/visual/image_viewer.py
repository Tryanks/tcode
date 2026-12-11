"""Open the same offline PNG attachment in the full-window viewer in either native client."""

import json
import time

from PIL import Image, ImageChops, ImageDraw


def write_image_fixture(profile, project):
    source = project / "Notebook cover.png"
    image = Image.new("RGB", (720, 360), "#1d6286")
    brush = ImageDraw.Draw(image)
    brush.rectangle((50, 50, 670, 310), fill="#edf2e9")
    brush.rectangle((90, 95, 630, 125), fill="#324f4b")
    brush.rectangle((90, 155, 536, 173), fill="#829486")
    brush.rectangle((90, 204, 439, 222), fill="#829486")
    brush.rectangle((90, 252, 581, 270), fill="#829486")
    image.save(source)
    log = profile / "filter-notes.jsonl"
    rows = [json.loads(line) for line in log.read_text().splitlines()]
    for record in rows:
        event = record["event"]
        if event.get("id") == "question":
            event["content"]["attachments"] = [str(source)]
            event["content"]["text"] = "Review this notebook cover."
        elif event.get("id") == "answer":
            event["content"]["text"] = "The notebook cover is attached."
    log.write_text("".join(json.dumps(record) + "\n" for record in rows))


def image_bounds(image):
    channels = image.convert("RGB").split()
    mask = None
    for channel, target in zip(channels, (29, 98, 134)):
        match = channel.point(lambda value: 255 if abs(value - target) <= 3 else 0)
        mask = match if mask is None else ImageChops.multiply(mask, match)
    return mask.getbbox()


def capture_viewer(driver):
    if driver.width < 500:
        try:
            driver.find_text("Review this notebook", timeout=2)
        except LookupError:
            from compact import conversation
            conversation(driver)
    driver.find_text("Review this notebook", timeout=75)

    def visible(minimum_width):
        until = time.monotonic() + 45
        while time.monotonic() < until:
            driver.frame()
            with Image.open(driver.image) as image:
                box = image_bounds(image)
            if box and box[2] - box[0] >= minimum_width:
                return box
            time.sleep(.3)
        raise LookupError("Attachment pixels did not reach the requested size")

    def open_image():
        tile = visible(64)
        driver.click((tile[0] + tile[2]) // 2, (tile[1] + tile[3]) // 2)
        original = visible(min(driver.width - 33, 719))
        driver.capture("image-viewer", "Notebook cover")
        driver.key("equal")
        enlarged = visible(min(driver.width - 2, 898))
        if enlarged[2] - enlarged[0] <= original[2] - original[0]:
            raise AssertionError("Zoom in failed to enlarge the actual attachment")
        driver.key("0")
        driver.key("Escape")
        driver.find_text("Review this notebook", timeout=8)
    driver.attempt("image-viewer", open_image)
