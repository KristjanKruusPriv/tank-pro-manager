"""Checks that must pass before anything is written to the pedal."""
import os
import subprocess

OFFICIAL_APP = 'm_efcs.exe'


def official_app_running() -> bool:
    """True while M-EFCS runs; two programs writing to the pedal at once is never safe."""
    try:
        if os.name != 'nt':
            result = subprocess.run(['ps', '-A', '-o', 'comm='], capture_output=True, text=True, timeout=10)
            return result.returncode != 0 or any(
                os.path.basename(line.strip()).lower() in ('m_efcs', 'm-efcs', OFFICIAL_APP)
                for line in result.stdout.splitlines())
        out = subprocess.run(['tasklist', '/FI', f'IMAGENAME eq {OFFICIAL_APP}', '/NH'],
                             capture_output=True, text=True, timeout=10, creationflags=subprocess.CREATE_NO_WINDOW).stdout
    except (OSError, subprocess.SubprocessError):
        return True  # unknown counts as running: refuse rather than risk it
    return OFFICIAL_APP.lower() in out.lower()
