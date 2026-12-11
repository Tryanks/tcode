"""Exercise the real compact thread context menu and the Arrange threads page."""

import time

from native_x11 import normalize


def capture_arrange(driver):
    def locate_thread_list():
        deadline = time.monotonic() + 50
        while time.monotonic() < deadline:
            lines = [" ".join(word[0] for word in line) for line in driver.lines()]
            screen = normalize(" ".join(lines))
            if "search threads" in screen or "by project" in screen or "draft the release" in screen:
                for title in ("Add sample notebooks", "Draft the release notes"):
                    try:
                        return driver.find_text(title, y_min=85, timeout=.1)
                    except LookupError:
                        pass
            elif any(marker in screen for marker in ("ask anything", "type a message", "empty query", "matching letter case")):
                driver.click(24, 26)
            elif "this machine" in screen and "field notes" not in screen:
                driver.click_text("This machine")
            elif "machines" in screen and "fixture desktop" in screen:
                driver.click_text("Fixture desktop")
            time.sleep(.4)
        raise LookupError("The compact fixture's thread list did not open")

    def arrange():
        _, y = locate_thread_list()
        # Use the same point inside the identified row even when glyph widths differ.
        x = driver.width // 4
        driver.input("mousemove", x, y, "click", 3)
        for _ in range(4):
            try:
                driver.find_text("Arrange threads", timeout=2)
                driver.capture("arrange-menu", "Arrange threads")
                driver.click_text("Arrange threads")
                break
            except LookupError:
                driver.scroll(x, min(driver.height - 30, y + 160), 3)
        else:
            raise LookupError("The thread context menu did not show Arrange threads")
        driver.capture("arrange", "Drag a handle to reorder")
    driver.attempt("arrange", arrange)
