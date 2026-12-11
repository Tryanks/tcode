"""Capture the native Preview on an isolated headless Sway display with real WebKit."""

import argparse
from contextlib import ExitStack
import hashlib
import json
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import tempfile
import time

from capture import digest, fingerprints, isolated_environment
from native_x11 import NativeWindow, run
from session_bus import private_bus, stop_group
from tool_routes import capture_preview


def build_pointer(directory, protocol):
    if protocol is None:
        data_dirs = os.environ.get('XDG_DATA_DIRS', '/usr/local/share:/usr/share').split(':')
        protocol = next((file for root in data_dirs if
                         (file := Path(root) / 'wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml').is_file()), None)
    if not protocol or not protocol.is_file():
        raise RuntimeError('Pass --pointer-protocol with the wlr-virtual-pointer-unstable-v1.xml from wlr-protocols.')
    for mode, filename in [('client-header', 'virtual-pointer.h'), ('private-code', 'virtual-pointer.c')]:
        subprocess.run(['wayland-scanner', mode, str(protocol), str(directory / filename)], check=True)
    flags = shlex.split(subprocess.check_output(['pkg-config', '--cflags', '--libs', 'wayland-client'], text=True))
    helper = directory / 'wayland-pointer'
    subprocess.run([*shlex.split(os.environ.get('CC', 'cc')), '-O2', '-Wall', '-Wextra', '-I', str(directory),
                    str(Path(__file__).with_name('wayland_pointer.c')), str(directory / 'virtual-pointer.c'),
                    *flags, '-o', str(helper)], check=True)
    return helper


class WaylandWindow(NativeWindow):
    def __init__(self, kind, env, output, width, height, process, pointer):
        super().__init__(kind, 'HEADLESS-1', env, output, width, height, process)
        self.pointer = pointer

    def frame(self):
        run(['grim', '-o', self.window, str(self.image)], self.env)

    def verify_geometry(self):
        outputs = json.loads(run(['swaymsg', '-r', '-t', 'get_outputs'], self.env))
        rect = next(output['rect'] for output in outputs if output['name'] == self.window)
        if (rect['width'], rect['height']) != (self.width, self.height):
            raise RuntimeError('The Wayland output geometry changed during capture.')

    def click(self, x, y):
        run([str(self.pointer), str(x), str(y), str(self.width), str(self.height)], self.env)
        time.sleep(.25)

    def submit_address(self, address, requested):
        # Use one virtual keyboard for select, text entry, and Return so the seat
        # retains its text focus when the native WebKit surface first appears.
        for _ in range(3):
            self.click(855, 20)
            run(['wtype', '-M', 'ctrl', '-k', 'a', '-m', 'ctrl', '-s', '160', '-k', 'BackSpace',
                 '-s', '100', '-d', '38', address,
                 '-s', '180', '-k', 'Return', '-s', '250'], self.env)
            if requested.wait(timeout=4):
                return
        raise LookupError('The native address bar did not receive the loopback URL.')


def start_process(resources, command, env, log):
    output = resources.enter_context(log.open('w'))
    process = subprocess.Popen(command, env=env, stdout=output, stderr=output, start_new_session=True)
    resources.callback(stop_group, process)
    return process


