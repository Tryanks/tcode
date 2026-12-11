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
            failed = page.locator('[data-fuju-failed]')
            if failed.count():
                raise RuntimeError(failed.inner_text())
            if command in self.accepted:
                return True
            page.wait_for_timeout(100)
        return False


def capture_terminal(page, output, results, commands, input_method='mouse'):
    workspace = observe(page, output, 'web-narrow-workspace', ['Add sample'], timeout=90)
    if not workspace['captured']:
        raise RuntimeError('The terminal fixture did not hydrate its thread list.')
    page.wait_for_timeout(1500)
    page.touchscreen.tap(90, 199)
    page.wait_for_timeout(850)
    page.touchscreen.tap(275, 26)
    page.wait_for_timeout(450)
    header = observe(page, output, 'selected-thread', ['Add sample'], timeout=5, region=(48,0,305,53))
    if not header['captured']:
        raise RuntimeError('The terminal fixture did not open the selected thread.')

    def select_menu_action(expected):
        open_menu = page.mouse.click if input_method == 'mouse' else page.touchscreen.tap
        for _ in range(3):
            open_menu(369, 26)
            page.wait_for_timeout(300)
            # The native overflow surface contains several rows. A tooltip (also
            # implemented as a popup) must never be treated as a menu action.
            menu = next((box for popup in page.locator('[data-fuju-popup-id]').all()
                         if (box := popup.bounding_box()) and box['height'] > 120), None)
            if menu and click_label(page, 'Toggle terminal', timeout=2, mouse=input_method == 'mouse'):
                if commands.wait(page, expected, timeout=4):
                    return True
            page.keyboard.press('Escape')
            page.mouse.move(90, 400)
            page.wait_for_timeout(300)
        return False

    accepted = select_menu_action('toggle_terminal_panel')
    name = 'web-narrow-terminal'
    frame = observe(page, output, name, ['tcode-visual-terminal'], timeout=20, region=(0,595,390,844))
    if not accepted or not frame['captured']:
        results[name] = {'captured':False, 'witness':'terminal command acknowledgement and real PTY prompt'}
        raise RuntimeError('Opening the terminal did not produce an acknowledgement and visible PTY prompt.')
    results[name] = {'captured':True, 'witness':'tcode-visual-terminal prompt and acknowledged Toggle terminal command'}
    # Reopen the header menu and close the PTY through it. This different command
    # must pass the same gate even though both menus unmount before IndexedDB replies.
    if not select_menu_action('close_terminal_panel'):
        raise RuntimeError('Closing the terminal from the second menu was not acknowledged.')
    results[name]['input'] = input_method
    results[name]['acknowledged'] = ['toggle_terminal_panel', 'close_terminal_panel']
