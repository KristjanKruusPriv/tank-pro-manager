"""Plan, back up, run and verify a batch: NAM files into consecutive amp slots, plus one preset per file."""
import json
import time
import uuid
from dataclasses import dataclass, field
from pathlib import Path

from . import preset
from .device import AMP_SLOTS, PRESET_SLOTS
from .nam import NamError, model_name, to_blob

FACTORY_PREFIXES = ('CT-', 'M-')


class PlanError(ValueError):
    pass


class JobError(RuntimeError):
    def __init__(self, message: str, completed: list[str], backup: Path | None):
        super().__init__(message)
        self.completed = completed
        self.backup = backup


@dataclass
class NamFile:
    id: str
    filename: str
    name: str
    data: dict | None
    error: str | None = None


@dataclass
class AmpWrite:
    slot: int
    name: str
    previous: str
    previous_is_user: bool
    file: NamFile


@dataclass
class PresetWrite:
    slot: int
    name: str
    previous: str
    amp_slot: int


@dataclass
class Plan:
    amps: list[AmpWrite]
    presets: list[PresetWrite] = field(default_factory=list)
    template: int | None = None
    skipped: list[tuple[str, str]] = field(default_factory=list)


@dataclass
class RunResult:
    backup: Path
    mismatches: list[str]


def prepare_nam(filename: str, content: bytes, file_id: str | None = None) -> NamFile:
    """Parse and validate an uploaded .nam file; problems are recorded, not raised."""
    file_id = file_id or uuid.uuid4().hex[:12]
    try:
        data = json.loads(content)
        if not isinstance(data, dict):
            raise NamError('not a NAM model file')
        to_blob(data, 'check')
    except (ValueError, UnicodeDecodeError) as e:
        return NamFile(file_id, filename, Path(filename).stem, None, str(e) or 'invalid file')
    return NamFile(file_id, filename, model_name(data, filename), data)


def make_plan(files: list[NamFile], amp_start: int, amp_names: list[str], template: int | None = None,
              preset_start: int | None = None, preset_names: list[str] | None = None) -> Plan:
    usable = [f for f in files if f.error is None]
    skipped = [(f.filename, f.error) for f in files if f.error is not None]
    if not usable:
        raise PlanError('no usable NAM files in the batch')
    last = amp_start + len(usable) - 1
    if amp_start < 1 or last > AMP_SLOTS:
        raise PlanError(f'{len(usable)} files need amp slots {amp_start}..{last}, but there are only 1..{AMP_SLOTS}')
    amps = [AmpWrite(slot, f.name[:13], amp_names[slot - 1],
                     not amp_names[slot - 1].startswith(FACTORY_PREFIXES), f)
            for slot, f in zip(range(amp_start, last + 1), usable)]
    presets = []
    if template is not None:
        if not 1 <= template <= PRESET_SLOTS:
            raise PlanError(f'template preset must be 1..{PRESET_SLOTS}')
        if preset_start is None:
            raise PlanError('choose a preset start slot for the new presets')
        last_preset = preset_start + len(usable) - 1
        if preset_start < 1 or last_preset > PRESET_SLOTS:
            raise PlanError(f'{len(usable)} presets need preset slots {preset_start}..{last_preset}, '
                            f'but there are only 1..{PRESET_SLOTS}')
        presets = [PresetWrite(n, a.name.strip()[:preset.NAME_LENGTH], preset_names[n - 1], a.slot)
                   for n, a in zip(range(preset_start, last_preset + 1), amps)]
    return Plan(amps, presets, template if presets else None, skipped)


def _new_backup_dir(root: Path) -> Path:
    folder = Path(root) / time.strftime('%Y%m%d-%H%M%S')
    n = 1
    while folder.exists():
        folder = Path(root) / f'{time.strftime("%Y%m%d-%H%M%S")}-{n}'
        n += 1
    folder.mkdir(parents=True)
    return folder


def run(pedal, plan: Plan, backup_root: Path, progress=None) -> RunResult:
    """Back up, store every model, write every preset, then re-read names to verify.
    Stops at the first failure; nothing is written if the backup or template read fails."""
    progress = progress or (lambda done, total, message: None)
    total = len(plan.amps) + len(plan.presets)
    completed: list[str] = []
    backup = None
    try:
        backup = _new_backup_dir(backup_root)
        progress(0, total, 'backing up')
        manifest = {'created': time.strftime('%Y-%m-%d %H:%M:%S'),
                    'amps': [{'slot': a.slot, 'previous': a.previous, 'user_import': a.previous_is_user}
                             for a in plan.amps],
                    'presets': []}
        for p in plan.presets:
            (backup / f'preset-{p.slot:03}.bin').write_bytes(pedal.read_preset(p.slot))
            manifest['presets'].append({'slot': p.slot, 'previous': p.previous, 'file': f'preset-{p.slot:03}.bin'})
        template = pedal.read_preset(plan.template) if plan.presets else None
        (backup / 'manifest.json').write_text(json.dumps(manifest, indent=2))
        records = [preset.with_nam(template, p.name, p.amp_slot) for p in plan.presets]
        blobs = [to_blob(a.file.data, a.name) for a in plan.amps]
    except Exception as e:
        raise JobError(f'backup or preparation failed, nothing was written: {e}', completed, backup) from e

    try:
        for a, blob in zip(plan.amps, blobs):
            progress(len(completed), total, f'amp {a.slot}: {a.name.strip()}')
            pedal.store_nam(a.slot, blob)
            completed.append(f'amp {a.slot}: {a.name.strip()}')
        for p, record in zip(plan.presets, records):
            progress(len(completed), total, f'preset {preset.label(p.slot)}: {p.name}')
            pedal.write_preset(p.slot, record)
            completed.append(f'preset {p.slot}: {p.name}')
        progress(len(completed), total, 'verifying')
        amp_names, preset_names = pedal.read_amp_names(), pedal.read_preset_names()
    except Exception as e:
        raise JobError(f'stopped after {len(completed)} of {total} writes: {e}', completed, backup) from e

    mismatches = [f'amp {a.slot} reads "{amp_names[a.slot - 1]}", expected "{a.name.strip()}"'
                  for a in plan.amps if amp_names[a.slot - 1] != a.name.strip()]
    mismatches += [f'preset {preset.label(p.slot)} reads "{preset_names[p.slot - 1]}", expected "{p.name}"'
                   for p in plan.presets if preset_names[p.slot - 1] != p.name]
    progress(total, total, 'done')
    return RunResult(backup, mismatches)


def restore(pedal, backup: Path) -> list[str]:
    """Write backed-up presets back. Amp slots cannot be read from the pedal, so they are only listed."""
    manifest = json.loads((Path(backup) / 'manifest.json').read_text())
    notes = []
    for p in manifest['presets']:
        pedal.write_preset(p['slot'], (Path(backup) / p['file']).read_bytes())
        notes.append(f'preset {preset.label(p["slot"])} restored to "{p["previous"]}"')
    for a in manifest['amps']:
        notes.append(f'amp slot {a["slot"]} held "{a["previous"]}" and cannot be restored automatically'
                     + (' (re-import its .nam file)' if a['user_import'] else ' (factory model)'))
    return notes
