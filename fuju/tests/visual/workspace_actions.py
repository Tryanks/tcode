"""Open real workspace actions and record each newly visible dialog or menu without confirming changes."""


DRAFT_CHECKOUT = {"composer-workspace-picker", "composer-worktree-base"}


def capture_actions(window):
    from draft_picker_routes import ROUTES as draft_projects, capture_draft_projects
    if window.targets and window.targets <= draft_projects:
        capture_draft_projects(window)
        return
    if window.targets and window.targets <= DRAFT_CHECKOUT:
        capture_draft_checkout(window)
        return
    if window.scene == "move-target":
        window.find_text("Add sample", x_max=255, timeout=35)
    else:
        try:
            window.find_text("Extra spaces are ignored", x_min=255, timeout=15)
        except LookupError:
            _, section = window.find_text("Settled", x_max=255, timeout=60)
            try:
                window.find_text("Search notebook", x_max=255, y_min=section, timeout=3)
            except LookupError:
                window.click(80, section)
            window.click_text("Search notebook", x_max=255, y_min=section, timeout=20)
            window.find_text("Extra spaces are ignored", x_min=255, timeout=30)

    if window.scene == "context-edit":
        from context_routes import capture_editable
        capture_editable(window)
        return

    def menu_at(label, **bounds):
        point = window.find_text(label, **bounds)
        window.input("mousemove", *point, "click", 3)
        window.input("mousemove", window.width + 15, window.height + 15)

    def project():
        menu_at("Field Notes", x_max=255, y_min=122)

    def thread():
        menu_at("Add sample", x_max=255, y_min=150)

    def choose(open_menu, label):
        open_menu()
        window.click_text(label, timeout=8)

    def arrow(text, offset):
        x, y = window.find_text(text, x_min=600, y_max=50)
        window.click(x + offset, y)

    def visit(name, activate, witness, region=None, verify=None):
        def record():
            try:
                activate()
                window.capture(name, witness, region=region)
                if verify is not None:
                    verify()
            finally:
                window.key("Escape")
                window.click(window.width - 35, 115)
        window.attempt(name, record)

    visit("header-git-menu", lambda: arrow("Commit", 48), "Commit", region=(690, 41, 1140, 235))
    def copy_directory():
        import time
        from native_x11 import normalize
        window.click_text("Copy path", x_min=600, y_min=38)
        window.click_text("Ask anything", x_min=255, y_min=window.height - 170)
        window.key("ctrl+v")
        until = time.monotonic() + 8
        while True:
            lines = window.lines(raw=True, region=(255, window.height - 170, window.width, window.height - 96))
            if any("/" in line[0][0] and "field notes" in normalize(" ".join(word[0] for word in line))
                   for line in lines if line):
                break
            if time.monotonic() > until:
                raise RuntimeError("Copy path did not paste the fixture directory into the composer")
            time.sleep(.2)
        window.key("ctrl+a")
        window.key("BackSpace")
    visit("header-open-menu", lambda: arrow("Open", 40), "Copy path", verify=copy_directory)
    visit("pane-menu", lambda: window.click(window.width - 20, 26), "Split", region=(window.width - 410, 44, window.width, 440))
    def title_menu():
        menu_at("Search notebook titles", x_min=260, y_max=48)

    visit("header-title-menu", title_menu, "Copy title", region=(255, 35, window.width, 470))
    visit("header-agent-tools", lambda: choose(title_menu, "What the model sees"), "Tools",
          region=(300, 80, 900, 580))
    visit("thread-menu", thread, "Rename thread")
    visit("project-add", lambda: window.click(237, 138), "Add project", region=(257, 30, window.width, window.height))
    visit("project-icon", lambda: choose(project, "Change project icon"), "Change project icon", region=(260, 35, 1060, 700))
    visit("project-change-path", lambda: choose(project, "Change path"), "Move the folder")
    visit("project-archive-all", lambda: choose(project, "Archive all threads"), "threads in this project")
    visit("project-remove", lambda: choose(project, "Remove project"), "Remove project", region=(270, 40, 1090, 520))
    def rename():
        choose(thread, "Rename thread")
        window.input("type", "--clearmodifiers", "Uncommitted rename")
    visit("thread-rename", rename, "Uncommitted rename", region=(0, 110, 255, 430))
    def click_move():
        x, y = window.find_text("Cancel", x_min=260, timeout=6)
        window.click(x + 62, y)

    if window.scene == "move-target":
        def move_target():
            choose(thread, "Move to project")
            window.capture("thread-move-targets", "Archive Notebooks", region=(260, 35, 1120, 710))
            point = window.find_text("Archive Notebooks", x_min=260, timeout=8)
            window.click(*point)
            window.capture("thread-move-selected", "Archive Notebooks", region=(260, 35, 1120, 710))
            from PIL import Image, ImageChops
            with Image.open(window.output / "thread-move-targets.png") as before, Image.open(window.output / "thread-move-selected.png") as after:
                x, y = point
                row = (x - 12, y - 12, x + 105, y + 17)
                if ImageChops.difference(before.convert("RGB").crop(row), after.convert("RGB").crop(row)).getbbox() is None:
                    raise RuntimeError("Selecting the move target did not change its appearance")
            window.key("Escape")
        window.attempt("thread-move-targets", move_target)
    else:
        def stays_open():
            click_move()
            window.find_text("Move to project", x_min=260, timeout=4)
        visit("thread-move", lambda: choose(thread, "Move to project"), "Move to project",
              region=(260, 35, 1120, 710), verify=stays_open)
    visit("thread-export", lambda: choose(thread, "Export as Markdown"), "Export thread", region=(250, 35, 1150, 690))
    visit("thread-delete", lambda: choose(thread, "Delete"), "permanently", region=(254, 35, 1130, 700))
    from context_routes import meter
    visit("composer-context-window", lambda: meter(window), "automatically compacts",
          region=(250, 35, 1140, 755))
    def branches():
        from PIL import Image
        x, y = window.find_text("main", x_min=800, y_min=window.height - 45, timeout=12)
        window.frame()
        # A branch menu leaves the sidebar fully lit. A modal branch selector changes these pixels.
        with Image.open(window.image) as frame:
            points = [(40, 60), (140, 90), (180, 310)]
            before = [frame.convert("RGB").getpixel(point) for point in points]
        window.click(x, y)
        window.input("mousemove", window.width + 15, window.height + 15)
        region = (x - 205, y - 78, x + 40, y - 18)
        try:
            window.capture("composer-branches", "main", region=region)
            with Image.open(window.output / "composer-branches.png") as frame:
                if [frame.convert("RGB").getpixel(point) for point in points] != before:
                    raise LookupError("The branch menu dimmed the underlying workspace")
            window.results["composer-branches"]["witness"] = "main in the popup above the branch button, with the sidebar still visible"
        finally:
            window.key("Escape")
    window.attempt("composer-branches", branches)

    def enter_prefix(prefix):
        window.click_text("Ask anything", x_min=255, y_min=window.height - 165)
        window.input("type", "--clearmodifiers", prefix)

    def suggestions(name, prefix, witness, top):
        def record():
            try:
                enter_prefix(prefix)
                window.capture(name, witness, region=(255, top, window.width, window.height - 110))
            finally:
                window.key("Escape")
                window.key("ctrl+a")
                window.key("BackSpace")
        window.attempt(name, record)
    suggestions("composer-slash-commands", "/go", "goal", window.height - 320)
    suggestions("composer-file-mentions", "@sear", "search", window.height - 265)
    if not window.targets or DRAFT_CHECKOUT & window.targets:
        capture_draft_checkout(window)


