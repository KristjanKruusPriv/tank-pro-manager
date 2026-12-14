"""Read, validate and restore full Tank Pro backups."""
import argparse
import hashlib
import json
import shutil
import time
import zipfile
from pathlib import Path

from . import guard, preset
from .device import CAB_SIZE, MODEL_SIZE, MODEL_SLOTS, PRESET_SIZE, PRESET_SLOTS, SETTINGS, SETTINGS_SIZE
from .jobs import FACTORY_PREFIXES, _new_backup_dir

MAGIC = {'ds': (b'AM3\0', b'AM4\0', b'NAM\0'), 'amp': (b'AM3\0', b'AM4\0', b'NAM\0'), 'cab': (b'CAB\0',)}
NAME = slice(4, 18)
MANIFEST_KEY = {'amp': 'amps', 'ds': 'ds', 'cab': 'cabs'}


class BackupError(RuntimeError):
    pass


def model_name(blob: bytes) -> str:
    return blob[NAME].split(b'\0')[0].decode('latin-1').strip()


def full_backup(pedal, backup_root: Path, progress=None) -> Path:
    """Read everything into a new folder under backup_root and return the folder.

    Every model slot is checked against the pedal's own name lists, so a firmware with a different
    storage layout fails here instead of producing a backup that cannot be used. Nothing is saved
    unless every read succeeds."""
    progress = progress or (lambda done, total, message: None)
    total = PRESET_SLOTS + sum(MODEL_SLOTS.values())
    done = 0
    name, firmware = pedal.identify()
    names = {'ds': pedal.read_ds_names(), 'amp': pedal.read_amp_names(), 'cab': pedal.read_cab_names()}
    preset_names = pedal.read_preset_names()
    settings = pedal.read_settings()

    records = {}
    for n in range(1, PRESET_SLOTS + 1):
        progress(done, total, f'preset {preset.label(n)}')
        records[n] = pedal.read_preset(n)
        if preset.name(records[n]).strip() != preset_names[n - 1]:
            raise BackupError(f'preset {preset.label(n)} reads "{preset.name(records[n])}" but the pedal '
                              f'lists it as "{preset_names[n - 1]}"; nothing was saved')
        done += 1
    models = {}
    for kind, slots in MODEL_SLOTS.items():
        for slot in range(1, slots + 1):
            expected = names[kind][slot - 1]
            progress(done, total, f'{kind} {slot}: {expected}')
            blob = pedal.read_model(kind, slot)
            if blob[:4] not in MAGIC[kind] or model_name(blob) != expected:
                raise BackupError(f'{kind} slot {slot} does not hold "{expected}" where this tool expects it '
                                  f'(firmware {firmware}); nothing was saved')
            models[kind, slot] = blob
            done += 1

    folder = _new_backup_dir(backup_root)
    (folder / 'models').mkdir()
    hashes = {}

    def save(relative: str, data: bytes) -> str:
        (folder / relative).write_bytes(data)
        hashes[relative] = hashlib.sha256(data).hexdigest()
        return relative

    manifest = {
        'created': time.strftime('%Y-%m-%d %H:%M:%S') + ' (full backup)',
        'kind': 'full',
        'device': {'name': name, 'firmware': firmware},
        'settings': save('settings.bin', settings),
        'presets': [{'slot': n, 'previous': preset.name(records[n]),
                     'file': save(f'preset-{n:03}.bin', records[n])} for n in records],
    }
    for kind, slots in MODEL_SLOTS.items():
        manifest[MANIFEST_KEY[kind]] = [
            {'slot': slot, 'previous': names[kind][slot - 1],
             'user_import': not names[kind][slot - 1].startswith(FACTORY_PREFIXES),
             'format': models[kind, slot][:3].decode('ascii'),
             'bytes': len(models[kind, slot].rstrip(b'\0')),
             'file': save(f'models/{kind}-{slot:02}.bin', models[kind, slot])}
            for slot in range(1, slots + 1)]
    manifest['sha256'] = hashes
    (folder / 'manifest.json').write_text(json.dumps(manifest, indent=2))
    progress(total, total, 'done')
    return folder


