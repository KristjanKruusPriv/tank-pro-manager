"""Tank Pro operations on top of a MIDI transport.

A transport has send(data: bytes) -> None, receive(timeout: float) -> bytes | None and close().
"""
import time

from .sysex import (CMD_ACK, CMD_IDENTITY, CMD_READ, CMD_WRITE, IDENTITY_REQUEST, Frame, SysexError,
                    decode, decode_identity, encode)

AMP = 0x40           # flag for the amp/NAM area
CHUNK = 1015         # largest payload the app sends or requests in one frame

STAGING = 0          # area 0: upload buffer (amp flag) / preset storage (no flag)
PRESET_EDIT = 1
SETTINGS = 2         # global settings and status, SETTINGS_SIZE bytes
GLOBAL = 7           # preset names live at index PRESET_NAMES
MODELS = 7           # with the amp flag: stored DS, amp and cab models, back to back (firmware 40)
CAB_NAMES = 8
AMP_NAMES = 9
DS_NAMES = 0xA
AUDITION = 0xA
SELECT_PRESET = 0xE
STORE = 0xF

PRESET_NAMES = 1 << 21
AMP_SLOTS, AMP_NAME_SIZE = 90, 14
DS_SLOTS, CAB_SLOTS = 30, 90
MODEL_SIZE, CAB_SIZE = 12288, 8192      # storage per DS/amp slot and per cab slot
MODEL_SLOTS = {'ds': DS_SLOTS, 'amp': AMP_SLOTS, 'cab': CAB_SLOTS}
MODEL_BASE = {'ds': 0, 'amp': DS_SLOTS * MODEL_SIZE, 'cab': (DS_SLOTS + AMP_SLOTS) * MODEL_SIZE}
SETTINGS_SIZE = 238
PRESET_SLOTS, PRESET_NAME_SIZE, PRESET_SIZE = 120, 17, 388
OK_ACK = Frame(cmd=CMD_ACK, flag=0, payload=b'\x80', short=True)  # the pedal's reply to every accepted write


class DeviceError(RuntimeError):
    pass


def _names(raw: bytes, size: int) -> list[str]:
    return [raw[i:i + size].split(b'\0')[0].decode('latin-1').strip() for i in range(0, len(raw), size)]


