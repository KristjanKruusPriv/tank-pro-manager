"""WinMM MIDI transport for SysEx (Windows only, standard library ctypes)."""
import ctypes
import ctypes.wintypes as wt
import queue
import sys
import threading
import time

CALLBACK_FUNCTION = 0x30000
MIM_LONGDATA = 0x3C4
MHDR_DONE = 0x1


class MIDIHDR(ctypes.Structure):
    _fields_ = [('lpData', ctypes.c_void_p), ('dwBufferLength', wt.DWORD), ('dwBytesRecorded', wt.DWORD),
                ('dwUser', ctypes.c_size_t), ('dwFlags', wt.DWORD), ('lpNext', ctypes.c_void_p),
                ('reserved', ctypes.c_size_t), ('dwOffset', wt.DWORD), ('dwReserved', ctypes.c_size_t * 8)]


class MIDIINCAPSW(ctypes.Structure):
    _fields_ = [('wMid', wt.WORD), ('wPid', wt.WORD), ('vDriverVersion', wt.UINT), ('szPname', wt.WCHAR * 32),
                ('dwSupport', wt.DWORD)]


class MIDIOUTCAPSW(ctypes.Structure):
    _fields_ = [('wMid', wt.WORD), ('wPid', wt.WORD), ('vDriverVersion', wt.UINT), ('szPname', wt.WCHAR * 32),
                ('wTechnology', wt.WORD), ('wVoices', wt.WORD), ('wNotes', wt.WORD), ('wChannelMask', wt.WORD),
                ('dwSupport', wt.DWORD)]


if sys.platform == "win32":
    MidiInProc = ctypes.WINFUNCTYPE(None, ctypes.c_void_p, wt.UINT, ctypes.c_size_t, ctypes.c_size_t, ctypes.c_size_t)


class TransportError(OSError):
    pass


def _winmm():
    w = ctypes.WinDLL('winmm')
    P, H, U = ctypes.POINTER, ctypes.c_void_p, wt.UINT
    sigs = {
        'midiInGetNumDevs': [], 'midiOutGetNumDevs': [],
        'midiInGetDevCapsW': [ctypes.c_size_t, P(MIDIINCAPSW), U],
        'midiOutGetDevCapsW': [ctypes.c_size_t, P(MIDIOUTCAPSW), U],
        'midiInOpen': [P(H), U, ctypes.c_void_p, ctypes.c_size_t, wt.DWORD],
        'midiOutOpen': [P(H), U, ctypes.c_size_t, ctypes.c_size_t, wt.DWORD],
        'midiInPrepareHeader': [H, P(MIDIHDR), U], 'midiInUnprepareHeader': [H, P(MIDIHDR), U],
        'midiInAddBuffer': [H, P(MIDIHDR), U],
        'midiInStart': [H], 'midiInStop': [H], 'midiInReset': [H], 'midiInClose': [H],
        'midiOutPrepareHeader': [H, P(MIDIHDR), U], 'midiOutUnprepareHeader': [H, P(MIDIHDR), U],
        'midiOutShortMsg': [H, U], 'midiOutLongMsg': [H, P(MIDIHDR), U], 'midiOutReset': [H], 'midiOutClose': [H],
    }
    for name, args in sigs.items():
        fn = getattr(w, name)
        fn.argtypes, fn.restype = args, U
    return w


def port_names() -> tuple[list[str], list[str]]:
    w = _winmm()
    ins, outs = [], []
    for i in range(w.midiInGetNumDevs()):
        caps = MIDIINCAPSW()
        if w.midiInGetDevCapsW(i, ctypes.byref(caps), ctypes.sizeof(caps)) == 0:
            ins.append(caps.szPname)
    for i in range(w.midiOutGetNumDevs()):
        caps = MIDIOUTCAPSW()
        if w.midiOutGetDevCapsW(i, ctypes.byref(caps), ctypes.sizeof(caps)) == 0:
            outs.append(caps.szPname)
    return ins, outs


