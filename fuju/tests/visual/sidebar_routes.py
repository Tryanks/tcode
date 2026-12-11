"""Exercise the sidebar controls on the same project and open thread in both desktop clients."""

import time

from PIL import Image, ImageChops, ImageStat
from native_x11 import run


def _sidebar(driver):
    run(["import", "-silent", "-window", driver.window, str(driver.image)], driver.env)
    with Image.open(driver.image) as image:
        return image.convert("RGB").crop((8, 153, 245, 365))


def _changed(driver, before, description, region=None):
    deadline = time.monotonic() + 18
    while True:
        after = _sidebar(driver)
        if region:
            after = after.crop(region)
        if max(ImageStat.Stat(ImageChops.difference(before, after)).mean) >= 1:
            return
        if time.monotonic() >= deadline:
            raise RuntimeError(description + " did not alter the visible sidebar rows")
        time.sleep(.25)


def capture_sidebar(driver):
    # Both clients render the same 52px app bar, 255px navigation and native-sized controls.
    driver.find_text("Field Notes", x_max=247, y_max=190, timeout=40)
    driver.find_text("Settled", x_max=247, timeout=50)
    driver.attempt("sidebar-grouped", lambda: driver.capture("sidebar-grouped", "Field Notes"))
    grouped = _sidebar(driver)

    def project_fold():
        driver.click(50, 168)
        _changed(driver, grouped, "folding the project")
        driver.capture("sidebar-project-folded", "Field Notes")
    driver.attempt("sidebar-project-folded", project_fold)
    folded = _sidebar(driver)
    driver.click(50, 168)
    _changed(driver, folded, "expanding the project")
    driver.find_text("Settled", x_max=247, timeout=25)

    def settled_fold():
        x, y = driver.find_text("Settled", x_max=247)
        # The active settled thread remains visible even when its shelf is folded.
        # Check the disclosure glyph itself in this case.
        region = (10, y - 153 - 7, 23, y - 153 + 7)
        before = _sidebar(driver).crop(region)
        driver.click(x, y)
        _changed(driver, before, "folding the settled shelf", region)
        driver.capture("sidebar-settled-folded", "Settled")
    driver.attempt("sidebar-settled-folded", settled_fold)
    driver.click_text("Settled", x_max=247)

    def flat():
        before = _sidebar(driver)
        driver.click(191, 138)
        _changed(driver, before, "switching to flat threads")
        driver.find_text("Field Notes", x_max=247, y_min=190, timeout=25)
        driver.capture("sidebar-flat", "Field Notes")
    driver.attempt("sidebar-flat", flat)
    driver.click(191, 138)

    def collapsed():
        driver.find_text("This machine", x_max=247)
        driver.click(275, 26)
        _changed(driver, grouped, "collapsing the sidebar")
        driver.find_text("Field Notes", x_max=245, y_max=45, timeout=20)
        driver.capture("sidebar-collapsed", "Field Notes")
    driver.attempt("sidebar-collapsed", collapsed)
    driver.click(20, 26)


def prepare_machine_group(source, destination):
    """Extend the common synthetic profile with two saved offline machines."""
    import json
    import shutil
    from pathlib import Path
    from capture import fingerprints

    source, destination = Path(source), Path(destination)
    shutil.copytree(source, destination)
    group = "notebook-lab"
    hosts = [
        {"host_id": host_id, "name": name, "group_id": group, "group_name": "Notebook lab",
         "traverse": ["https://127.0.0.1:9/fixture-manifest"], "addrs": ["127.0.0.1:9"]}
        for host_id, name in [
            ("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "Notebook desk"),
            ("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "Notebook laptop"),
        ]
    ]
    profile = destination / "profile"
    (profile / "hosts.json").write_text(json.dumps(hosts))
    metadata = json.loads((destination / "seed.json").read_text())
    metadata["profile_sha256"] = fingerprints(profile)
    (destination / "seed.json").write_text(json.dumps(metadata, indent=2) + "\n")


def capture_machine_group(driver):
    def picker():
        # Wait until --open-latest has finished navigating before we leave the conversation.
        driver.find_text("Extra spaces", x_min=255, timeout=90)
        driver.click_text("This machine", x_max=250, y_max=156, timeout=30)
        driver.find_text("Notebook lab", timeout=40)
        driver.find_text("Notebook desk", timeout=15)
        driver.find_text("Notebook laptop", timeout=15)
        driver.capture("machines-saved-group", "Notebook lab")
    driver.attempt("machines-saved-group", picker)
    if not driver.results["machines-saved-group"]["captured"]:
        return

    def group():
        driver.click_text("Notebook lab", x_min=255)
        # These are deliberately offline members. The group context appears before the
        # peers finish attempting their connections and fetching project indexes.
        driver.find_text("Machines", x_max=248, y_max=150, timeout=45)
        driver.capture("sidebar-machine-group", "Machines")
    driver.attempt("sidebar-machine-group", group)


def capture_compact_machine_group(driver):
    def picker():
        # A restored conversation can finish opening after the initial empty Threads
        # shell. Only act once either the populated list or conversation has loaded.
        deadline = time.monotonic() + 75
        while time.monotonic() < deadline:
            screen = " ".join(word[0].lower() for line in driver.lines() for word in line)
            if "notebook lab" in screen and "notebook desk" in screen:
                break
            if "search threads" in screen and "add sample notebooks" in screen:
                driver.click(30, 26)
            elif "matching letter case" in screen or "ask anything" in screen:
                driver.click(24, 26)
            time.sleep(.5)
        driver.find_text("Notebook lab", timeout=3)
        driver.find_text("Notebook desk", timeout=10)
        driver.find_text("Notebook laptop", timeout=10)
        driver.capture("compact-machines-saved-group", "Notebook lab")
    driver.attempt("compact-machines-saved-group", picker)
    if not driver.results["compact-machines-saved-group"]["captured"]:
        return

    def group():
        driver.click_text("Notebook lab")
        driver.find_text("Notebook lab", y_max=54, timeout=40)
        driver.find_text("By project", y_max=170)
        driver.find_text("Notebook desk", y_min=140, timeout=90)
        driver.find_text("Notebook laptop", y_min=140, timeout=30)
        driver.capture("compact-sidebar-machine-group", "Notebook lab")
    driver.attempt("compact-sidebar-machine-group", group)