def import_backup(source: Path, backup_root: Path) -> Path:
    """Copy one complete backup locally. Only read fixed slot paths, never extract archive paths."""
    if source.suffix.lower() == '.zip':
        if source.stat().st_size > 16 * 1024 * 1024:
            raise BackupError('Select a ZIP containing just one Tank Pro backup.')
        with zipfile.ZipFile(source) as archive:
            names = archive.namelist()
            manifests = [n for n in names if n.split('/')[-1] == 'manifest.json']
            if len(manifests) != 1 or len(names) != len(set(names)):
                raise BackupError('Expected one backup with a single manifest.json and no duplicate files.')
            prefix = manifests[0][:-len('manifest.json')]
            files = _read_full_backup(lambda name: archive.open(prefix + name))
    else:
        root = source if source.is_dir() else source.parent
        if not source.is_dir() and source.name.lower() != 'manifest.json':
            raise BackupError('Choose manifest.json from a full backup or a ZIP of the backup folder.')

        files = read_backup(root)

    folder = _new_backup_dir(backup_root)
    try:
        (folder / 'models').mkdir()
        for name, data in files.items():  # manifest last, so incomplete copies stay out of the list
            (folder / name).write_bytes(data)
    except OSError:
        shutil.rmtree(folder)
        raise
    return folder


def read_backup(root: Path):
    root = root.resolve()

    def open_file(name):
        path = root / name
        if path.resolve() != path or not path.is_file():
            raise BackupError(f'Missing or linked backup file: {name}')
        return path.open('rb')

    return _read_full_backup(open_file)


def _read_full_backup(open_file):
    with open_file('manifest.json') as stream:
        raw = stream.read(256 * 1024 + 1)
    if len(raw) > 256 * 1024:
        raise BackupError('Backup manifest is too large.')
    m = json.loads(raw.decode('utf-8-sig'))
    if (not isinstance(m, dict) or m.get('kind') != 'full' or not isinstance(m.get('device'), dict)
            or m['device'].get('name') != 'TANK PRO' or not isinstance(m.get('created'), str)
            or m.get('settings') != 'settings.bin' or not isinstance(m.get('sha256'), dict)):
        raise BackupError('Choose a full Tank Pro backup including models and settings.')

    files = {}

    def read(name, size):
        with open_file(name) as stream:
            data = stream.read(size + 1)
        if len(data) != size or hashlib.sha256(data).hexdigest() != m['sha256'].get(name):
            raise BackupError(f'Wrong size or checksum for {name}.')
        files[name] = data
        return data

    read('settings.bin', SETTINGS_SIZE)
    for kind, count in {'preset': PRESET_SLOTS, **MODEL_SLOTS}.items():
        key = 'presets' if kind == 'preset' else MANIFEST_KEY[kind]
        entries = m.get(key)
        if not isinstance(entries, list) or len(entries) != count:
            raise BackupError(f'Expected {count} {key} in a full backup.')
        for slot, entry in enumerate(entries, 1):
            name = f'preset-{slot:03}.bin' if kind == 'preset' else f'models/{kind}-{slot:02}.bin'
            if (not isinstance(entry, dict) or type(entry.get('slot')) is not int or entry['slot'] != slot
                    or entry.get('file') != name or not isinstance(entry.get('previous'), str)):
                raise BackupError(f'Invalid manifest entry for {name}.')
            if kind == 'preset':
                if preset.name(read(name, PRESET_SIZE)) != entry['previous']:
                    raise BackupError(f'Preset name mismatch for {name}.')
            else:
                blob = read(name, CAB_SIZE if kind == 'cab' else MODEL_SIZE)
                if (blob[:4] not in MAGIC[kind] or model_name(blob) != entry['previous']
                        or not isinstance(entry.get('user_import'), bool)):
                    raise BackupError(f'Invalid model entry for {name}.')
    if files.keys() != m['sha256'].keys():
        raise BackupError('Unexpected files in the backup checksum list.')
    files['manifest.json'] = json.dumps(m, indent=2).encode()
    return files


