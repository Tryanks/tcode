"""Exercise project picker filtering and path validation through the visible controls."""

import io
import subprocess
import time

from PIL import Image, ImageChops, ImageOps, ImageStat
from native_x11 import normalize


def form_text(image, region, env):
    with Image.open(image) as source:
        crop = source.crop(region).convert("L")
    if ImageStat.Stat(crop).mean[0] < 120:
        crop = ImageOps.invert(crop)
    sample = ImageOps.autocontrast(crop).resize((crop.width * 2, crop.height * 2))
    data = io.BytesIO()
    sample.save(data, format="PNG")
    result = subprocess.run(["tesseract", "stdin", "stdout", "--psm", "6"], input=data.getvalue(),
                            capture_output=True, env={**env, "OMP_THREAD_LIMIT": "1"}, check=True)
    return result.stdout.decode().strip()


def capture_project_forms(window, project_directory):
    width = window.width
    title = (width // 2 - 310, 94, width // 2 + 210, 134)
    input_box = (width // 2 - 308, 139, width // 2 + 306, 176)
    footer = (width // 2 - 304, 555, width // 2 + 305, 639)
    change_box = (width // 2 - 282, 247, width // 2 + 25, 287)

    def wait_for(expected, region):
        deadline = time.monotonic() + 19
        while True:
            window.frame()
            content = form_text(window.image, region, window.env)
            if normalize(expected) in normalize(content):
                return
            if time.monotonic() > deadline:
                raise LookupError(f"Missing {expected!r} in visible form: {content!r}")

    def capture(name, expected, region):
        wait_for(expected, region)
        window.capture(name)
        text = form_text(window.output / (name + ".png"), region, window.env)
        if normalize(expected) not in normalize(text):
            raise LookupError(f"Final frame for {name} lost {expected!r}: {text!r}")
        window.results[name]["witness"] = expected

    def add():
        _, row_y = window.find_text("Field Notes", x_max=245, y_min=120, timeout=35)
        window.click(237, row_y - 30)
        wait_for("Add project", title)

    def change():
        x, y = window.find_text("Field Notes", x_max=245, y_min=120, timeout=35)
        window.input("mousemove", x, y, "click", 3)
        window.input("mousemove", window.width + 15, window.height + 15)
        window.click_text("Change path", timeout=9)
        wait_for("Change path", title)

    def default_add():
        add()
        capture("project-add", "Pick, type or create a folder", footer)

    def create():
        add()
        window.click(450, 150)
        window.input("type", "--clearmodifiers", "Notebook Sample")
        capture("project-add-create", "Creates", footer)

    def filter_and_complete():
        add()
        window.click(450, 150)
        window.input("type", "--clearmodifiers", str(project_directory.parent) + "/Fiel")
        capture("project-add-filter", "already a project", footer)
        window.key("Tab")
        wait_for("Field Notes", input_box)
        capture("project-add-folder", "already a project", footer)

    def default_change():
        change()
        capture("project-change-path", "Move the folder to the new path", change_box)

    def validation():
        change()
        window.click(450, 225)
        window.key("ctrl+a")
        window.key("BackSpace")
        window.key("Return")
        capture("project-change-path-invalid", "Enter a directory path", (287, 290, 901, 395))

    def move():
        change()
        wait_for("Move the folder to the new path", change_box)
        # The original and Fuju both accept a click on the checkmark; its centre
        # aligns with the label's baseline in each client's native frame.
        _, y = window.find_text("folder", region=change_box, timeout=5)
        box = (width // 2 - 304, y - 9, width // 2 - 282, y + 10)
        window.frame()
        with Image.open(window.image) as frame:
            before = frame.convert("RGB").crop(box)
        window.click((box[0] + box[2]) // 2, y)
        capture("project-change-path-move", "Move the folder to the new path", change_box)
        with Image.open(window.output / "project-change-path-move.png") as frame:
            if ImageChops.difference(before, frame.convert("RGB").crop(box)).getbbox() is None:
                raise RuntimeError("The move-files checkbox failed to change")

    for name, op in [("project-add", default_add), ("project-add-create", create),
                     ("project-add-filter", filter_and_complete), ("project-change-path", default_change),
                     ("project-change-path-invalid", validation), ("project-change-path-move", move)]:
        def record(op=op):
            try:
                op()
            finally:
                window.key("Escape")
        window.attempt(name, record)