class TankPro:
    def __init__(self, transport, timeout: float = 2.0, log=None):
        self.transport = transport
        self._started_drums = False
        self.timeout = timeout
        self.log = log or (lambda direction, data: None)

    def close(self) -> None:
        try:
            if self._started_drums:
                self.set_drums(False)
        finally:
            self.transport.close()

    def set_drums(self, play: bool) -> None:
        # Tank Pro v40 MIDI table, channel 1 CC12. No SysEx acknowledgement.
        self._send(bytes((0xb0, 12, 127 if play else 0)))
        self._started_drums = play

    # --- low level -------------------------------------------------------------------------------

    def _send(self, data: bytes) -> None:
        self.log('OUT', data)
        self.transport.send(data)

    def _wait(self, accept, what: str, timeout: float | None = None) -> bytes:
        deadline = time.monotonic() + (timeout or self.timeout)
        while True:
            remaining = deadline - time.monotonic()
            data = self.transport.receive(max(remaining, 0))
            if data is None:
                if remaining <= 0:
                    raise DeviceError(f'no reply to {what}')
                continue
            self.log('IN', data)
            if accept(data):
                return data

    def _write_frame(self, frame: Frame, timeout: float | None = None) -> None:
        self._send(encode(frame))
        what = f'write area {frame.area:#x} index {frame.index}'
        reply = self._wait(lambda d: d[3:4] == bytes([CMD_ACK]), what, timeout)
        try:
            ack = decode(reply)
        except SysexError as e:
            raise DeviceError(f'bad ack to {what}: {e}') from e
        if ack != OK_ACK:
            raise DeviceError(f'device rejected {what}: {reply.hex(" ")}')

    def identify(self, attempts: int = 3) -> tuple[str, int]:
        """Ask the pedal for its name and firmware. Retried, because the first message after the
        MIDI service starts can be lost; the request is read-only, so repeating it is harmless."""
        for attempt in range(attempts):
            self._send(IDENTITY_REQUEST)
            try:
                return decode_identity(self._wait(lambda d: d[3:4] == bytes([CMD_IDENTITY]), 'identity request'))
            except DeviceError:
                if attempt == attempts - 1:
                    raise

    def read(self, area: int, index: int, length: int, flag: int = 0) -> bytes:
        out = bytearray()
        for offset in range(0, length, CHUNK):
            size = min(CHUNK, length - offset)
            request = Frame(cmd=CMD_READ, flag=flag, index=index + offset, length=size, area=area)
            self._send(encode(request))

            def matches(d):
                if d[3:4] == bytes([CMD_ACK]):
                    return True  # the pedal answers an unreadable request with an ack frame
                if d[3:4] != bytes([CMD_READ]):
                    return False
                f = decode(d)
                return (f.area, f.index, f.length) == (area, index + offset, size)

            what = f'read area {area:#x} index {index + offset}'
            reply = decode(self._wait(matches, what))
            if reply.cmd == CMD_ACK:
                raise DeviceError(f'device refused {what}')
            if len(reply.payload) != size:
                raise DeviceError(f'short read: wanted {size} bytes, got {len(reply.payload)}')
            out += reply.payload
        return bytes(out)

    def write(self, area: int, index: int, data: bytes, flag: int = 0) -> None:
        for offset in range(0, len(data), CHUNK):
            chunk = data[offset:offset + CHUNK]
            self._write_frame(Frame(cmd=CMD_WRITE, flag=flag, index=index + offset, length=len(chunk),
                                    area=area, payload=chunk))

    # --- names -----------------------------------------------------------------------------------

    def read_amp_names(self) -> list[str]:
        return _names(self.read(AMP_NAMES, 0, AMP_SLOTS * AMP_NAME_SIZE, AMP), AMP_NAME_SIZE)

    def read_preset_names(self) -> list[str]:
        return _names(self.read(GLOBAL, PRESET_NAMES, PRESET_SLOTS * PRESET_NAME_SIZE), PRESET_NAME_SIZE)

    def read_cab_names(self) -> list[str]:
        return _names(self.read(CAB_NAMES, 0, CAB_SLOTS * AMP_NAME_SIZE, AMP), AMP_NAME_SIZE)

    def read_ds_names(self) -> list[str]:
        return _names(self.read(DS_NAMES, 0, DS_SLOTS * AMP_NAME_SIZE, AMP), AMP_NAME_SIZE)

    def read_settings(self) -> bytes:
        return self.read(SETTINGS, 0, SETTINGS_SIZE)

    def read_model(self, kind: str, slot: int) -> bytes:
        """Stored contents of a 'ds', 'amp' or 'cab' slot, numbered from 1. Changes nothing on the pedal."""
        if kind not in MODEL_BASE:
            raise ValueError(f'unknown model kind {kind!r}')
        if not 1 <= slot <= MODEL_SLOTS[kind]:
            raise ValueError(f'{kind} slot must be 1..{MODEL_SLOTS[kind]}, got {slot}')
        size = CAB_SIZE if kind == 'cab' else MODEL_SIZE
        return self.read(MODELS, MODEL_BASE[kind] + (slot - 1) * size, size, AMP)

    # --- NAM models ------------------------------------------------------------------------------

    def audition(self, blob: bytes) -> None:
        """Load a converted model live without storing it in any slot."""
        self.write(STAGING, 0, blob, AMP)
        self._write_frame(Frame(cmd=CMD_WRITE, flag=AMP, index=0, length=1, area=AUDITION, payload=b'\x01'),
                          timeout=max(self.timeout, 3.0))

    def store_nam(self, slot: int, blob: bytes) -> None:
        """Store a converted model in amp slot 1..90."""
        self.store_model('amp', slot, blob)

    def store_model(self, kind: str, slot: int, blob: bytes) -> None:
        # Firmware 40 STORE uses the high index byte for the bank and the low byte for the slot.
        bank = {'amp': 0, 'cab': 1, 'ds': 2}[kind]
        if not 1 <= slot <= MODEL_SLOTS[kind]:
            raise ValueError(f'{kind} slot must be 1..{MODEL_SLOTS[kind]}, got {slot}')
        index = (bank << 8) | (slot - 1)
        self.write(STAGING, 0, blob, AMP)
        self._write_frame(Frame(cmd=CMD_WRITE, flag=AMP, index=index, length=1, area=STORE, payload=b'\x00'),
                          timeout=max(self.timeout, 3.0))

    # --- presets ---------------------------------------------------------------------------------

    def select_preset(self, n: int) -> None:
        if not 1 <= n <= PRESET_SLOTS:
            raise ValueError(f'preset must be 1..{PRESET_SLOTS}, got {n}')
        self._write_frame(Frame(cmd=CMD_WRITE, index=n - 1, length=1, area=SELECT_PRESET, payload=b'\x01'))

    def read_current_preset(self) -> bytes:
        return self.read(PRESET_EDIT, 0, PRESET_SIZE)

    def read_preset(self, n: int) -> bytes:
        """Stored record of preset slot 1..120 (does not change the active preset)."""
        if not 1 <= n <= PRESET_SLOTS:
            raise ValueError(f'preset must be 1..{PRESET_SLOTS}, got {n}')
        return self.read(STAGING, (n - 1) * PRESET_SIZE, PRESET_SIZE)

    def write_preset(self, n: int, record: bytes) -> None:
        """Store a 388-byte preset record in preset slot 1..120."""
        if not 1 <= n <= PRESET_SLOTS:
            raise ValueError(f'preset must be 1..{PRESET_SLOTS}, got {n}')
        if len(record) != PRESET_SIZE:
            raise ValueError(f'preset record must be {PRESET_SIZE} bytes, got {len(record)}')
        self.write(STAGING, (n - 1) * PRESET_SIZE, record)
        self._write_frame(Frame(cmd=CMD_WRITE, index=0, length=0, area=STORE), timeout=max(self.timeout, 3.0))
