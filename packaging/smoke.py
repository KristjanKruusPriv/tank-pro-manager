"""Exercise the packaged bridge offline without opening MIDI ports."""
import json
import subprocess
import sys
import tempfile

with tempfile.TemporaryDirectory() as data:
    result = subprocess.run([sys.argv[1], '--desktop-bridge', '--data', data],
                            input='{"op":"state"}\n{"op":"backups"}\n', text=True,
                            capture_output=True, timeout=60, check=True)
    state, backups = map(json.loads, result.stdout.splitlines())
    assert state['state']['connected'] is False
    assert backups['data'] == []
