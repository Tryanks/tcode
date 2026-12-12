"""Exercise the context meter through its on-screen controls and real provider catalog."""

from PIL import Image


def meter(window, editable=False):
    if window.width < 500:
        if window.kind == "gpui":
            window.click(339, window.height - 32)
        else:
            # A longer model label moves the first-row meter to the right.
            window.click(209 if editable else 170, window.height - 34)
        return
    y = window.height - 77
    window.frame()
    with Image.open(window.image) as frame:
        image = frame.convert("L")
        # A sixteen-pixel separator precedes the meter after the variable-width model chip.
        def divider(x):
            return min(abs(2 * image.getpixel((x, row)) - image.getpixel((x-1, row))
                           - image.getpixel((x+1, row))) for row in range(y-6, y+7))
        x = max(range(481, 731), key=divider)
    window.click(x + 19, y)


def capture_editable(window):
    compact = window.width < 500
    def usage():
        meter(window, editable=True)
        window.capture("composer-context-observed", "Total processed", region=(0 if compact else 350, 180, window.width, window.height))
    window.attempt("composer-context-observed", usage)

    def editor():
        # The pencil follows the caption in the pane, on the bottom half of both layouts.
        x, y = window.find_text("Context Window", y_min=window.height // 2, timeout=10)
        if compact:
            # The sheet header has its own identical title, above the editing row.
            x, y = window.find_text("Context Window", y_min=y+18, timeout=5)
        window.click(x+59, y)
        window.capture("composer-context-edit", "Auto", region=(0, 0, window.width, window.height))
    window.attempt("composer-context-edit", editor)

    def invalid():
        x, y = window.find_text("Custom", timeout=9)
        window.click(x, y)
        window.input("type", "--clearmodifiers", "2k")
        window.key("Return")
        window.capture("composer-context-invalid", "tokens", region=(0, 0, window.width, window.height))
        window.key("ctrl+a")
        window.input("type", "--clearmodifiers", "400k")
        window.key("Return")
        window.find_text("Extra spaces", timeout=10)
    window.attempt("composer-context-invalid", invalid)
