"""Tank Pro SysEx framing: header fields, payload bitstream and checksum.

Frame layout (septet index counted from F0):
  0-2   F0 00 32
  3     cmd (0x09 write, 0x0D read, 0x01 ack, 0x45 identity)
  4-6   word = (n << 3) | kind, 7-bit little-endian. kind 1: full frame, n = payload + 8.
        kind 0: short frame (acks, identity), n = payload length.
  7     flag (0x40 for the amp area, 0x00 otherwise)
  full frames only:
  8     0x02
  9-12  index / offset, 7-bit little-endian
  13-16 (length << 4) | area, 7-bit little-endian
  then  payload bytes + check byte, packed LSB-first into septets, zero padded
  last  F7

check = 255 - ((H + sum(payload)) % 256), where H is the byte sum of septets 6 up to the
start of the bitstream, packed LSB-first with leading zero bits up to a byte boundary.
"""
from dataclasses import dataclass

PREFIX = b'\xf0\x00\x32'
END = 0xF7
CMD_ACK, CMD_WRITE, CMD_READ, CMD_IDENTITY = 0x01, 0x09, 0x0D, 0x45
IDENTITY_REQUEST = bytes.fromhex('f0003245000000407ff7')


class SysexError(ValueError):
    pass


@dataclass(frozen=True)
class Frame:
    cmd: int
    flag: int = 0
    index: int = 0
    length: int = 0
    area: int = 0
    payload: bytes = b''
    short: bool = False


def _septets(value: int, count: int) -> list[int]:
    if value >> (7 * count):
        raise SysexError(f'value {value} does not fit in {count} septets')
    return [(value >> (7 * i)) & 0x7F for i in range(count)]


def _value(septets) -> int:
    return sum(s << (7 * i) for i, s in enumerate(septets))


def _pack(data: bytes) -> list[int]:
    acc = nbits = 0
    out = []
    for byte in data:
        acc |= byte << nbits
        nbits += 8
        while nbits >= 7:
            out.append(acc & 0x7F)
            acc >>= 7
            nbits -= 7
    if nbits:
        out.append(acc & 0x7F)
    return out


def _unpack(septets) -> bytes:
    acc = nbits = 0
    out = bytearray()
    for s in septets:
        acc |= s << nbits
        nbits += 7
        while nbits >= 8:
            out.append(acc & 0xFF)
            acc >>= 8
            nbits -= 8
    return bytes(out)


def _header_sum(septets) -> int:
    acc = 0
    nbits = (-7 * len(septets)) % 8
    for s in septets:
        acc |= s << nbits
        nbits += 7
    return sum(acc.to_bytes(nbits // 8, 'little'))


def _check(header, payload: bytes) -> int:
    return 255 - ((_header_sum(header) + sum(payload)) % 256)


def encode(frame: Frame) -> bytes:
    if frame.short:
        word = len(frame.payload) << 3
        septets = [frame.cmd, *_septets(word, 3), frame.flag]
    else:
        word = ((len(frame.payload) + 8) << 3) | 1
        septets = [frame.cmd, *_septets(word, 3), frame.flag, 0x02,
                   *_septets(frame.index, 4), *_septets((frame.length << 4) | frame.area, 4)]
    check = _check(septets[3:], frame.payload)
    return PREFIX + bytes(septets + _pack(frame.payload + bytes([check]))) + bytes([END])


def decode(data: bytes) -> Frame:
    if len(data) < 10 or data[:3] != PREFIX or data[-1] != END:
        raise SysexError('not a Tank Pro SysEx frame')
    septets = data[3:-1]
    if any(s & 0x80 for s in septets):
        raise SysexError('data byte with high bit set')
    cmd, flag = septets[0], septets[4]
    word = _value(septets[1:4])
    kind, n = word & 7, word >> 3
    if kind == 1:
        if len(septets) < 15 or septets[5] != 0x02:
            raise SysexError('truncated or malformed full header')
        index = _value(septets[6:10])
        length_area = _value(septets[10:14])
        size, header, stream = n - 8, septets[3:14], septets[14:]
    elif kind == 0:
        index = length_area = 0
        size, header, stream = n, septets[3:5], septets[5:]
    else:
        raise SysexError(f'unknown frame kind {kind}')
    raw = _unpack(stream)
    if size < 0 or len(raw) < size + 1:
        raise SysexError('frame shorter than its declared payload')
    payload, check = raw[:size], raw[size]
    if check != _check(header, payload):
        raise SysexError('checksum mismatch')
    return Frame(cmd=cmd, flag=flag, index=index, length=length_area >> 4, area=length_area & 0xF,
                 payload=payload, short=kind == 0)


def decode_identity(data: bytes) -> tuple[str, int]:
    """Return (device name, firmware version) from an identity reply, e.g. ('TANK PRO', 38).

    The reply's text starts at bit 6 of septet 7, one bit earlier than in other frames.
    """
    if len(data) < 12 or data[:3] != PREFIX or data[-1] != END or data[3] != CMD_IDENTITY:
        raise SysexError('not an identity reply')
    text = _unpack_from_bit6(data[7], data[8:-1])
    name, _, version = text.split(b'\0')[0].decode('ascii', 'replace').rpartition('_')
    if not name or not version.isdigit():
        raise SysexError(f'unexpected identity text {text[:16]!r}')
    return name, int(version)


def _unpack_from_bit6(first: int, rest) -> bytes:
    acc, nbits = (first >> 6) & 1, 1
    out = bytearray()
    for s in rest:
        acc |= s << nbits
        nbits += 7
        while nbits >= 8:
            out.append(acc & 0xFF)
            acc >>= 8
            nbits -= 8
    return bytes(out)