def capture_draft_checkout(window):
    # Open the same fresh project draft in both clients. Its checkout row lives below
    # the centered composer and can move vertically with the recent-thread list.
    def open_draft():
        _, project_y = window.find_text("Field Notes", x_max=245, y_min=120, timeout=60)
        window.input("mousemove", 180, project_y)
        window.click(235, project_y)
        window.find_text("Continue a recent thread", x_min=255, timeout=45)

    def checkout_text(label, x, y):
        from native_x11 import normalize
        from project_forms import form_text
        # Focus and hover outlines can join the caption in whole-screen dark-theme
        # OCR. Read only the button row, anchored to the recent-threads heading.
        window.frame()
        region = (x-86, y-15, x+100, y+15)
        if normalize(label) not in normalize(form_text(window.image, region, window.env)):
            raise LookupError(f"Missing {label!r} on the checkout row")
        return x, y

    def location():
        try:
            x, y = window.find_text("Project checkout", x_min=255, timeout=3)
        except LookupError:
            x, recent_y = window.find_text("Continue a recent thread", x_min=255, timeout=10)
            x, y = checkout_text("Project checkout", x, recent_y-40)
        window.click(x, y)
        window.input("mousemove", window.width + 15, window.height + 15)
        try:
            new_tree = window.find_text("New worktree", x_min=255, y_max=y-8, timeout=4)
        except LookupError:
            new_tree = checkout_text("New worktree", x, y-38)
        return x, y, new_tree

    def menu():
        open_draft()
        x, y, _ = location()
        try:
            window.capture("composer-workspace-picker", "Workspace", region=(x-80, y-165, x+175, y-7))
        finally:
            window.key("Escape")

    def base_branch():
        try:
            window.find_text("Continue a recent thread", x_min=255, timeout=2)
        except LookupError:
            open_draft()
        x, y, option = location()
        window.click(*option)
        try:
            window.find_text("New worktree", x_min=255, y_min=y-10, y_max=y+10, timeout=4)
        except LookupError:
            checkout_text("New worktree", x, y)
        right, row = window.find_text("main", x_min=850, y_min=y-15, y_max=y+15, timeout=12)
        window.click(right, row)
        window.input("mousemove", window.width + 15, window.height + 15)
        try:
            region = (right-205, row-130, right+46, row-10)
            window.find_text("main", x_min=right-205, y_min=row-100, y_max=row-16, timeout=12)
            window.capture("composer-worktree-base", "Base branch", region=region)
        finally:
            window.key("Escape")

    window.attempt("composer-workspace-picker", menu)
    window.attempt("composer-worktree-base", base_branch)
