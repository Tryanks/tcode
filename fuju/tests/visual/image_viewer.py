"""Open the same offline PNG attachment in the full-window viewer in either native client."""

import hashlib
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


def verify_viewer_png(frame, attachment, expected_sha):
    source_sha = hashlib.sha256(attachment.read_bytes()).hexdigest()
    if source_sha != expected_sha:
        raise ValueError("The supplied attachment differs from the capture fixture")
    with Image.open(frame) as raw_screen, Image.open(attachment) as raw_source:
        screen, source = raw_screen.convert("RGB"), raw_source.convert("RGB")
    width, height = screen.size
    scale = min(1, (width - 32) / source.width, (height - 136) / source.height)
    half_w, half_h = source.width * scale / 2, source.height * scale / 2
    expected = (width / 2 - half_w, height / 2 - half_h, width / 2 + half_w, height / 2 + half_h)
    bounds = image_bounds(screen)
    if not bounds or any(abs(a - b) > 1 for a, b in zip(bounds, expected)):
        raise ValueError(f"Observed attachment {bounds} does not occupy its expected centred rectangle {expected}")
    crop = screen.crop(bounds)
    originals = crop.size == source.size
    samples = []
    if originals:
        if ImageChops.difference(crop, source).getbbox():
            raise ValueError("The full-resolution displayed attachment differs from the fixture")
    else:
        # Probe well inside the flat-color regions; rasterizers may filter resampled edges differently.
        for x, y in ((.02, .02), (.50, .18), (.45, .30), (.50, .455), (.35, .60), (.80, .86), (.98, .98)):
            sx, sy = int(x * source.width), int(y * source.height)
            cx, cy = int(x * crop.width), int(y * crop.height)
            rgb = source.getpixel((sx, sy))
            if max(abs(a - b) for a, b in zip(rgb, crop.getpixel((cx, cy)))) > 2:
                raise ValueError(f"Fitted-image sample at {(cx, cy)} differs from fixture pixel {(sx, sy)}")
            samples.append({"source": [sx, sy], "screen": [bounds[0] + cx, bounds[1] + cy], "RGB": list(rgb)})
    match = f"all {source.width * source.height} original pixels" if originals else f"{len(samples)} fitted-image color samples"
    witness = f"{attachment.name} at {bounds} in the {width}x{height} window matches {match} of SHA-256 {source_sha}"
    details = {"png_sha256": hashlib.sha256(frame.read_bytes()).hexdigest(), "attachment_sha256": source_sha,
               "attachment_bounds": list(bounds), "original_dimensions": list(source.size), "all_original_pixels_equal": originals}
    if samples:
        details["samples"] = samples
    return {"captured": True, "witness": witness, "visual_evidence": details}


def capture_viewer(driver, attachment, expected_sha):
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
        if abs((original[0] + original[2]) / 2 - driver.width / 2) > 1:
            raise AssertionError("Original image did not open at the centre of its full-window stage")
        # The compact toolbar truncates the file name. The independently checked PNG
        # color, width and centre identify the open viewer on every viewport.
        driver.capture("image-viewer")
        record = verify_viewer_png(driver.output / "image-viewer.png", attachment, expected_sha)
        driver.results["image-viewer"] = record
        # The first rendition can still be the provisional upscaled thumbnail. Compare
        # the post-keypress image with the full original certified in the saved frame.
        fitted = record["visual_evidence"]["attachment_bounds"]
        driver.key("equal")
        enlarged = visible(min(driver.width - 2, 898))
        if enlarged[2] - enlarged[0] <= fitted[2] - fitted[0]:
            raise AssertionError("Zoom in failed to enlarge the actual attachment")
        driver.key("0")
        driver.key("Escape")
        driver.find_text("Review this notebook", timeout=8)
    driver.attempt("image-viewer", open_image)
