"""Launch the native editor or run its private line-based backend."""

import argparse
import os
import shutil
import subprocess
import sys
from pathlib import Path

from . import desktop_bridge, server


def main() -> int:
    args = sys.argv[1:]
    if args[:1] == ['--desktop-bridge']:
        parser = argparse.ArgumentParser()
        parser.add_argument('--data', type=Path, default=Path.home() / 'Documents' / 'TankProTool')
        # Windowed PyInstaller may leave Python streams unset even though Rust supplied pipes.
        if os.name == 'nt' and (sys.stdin is None or sys.stdout is None):
            import ctypes
            import msvcrt
            handle = ctypes.windll.kernel32.GetStdHandle
            handle.restype = ctypes.c_void_p
            sys.stdin = os.fdopen(msvcrt.open_osfhandle(handle(-10), os.O_RDONLY | os.O_BINARY), 'r', encoding='utf8')
            sys.stdout = os.fdopen(msvcrt.open_osfhandle(handle(-11), os.O_WRONLY | os.O_BINARY), 'w', encoding='utf8')
        desktop_bridge.main(parser.parse_args(args[1:]).data)
        return 0
    if args[:1] == ['--web']:
        server.main(args[1:])
        return 0
    if any(arg.split('=', 1)[0] in ('--port', '--data', '--no-browser') for arg in args):
        server.main(args)
        return 0

    parser = argparse.ArgumentParser(description='Tank Pro desktop editor. Use --web to open the browser interface.')
    parser.add_argument('--screenshot', type=Path, metavar='PNG', help='save a screenshot of the editor and exit')
    options = parser.parse_args(args)
    env = os.environ.copy()
    if getattr(sys, 'frozen', False):
        env['TANKPRO_PACKAGED_BACKEND'] = sys.executable
        gui = 'pedal-workbench.exe' if os.name == 'nt' else 'pedal-workbench'
        command = [str(Path(__file__).resolve().parents[1] / gui)]
    else:
        manifest = Path(__file__).resolve().parents[1] / 'desktop' / 'Cargo.toml'
        cargo = shutil.which('cargo') or Path.home() / '.cargo' / 'bin' / ('cargo.exe' if os.name == 'nt' else 'cargo')
        if not manifest.is_file():
            parser.error('Run the desktop editor from a source checkout or TankProTool.exe. Use --web for the browser interface.')
        env['TANKPRO_PYTHON'] = sys.executable
        command = [str(cargo), 'run', '--locked', '--release', '--manifest-path', str(manifest), '--']
    if options.screenshot is not None:
        command.extend(['--screenshot', str(options.screenshot.resolve())])
    try:
        return subprocess.call(command, env=env)
    except OSError as error:
        parser.error(f'Could not start the desktop editor: {error}')


if __name__ == '__main__':
    raise SystemExit(main())