class WinMidiTransport:
    """Send control changes and exchange SysEx messages on the MIDI ports whose name contains `name`."""

    def __init__(self, name: str = 'USB-Midi', buffers: int = 8, size: int = 4096):
        self._w = _winmm()
        ins, outs = port_names()
        in_id = next((i for i, n in enumerate(ins) if name.lower() in n.lower()), None)
        out_id = next((i for i, n in enumerate(outs) if name.lower() in n.lower()), None)
        if in_id is None or out_id is None:
            raise TransportError(f'no MIDI ports named like {name!r} (inputs {ins}, outputs {outs})')
        self._done = queue.Queue()
        self._ready = []
        self._pending = bytearray()
        self._closing = False
        self._send_lock = threading.Lock()
        self._cb = MidiInProc(self._on_midi_in)
        self._hin, self._hout = ctypes.c_void_p(), ctypes.c_void_p()
        self._check(self._w.midiOutOpen(ctypes.byref(self._hout), out_id, 0, 0, 0), 'midiOutOpen')
        try:
            self._check(self._w.midiInOpen(ctypes.byref(self._hin), in_id, ctypes.cast(self._cb, ctypes.c_void_p),
                                           0, CALLBACK_FUNCTION), 'midiInOpen')
        except TransportError:
            self._w.midiOutClose(self._hout)
            raise
        self._buffers = [ctypes.create_string_buffer(size) for _ in range(buffers)]
        self._headers = [MIDIHDR(lpData=ctypes.cast(b, ctypes.c_void_p), dwBufferLength=size) for b in self._buffers]
        for hdr in self._headers:
            self._check(self._w.midiInPrepareHeader(self._hin, ctypes.byref(hdr), ctypes.sizeof(hdr)), 'prepare')
            self._check(self._w.midiInAddBuffer(self._hin, ctypes.byref(hdr), ctypes.sizeof(hdr)), 'add buffer')
        self._check(self._w.midiInStart(self._hin), 'midiInStart')

    @staticmethod
    def _check(result: int, what: str) -> None:
        if result:
            raise TransportError(f'{what} failed with MMRESULT {result}')

    def _on_midi_in(self, handle, msg, instance, param1, param2):
        if msg == MIM_LONGDATA:
            self._done.put(param1)

    def send(self, data: bytes) -> None:
        with self._send_lock:
            if len(data) == 3 and data[0] & 0xf0 == 0xb0:
                self._check(self._w.midiOutShortMsg(self._hout, int.from_bytes(data, 'little')), 'midiOutShortMsg')
                return
            buf = ctypes.create_string_buffer(data, len(data))
            hdr = MIDIHDR(lpData=ctypes.cast(buf, ctypes.c_void_p), dwBufferLength=len(data))
            self._check(self._w.midiOutPrepareHeader(self._hout, ctypes.byref(hdr), ctypes.sizeof(hdr)), 'prepare')
            try:
                self._check(self._w.midiOutLongMsg(self._hout, ctypes.byref(hdr), ctypes.sizeof(hdr)), 'midiOutLongMsg')
                deadline = time.monotonic() + 5
                while not hdr.dwFlags & MHDR_DONE:
                    if time.monotonic() > deadline:
                        raise TransportError('MIDI output did not finish within 5 s')
                    time.sleep(0.0005)
            finally:
                self._w.midiOutUnprepareHeader(self._hout, ctypes.byref(hdr), ctypes.sizeof(hdr))

    def receive(self, timeout: float) -> bytes | None:
        deadline = time.monotonic() + timeout
        while not self._ready:
            try:
                address = self._done.get(timeout=max(deadline - time.monotonic(), 0))
            except queue.Empty:
                return None
            hdr = MIDIHDR.from_address(address)
            self._pending += ctypes.string_at(hdr.lpData, hdr.dwBytesRecorded)
            if not self._closing:
                self._w.midiInAddBuffer(self._hin, ctypes.byref(hdr), ctypes.sizeof(hdr))
            while (end := self._pending.find(0xF7)) >= 0:
                start = self._pending.rfind(0xF0, 0, end)
                if start >= 0:
                    self._ready.append(bytes(self._pending[start:end + 1]))
                del self._pending[:end + 1]
        return self._ready.pop(0)

    def close(self) -> None:
        if self._closing:
            return
        self._closing = True
        self._w.midiInStop(self._hin)
        self._w.midiInReset(self._hin)
        for hdr in self._headers:
            self._w.midiInUnprepareHeader(self._hin, ctypes.byref(hdr), ctypes.sizeof(hdr))
        self._w.midiInClose(self._hin)
        self._w.midiOutReset(self._hout)
        self._w.midiOutClose(self._hout)


class RtMidiTransport:
    """CoreMIDI and ALSA via python-rtmidi."""

    def __init__(self):
        import rtmidi

        def port(device):
            ports = device.get_ports()
            matches = [i for i, name in enumerate(ports) if 'usb-midi' in name.lower()]
            if len(matches) != 1:
                raise TransportError(f'Expected one USB-Midi port, found {ports}.')
            return matches[0]

        self.messages = queue.Queue()
        self.input = self.output = None
        try:
            self.input = rtmidi.MidiIn()
            self.output = rtmidi.MidiOut()
            self.input.ignore_types(sysex=False)
            self.input.set_callback(lambda event, _: self.messages.put(bytes(event[0])))
            self.input.open_port(port(self.input))
            self.output.open_port(port(self.output))
        except Exception as error:
            self.close()
            raise TransportError(str(error)) from error

    def send(self, data):
        self.output.send_message(list(data))

    def receive(self, timeout):
        try:
            return self.messages.get(timeout=timeout)
        except queue.Empty:
            return None

    def close(self):
        if self.input is not None:
            self.input.close_port()
        if self.output is not None:
            self.output.close_port()


MidiTransport = WinMidiTransport if sys.platform == 'win32' else RtMidiTransport
