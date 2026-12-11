"""Visit workspace, toolbar and terminal surfaces with a desktop browser and mouse."""
from web_narrow import observe
from web_settings import Settings


def capture_desktop(page, output, status):
    driver = Settings(page, output, status, 1200)
    main = (255, 0, 1200, 844)
    toolbar = (615, 0, 1200, 54)
    # Keep the dark palette's solid background inside the OCR region.
    palette = (278, 95, 921, 555)

    def record(name, alternatives, region, timeout=75):
        status[name] = observe(page, output, name, alternatives, region=region, timeout=timeout)
        return status[name]['captured']

    def open_palette():
        driver.press('Search', (0, 30, 247, 125), 12)
        driver.find('Toggle terminal', palette, 75)

    def command(label):
        open_palette()
        driver.press(label, palette, 15)

    if not observe(page, output, 'ready', ['Add sample'], timeout=110)['captured']:
        raise RuntimeError('The serving machine did not provide its seeded threads.')
    record('web-desktop-workspace', ['Continue a recent thread', 'Ready to build'], main)
    driver.press('Add sample', (0,110,247,380), 12)
    record('web-desktop-thread', ['Add sample'], (255, 0, 1100, 60), 105)
    open_palette()
    record('web-desktop-palette', ['Toggle terminal'], palette)
    driver.press('Toggle terminal', palette, 15)
    # A first remote terminal may need its visible New terminal button before the
    # host creates a PTY. The actual prompt proves that a process reached the drawer.
    terminal = (255, 450, 1200, 844)
    if not record('web-desktop-terminal', ['tcode-visual-terminal'], terminal, 35):
        try:
            driver.press('New terminal', terminal, 4)
        except LookupError:
            pass
        record('web-desktop-terminal', ['tcode-visual-terminal'], terminal, 40)
    command('Toggle terminal')
    command('Toggle diff panel')
    record('web-desktop-diff', ['searchKey', 'export const'], (630, 42, 1200, 820))
    for label, name, witnesses in (
            ('Plan', 'web-desktop-plan', ['No steps yet', 'reports a plan']),
            ('Pull requests', 'web-desktop-pull-requests', ['No linked pull requests', 'Link pull request'])):
        driver.press(label, toolbar, 15)
        record(name, witnesses, (620, 45, 1200, 800))