def restore_full(pedal, source: Path, backup_root: Path, progress, before_write):
    """Validate both snapshots before changing the first slot. Never retry a failed write."""
    target = read_backup(source)
    device = json.loads(target['manifest.json'])['device']
    if device['name'] != 'TANK PRO' or device.get('firmware') != 40 or pedal.identify() != ('TANK PRO', 40):
        raise BackupError('Full restore requires a firmware 40 Tank Pro and a firmware 40 backup.')
    settings = target['settings.bin']
    if settings[0] != settings[1] or settings[0] >= PRESET_SLOTS:
        raise BackupError('Backup does not contain a stable active preset.')
    count = PRESET_SLOTS + sum(MODEL_SLOTS.values())
    total = 2 * count + 1

    def saving(done, _, message):
        progress(done, total, f'Safety backup · {message}')

    folder = full_backup(pedal, backup_root, saving)
    original = read_backup(folder)
    before_write(folder)
    done = count
    for kind, slots in MODEL_SLOTS.items():
        for slot in range(1, slots + 1):
            name = f'models/{kind}-{slot:02}.bin'
            if target[name] != original[name]:
                progress(done, total, f'Restoring {kind} {slot}')
                pedal.store_model(kind, slot, target[name])
                # The STORE acknowledgement queues a flash write. Allow time for it to finish.
                deadline = time.monotonic() + 3
                while pedal.read_model(kind, slot) != target[name]:
                    if time.monotonic() >= deadline:
                        raise BackupError(f'Readback differed for {kind} {slot}.')
                    time.sleep(0.1)
            done += 1
    for slot in range(1, PRESET_SLOTS + 1):
        name = f'preset-{slot:03}.bin'
        if target[name] != original[name]:
            progress(done, total, f'Restoring preset {preset.label(slot)}')
            pedal.write_preset(slot, target[name])
            if pedal.read_preset(slot) != target[name]:
                raise BackupError(f'Readback differed for preset {preset.label(slot)}.')
        done += 1
    progress(done, total, 'Restoring settings')
    _restore_settings(pedal, settings)
    progress(total, total, 'Full restore verified')


def _restore_settings(pedal, settings):
    # Bytes 0 and 1 report preset selection. Unlink drum tempo while restoring the bank.
    current = pedal.read_settings()
    if current[29]:
        pedal.write(SETTINGS, 29, b'\x00')
    pedal.select_preset(settings[0] + 1)
    deadline = time.monotonic() + 2
    while (current := pedal.read_settings())[:2] != settings[:2]:
        if time.monotonic() >= deadline:
            raise BackupError('Active preset selection was not confirmed.')
        time.sleep(0.05)
    for start, end in ((2, 29), (30, 213), (213, SETTINGS_SIZE), (29, 30)):
        if current[start:end] != settings[start:end]:
            pedal.write(SETTINGS, start, settings[start:end])
    actual = pedal.read_settings()
    if actual != settings:
        offset = next(i for i, value in enumerate(actual) if value != settings[i])
        raise BackupError(f'Settings readback differed at byte {offset}.')


def damaged_files(folder: Path) -> list[str]:
    """Files of a full backup that are missing or no longer match their recorded hash."""
    folder = Path(folder)
    manifest = json.loads((folder / 'manifest.json').read_text())
    return [relative for relative, digest in manifest['sha256'].items()
            if not (folder / relative).is_file()
            or hashlib.sha256((folder / relative).read_bytes()).hexdigest() != digest]


def main() -> None:
    from .device import TankPro
    from .transport import MidiTransport
    parser = argparse.ArgumentParser(description='Back up everything stored on a Tank Pro (read-only)')
    parser.add_argument('--data', type=Path, default=Path.home() / 'Documents' / 'TankProTool',
                        help='folder that holds the backups folder')
    args = parser.parse_args()
    if guard.official_app_running():
        raise SystemExit('Close M-EFCS first: it polls the pedal and would mix into the readout.')
    pedal = TankPro(MidiTransport())
    last = 0.0

    def progress(done, total, message):
        nonlocal last
        if done == total or time.monotonic() - last > 2:
            last = time.monotonic()
            print(f'{done:3}/{total}  {message}', flush=True)
    try:
        folder = full_backup(pedal, args.data / 'backups', progress)
    finally:
        pedal.close()
    print(f'Backup written to {folder}')


if __name__ == '__main__':
    main()