def start_sway(resources, env, output, root, width, height):
    conf = root / 'sway.conf'
    conf.write_text(f'output HEADLESS-1 resolution {width}x{height} scale 1\n'
                    'seat seat0 fallback true\ndefault_border none\ndefault_floating_border none\n'
                    'focus_follows_mouse no\nxwayland disable\n')
    compositor = start_process(resources, ['sway', '-c', str(conf)], env, output / 'sway.log')
    runtime = Path(env['XDG_RUNTIME_DIR'])
    deadline = time.monotonic() + 20
    while compositor.poll() is None and time.monotonic() < deadline:
        ipc = next(runtime.glob('sway-ipc*.sock'), None)
        display = next((f for f in runtime.glob('wayland-*') if f.is_socket()), None)
        if ipc and display:
            return {**env, 'SWAYSOCK': str(ipc), 'WAYLAND_DISPLAY': display.name,
                    'XDG_SESSION_TYPE': 'wayland', 'GDK_BACKEND': 'wayland', 'FUJU_DISPLAY_SERVER': 'wayland'}
        time.sleep(.1)
    raise RuntimeError('Sway did not initialize the headless output. See sway.log.')


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    for name in ('seed', 'client', 'output'):
        cli.add_argument('--' + name, type=Path, required=True)
    cli.add_argument('--kind', choices=('gpui', 'fuju'), required=True)
    cli.add_argument('--source-binary', type=Path, help='actual original binary when --client is a loader script')
    cli.add_argument('--pointer-protocol', type=Path, help='installed wlr-virtual-pointer-unstable-v1.xml')
    cli.add_argument('--port', type=int, default=43829, help='same loopback HTTP fixture port for both clients')
    args = cli.parse_args()
    if not 0 < args.port <= 65535:
        cli.error('choose a loopback port from 1 to 65535')
    client, out, seed_dir = (p.resolve() for p in (args.client, args.output, args.seed))
    seed = json.loads((seed_dir / 'seed.json').read_text())
    width, height = seed['geometry']
    if [width, height] != [1200, 800]:
        cli.error('use the desktop Preview fixture at 1200 × 800')
    out.mkdir(parents=True, exist_ok=False)
    with tempfile.TemporaryDirectory(prefix='tcode-wayland-') as temp, ExitStack() as resources:
        root = Path(temp)
        pointer = build_pointer(root, args.pointer_protocol)
        profile = root / 'profile'
        shutil.copytree(seed_dir / 'profile', profile)
        if fingerprints(profile) != seed['profile_sha256']:
            raise RuntimeError('The fixture or its profile copy changed.')
        env = isolated_environment(root, profile)
        # Include the compositor and capture tools installed outside /usr/bin, while
        # preserving the fixture's isolated HOME, credentials and provider executable paths.
        required = ('sway', 'swaymsg', 'grim', 'wtype', 'dbus-daemon')
        commands = [shutil.which(name) for name in required]
        if not all(commands):
            cli.error('missing executable: ' + ', '.join(name for name, path in zip(required, commands) if not path))
        env['PATH'] = os.pathsep.join(dict.fromkeys([*(str(Path(path).parent) for path in commands), env['PATH']]))
        env.update(WLR_BACKENDS='headless', WLR_RENDERER='pixman', WLR_HEADLESS_OUTPUTS='1', WLR_LIBINPUT_NO_DEVICES='1')
        env = resources.enter_context(private_bus(env, out / 'bus.log'))
        env = start_sway(resources, env, out, root, width, height)
        proc = start_process(resources, [str(client), '--open-latest'], env, out / 'client.log')
        screen = WaylandWindow(args.kind, env, out, width, height, proc, pointer)
        installed_fonts = sorted(run(['fc-list'], env).splitlines())
        metadata = {**seed, 'kind': args.kind, 'scene': 'wayland-preview', 'client_sha256': digest(args.source_binary or client),
                    'compositor': 'Sway headless', 'dpi': 96, 'scale': 1, 'preview_port': args.port,
                    'fontconfig_sha256': hashlib.sha256(b'\n'.join(installed_fonts)).hexdigest()}
        for library in ('Tcode.dll', 'libtcode_wayland_preview.so', 'libtcode_fuju_text.so', 'tcode-fuju-host'):
            path = client.parent / library
            if args.kind == 'fuju' and path.is_file():
                metadata[library + '_sha256'] = digest(path)
        (out / 'environment.json').write_text(json.dumps(metadata, indent=2) + '\n')
        capture_preview(screen, port=args.port, submit_address=screen.submit_address, startup_timeout=90,
                        required_host="127.0.0.1", document_region=(648, 50, width - 10, 460))
        if not screen.results.get('preview', {}).get('captured'):
            raise RuntimeError(f'Embedded Preview was not witnessed. See {out / "routes.json"}.')


if __name__ == '__main__':
    main()
