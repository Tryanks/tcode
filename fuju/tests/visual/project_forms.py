"""Exercise project picker filtering and path validation through the visible controls."""


def capture_project_forms(window, project_directory):
    window.find_text("Field Notes", x_max=245, timeout=35)
    size=(250,35,window.width-20,window.height-15)

    def add():
        window.click(237,138)
        window.find_text("Pick, type or create a folder", x_min=255, timeout=12)

    def change():
        x,y=window.find_text("Field Notes", x_max=250, y_min=120)
        window.input("mousemove", x,y,"click",3)
        window.input("mousemove",window.width+15,window.height+15)
        window.click_text("Change path", timeout=9)
        window.find_text("Move the folder to the new path", timeout=12)

    def dismiss():
        window.key("Escape")
        window.find_text("Field Notes", x_max=245, timeout=8)

    def default_add():
        add()
        window.capture("project-add", "Pick, type or create a folder", region=size)
        dismiss()

    def create():
        add()
        window.click(450,145)
        window.input("type","--clearmodifiers","Notebook Sample")
        window.capture("project-add-create", "Creates", region=size)
        dismiss()

    def filter_and_complete():
        add()
        window.click(450,145)
        window.input("type","--clearmodifiers",str(project_directory.parent)+"/Fiel")
        window.capture("project-add-filter", "already a project", region=size)
        window.key("Tab")
        window.capture("project-add-folder", "already a project", region=size)
        dismiss()

    def default_change():
        change()
        window.capture("project-change-path", "Move the folder to the new path", region=size)
        dismiss()

    def validation():
        change()
        current_x,current_y=window.find_text("Current path", x_min=260)
        window.click(current_x+65,current_y+28)
        window.key("ctrl+a")
        window.key("BackSpace")
        window.key("Return")
        window.capture("project-change-path-invalid", "Enter a directory path", region=size)
        dismiss()

    def move():
        change()
        from PIL import Image, ImageChops
        _, y = window.find_text("Move the folder to the new path", x_min=260)
        window.frame()
        box = (window.width // 2 - 304, y - 9, window.width // 2 - 282, y + 10)
        with Image.open(window.image) as frame:
            before = frame.convert("RGB").crop(box)
        window.click((box[0] + box[2]) // 2, y)
        window.frame()
        with Image.open(window.image) as frame:
            if ImageChops.difference(before, frame.convert("RGB").crop(box)).getbbox() is None:
                raise RuntimeError("The move-files checkbox failed to change")
        window.capture("project-change-path-move", "Move the folder to the new path", region=size)
        dismiss()

    for name,op in [("project-add",default_add),("project-add-create",create),("project-add-filter",filter_and_complete),
                    ("project-change-path",default_change),("project-change-path-invalid",validation),("project-change-path-move",move)]:
        def record(op=op):
            try: op()
            finally: window.key("Escape")
        window.attempt(name,record)
