"""Open the project selector in the welcome heading and exercise its real search field."""
import time

from native_x11 import normalize
from project_forms import form_text


ROUTES = {"draft-project-picker", "draft-project-filter", "draft-project-no-matches"}


def capture_draft_projects(window):
    _, y = window.find_text("Field Notes", x_max=245, y_min=120, timeout=60)
    window.input("mousemove", 180, y)
    window.click(235, y)
    window.find_text("Continue a recent thread", x_min=255, timeout=45)
    window.click_text("Field Notes", x_min=630, y_min=125, y_max=415, timeout=18)
    deadline = time.monotonic() + 25
    while True:
        window.frame()
        if "recent first" in normalize(form_text(window.image, (795, 516, 920, 554), window.env)):
            break
        if time.monotonic() > deadline:
            raise LookupError("The project picker footer did not appear")
    area = (280, 140, 920, 485)
    def capture(name, query, witness):
        def record():
            window.key("ctrl+a")
            if query:
                window.input("type", "--clearmodifiers", query)
            else:
                window.key("BackSpace")
            window.capture(name, witness, region=area)
            if query == "Quick":
                text = normalize(form_text(window.output/(name+".png"), area, window.env))
                if "field notes" in text:
                    raise RuntimeError("Filtered project results still include Field Notes")
        window.attempt(name, record)
    try:
        capture("draft-project-picker", "", "Field Notes")
        capture("draft-project-filter", "Quick", "Quick thread")
        capture("draft-project-no-matches", "NoSuchNotebook", "No matches")
    finally:
        window.key("Escape")
