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
    page.touchscreen.tap(369, 26)
    if not click_label(page, 'Toggle terminal'):
        results['web-narrow-terminal'] = {'captured':False, 'witness':'terminal menu item unavailable'}
        return
    accepted = commands.wait(page, 'toggle_terminal_panel')
    name = 'web-narrow-terminal'
    frame = observe(page, output, name, ['tcode-visual-terminal'], timeout=20, region=(0,595,390,844))
    if not accepted or not frame['captured']:
        results[name] = {'captured':False, 'witness':'terminal command acknowledgement and real PTY prompt'}
        return
    # A second command from a different disposed menu must still pass the
    # same durable-outbox gate. The screenshot above preserves the original shell.
    page.mouse.click(35, 624, button='right')
    if click_label(page, 'Clear') and commands.wait(page, 'clear_terminal'):
        results[name] = {'captured':True, 'witness':'tcode-visual-terminal prompt and acknowledged Toggle terminal and Clear commands'}
    else:
        results[name] = {'captured':False, 'witness':'second terminal menu command was not acknowledged'}
