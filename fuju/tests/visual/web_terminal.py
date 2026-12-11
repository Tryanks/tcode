"""Verify that a command from a dismissed menu reaches the real headless PTY."""

import json
import time

from web_narrow import click_label, observe


class TerminalCommands:
    def __init__(self, page):
        self.requests = {}
        self.accepted = []
        page.on('websocket', self.attach)

    def attach(self, socket):
        socket.on('framesent', self.sent)
        socket.on('framereceived', self.received)

    def sent(self, data):
        frame = json.loads(data)
        payload = frame.get('payload', {})
        if payload.get('type') == 'command':
            self.requests[frame['id']] = payload['content']['type']

    def received(self, data):
        frame = json.loads(data)
        if frame.get('type') == 'ack':
            reply = frame['content']
            command = self.requests.pop(reply['id'], None)
            if command and 'Ok' in reply['result']:
                self.accepted.append(command)

    def wait(self, page, command, timeout=12):
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            if command in self.accepted:
                return True
            page.wait_for_timeout(100)
        return False


def capture_terminal(page, output, results, commands):
    observe(page, output, 'web-narrow-workspace', ['Add sample'], timeout=90)
    page.wait_for_timeout(1500)
    page.touchscreen.tap(90, 199)
    page.wait_for_timeout(850)
    page.touchscreen.tap(275, 26)
    page.wait_for_timeout(450)
    def select_menu_action():
        page.touchscreen.tap(369, 26)
        if not click_label(page, 'Toggle terminal'):
            return False
        # A touch can highlight the entry while the freshly mounted menu is
        # taking focus. Activate the visible row if it is still open.
        if click_label(page, 'Toggle terminal', timeout=.8, locate_only=True):
            page.mouse.click(150, 59)
        return True

    if not select_menu_action():
        results['web-narrow-terminal'] = {'captured':False, 'witness':'terminal menu item unavailable'}
        return
    if not commands.wait(page, 'toggle_terminal_panel', timeout=1) and click_label(page, 'Toggle terminal', timeout=1, locate_only=True):
        # Some touch renderers use the first tap to focus a just-opened menu.
        # Activate the still-visible first row using a primary pointer event.
        page.mouse.click(150, 59)
    accepted = commands.wait(page, 'toggle_terminal_panel')
    name = 'web-narrow-terminal'
    frame = observe(page, output, name, ['tcode-visual-terminal'], timeout=20, region=(0,595,390,844))
    if not accepted or not frame['captured']:
        results[name] = {'captured':False, 'witness':'terminal command acknowledgement and real PTY prompt'}
        return
    results[name] = {'captured':True, 'witness':'tcode-visual-terminal prompt and acknowledged Toggle terminal command'}
    # Reopen the header menu and close the PTY through it. This different command
    # must pass the same gate even though both menus unmount before IndexedDB replies.
    if not select_menu_action() or not commands.wait(page, 'close_terminal_panel'):
        raise RuntimeError('Closing the terminal from the second menu was not acknowledged.')
