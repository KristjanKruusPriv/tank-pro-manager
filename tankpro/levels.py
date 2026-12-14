"""Level matching: measure presets through the pedal, set Preset Vol to one target, verify."""
import json
import math
import time
from dataclasses import dataclass
from pathlib import Path

from . import preset
from .device import PRESET_SLOTS
from .jobs import _new_backup_dir

VOL_OFFSET = 20
TOLERANCE = 0.5
REPEAT_TOLERANCE = 0.3
RESAMPLE_CORRELATION = 0.98
SILENT_LUFS = -60.0
CLIP_DB = -0.1


class LevelError(RuntimeError):
    def __init__(self, message: str, changed: list[int] | None = None, backup: Path | None = None):
        super().__init__(message)
        self.changed = changed or []
        self.backup = backup


@dataclass
class LevelRow:
    slot: int
    name: str
    measured: float | None
    old_vol: int
    new_vol: int | None
    verified: float | None
    status: str  # 'ok' | 'flagged' | 'skipped'


@dataclass
class LevelResult:
    target: float
    rows: list[LevelRow]
    backup: Path


def _clamp(v: float) -> int:
    return max(1, min(100, round(v)))


def plan_volumes(measured: dict[int, tuple[float, int]]) -> tuple[float, dict[int, int]]:
    """{slot: (lufs, vol)} -> (target, {slot: new_vol}); the quietest preset lands on vol 100."""
    usable = {s: (lufs, vol) for s, (lufs, vol) in measured.items() if vol > 0 and math.isfinite(lufs)}
    if not usable:
        raise LevelError('no preset in the range could be measured')
    target = min(lufs + 20 * math.log10(100 / vol) for lufs, vol in usable.values())
    return target, {s: _clamp(vol * 10 ** ((target - lufs) / 20)) for s, (lufs, vol) in usable.items()}


def run_level_match(pedal, reamper, clip, first: int, last: int, backup_root: Path, progress=None,
                    settle: float = 0.8) -> LevelResult:
    if not 1 <= first <= last <= PRESET_SLOTS:
        raise LevelError(f'preset range must be within 1..{PRESET_SLOTS} with first <= last, got {first}..{last}')
    progress = progress or (lambda done, total, message: None)
    slots = list(range(first, last + 1))
    total = 2 * len(slots)

    def measure(slot):
        pedal.select_preset(slot)
        time.sleep(settle)
        return reamper.measure(clip)

    def check(slot, rec):
        if rec.lufs < SILENT_LUFS:
            raise LevelError(f'the recording of {preset.label(slot)} is silent ({rec.lufs:.1f} LUFS): '
                             'is the pedal output muted or the wrong audio device in use?')
        if rec.peak_db >= CLIP_DB:
            raise LevelError(f'the recording of {preset.label(slot)} is clipping; lower the Windows volume '
                             'for "Speakers (Sinco-Audio)"')

    # pass 1: measure; nothing is written until every check has passed
    records = {s: pedal.read_preset(s) for s in slots}
    measured, resample_checked, correlations = {}, False, []
    for done, s in enumerate(slots):
        progress(done, total, f'measuring {preset.label(s)}')
        if records[s][VOL_OFFSET] == 0:
            continue
        rec = measure(s)
        check(s, rec)
        if s == first:
            again = measure(s)
            if abs(again.lufs - rec.lufs) > REPEAT_TOLERANCE:
                raise LevelError(f'measurements are not repeatable ({rec.lufs:.2f} vs {again.lufs:.2f} LUFS)')
        if not resample_checked and preset.nam_enabled(records[s]):
            resample_checked = True
            if rec.correlation >= RESAMPLE_CORRELATION:
                raise LevelError('the pedal returned the DI unprocessed: set M-EFCS Glob -> USB Audio to Resample')
        measured[s] = rec.lufs
        correlations.append(rec.correlation)
    if correlations and min(correlations) >= RESAMPLE_CORRELATION:
        raise LevelError('every preset returned the DI unprocessed: set M-EFCS Glob -> USB Audio to Resample')

    target, new = plan_volumes({s: (lufs, records[s][VOL_OFFSET]) for s, lufs in measured.items()})

    backup = _new_backup_dir(backup_root)
    manifest = {'created': time.strftime('%Y-%m-%d %H:%M:%S') + ' (before level match)', 'amps': [], 'presets': []}
    for s in slots:
        (backup / f'preset-{s:03}.bin').write_bytes(records[s])
        manifest['presets'].append({'slot': s, 'previous': preset.name(records[s]), 'file': f'preset-{s:03}.bin'})
    (backup / 'manifest.json').write_text(json.dumps(manifest, indent=2))

    def write_vol(s, vol):
        record = bytearray(records[s])
        record[VOL_OFFSET] = vol
        pedal.write_preset(s, bytes(record))

    changed: list[int] = []
    rows = []
    try:
        for s in slots:
            if s in new and new[s] != records[s][VOL_OFFSET]:
                progress(len(slots), total, f'writing {preset.label(s)}')
                write_vol(s, new[s])
                changed.append(s)
        # pass 2: verify, correcting at most once
        for done, s in enumerate(slots):
            name, old = preset.name(records[s]), records[s][VOL_OFFSET]
            if s not in new:
                rows.append(LevelRow(s, name, None, old, None, None, 'skipped'))
                continue
            vol, verified = new[s], measured[s]
            if s in changed:
                progress(len(slots) + done, total, f'verifying {preset.label(s)}')
                rec = measure(s)
                check(s, rec)
                verified = rec.lufs
                error = verified - target
                if abs(error) > TOLERANCE:
                    corrected = _clamp(vol * 10 ** (-error / 20))
                    if corrected != vol:
                        write_vol(s, corrected)
                        vol = corrected
                        rec = measure(s)
                        check(s, rec)
                        verified = rec.lufs
            status = 'ok' if abs(verified - target) <= TOLERANCE else 'flagged'
            rows.append(LevelRow(s, name, measured[s], old, vol, verified, status))
    except Exception as e:
        raise LevelError(f'stopped after changing {len(changed)} preset(s): {e}', changed, backup) from e
    progress(total, total, 'done')
    return LevelResult(target, rows, backup)
