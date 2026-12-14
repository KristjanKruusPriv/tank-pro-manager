"""388-byte Tank Pro preset records.

  0-15   name (NUL padded)
  34-43  block order
  44-53  block on/off, blocks WAH FX1 FX2 DS NAM CAB EQ MOD DLY REV
  54-63  per-block model index; NAM block: amp slot - 1
"""
SIZE = 388
NAME_LENGTH = 16
NAM_BLOCK = 4
ENABLE_OFFSET, MODEL_OFFSET = 44, 54
AMP_SLOTS = 90


class PresetError(ValueError):
    pass


def _check(record: bytes) -> None:
    if len(record) != SIZE:
        raise PresetError(f'preset record must be {SIZE} bytes, got {len(record)}')


def name(record: bytes) -> str:
    return record[:NAME_LENGTH].split(b'\0')[0].decode('latin-1')


def nam_slot(record: bytes) -> int:
    return record[MODEL_OFFSET + NAM_BLOCK] + 1


def nam_enabled(record: bytes) -> bool:
    return record[ENABLE_OFFSET + NAM_BLOCK] == 1


def with_nam(template: bytes, new_name: str, amp_slot: int) -> bytes:
    """Copy of `template` with a new name and its NAM block pointed at amp slot 1..90."""
    _check(template)
    if not nam_enabled(template):
        raise PresetError(f'template preset "{name(template)}" has its NAM block switched off')
    if not 1 <= amp_slot <= AMP_SLOTS:
        raise PresetError(f'amp slot must be 1..{AMP_SLOTS}, got {amp_slot}')
    record = bytearray(template)
    record[:NAME_LENGTH] = new_name.encode('ascii', 'replace')[:NAME_LENGTH].ljust(NAME_LENGTH, b'\0')
    record[MODEL_OFFSET + NAM_BLOCK] = amp_slot - 1
    return bytes(record)


def label(n: int) -> str:
    """Preset number 1..120 as the app shows it: bank 1..30 and letter A..D."""
    return f'{(n - 1) // 4 + 1}{"ABCD"[(n - 1) % 4]}'
