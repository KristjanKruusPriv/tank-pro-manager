"""DI loading, clip choice, and reamping a clip through the pedal over USB audio."""
import struct
from dataclasses import dataclass
from pathlib import Path

import numpy as np

from .loudness import integrated_lufs

RATE = 48000
MIN_SIGNAL_SECONDS = 4
SIGNAL_RANGE_DB = 30
LEAD_IN, TAIL = 0.3, 1.0


class AudioError(RuntimeError):
    pass


@dataclass
class Recording:
    lufs: float
    correlation: float
    peak_db: float


def load_wav(path) -> np.ndarray:
    """Mono float32 samples of a 48 kHz WAV (PCM 16/24/32-bit or float32; channels are averaged)."""
    data = Path(path).read_bytes()
    if len(data) < 12 or data[:4] != b'RIFF' or data[8:12] != b'WAVE':
        raise AudioError(f'{Path(path).name} is not a WAV file')
    fmt = body = None
    i = 12
    while i + 8 <= len(data):
        cid, size = data[i:i + 4], struct.unpack_from('<I', data, i + 4)[0]
        if cid == b'fmt ':
            fmt = struct.unpack_from('<HHIIHH', data, i + 8)
        elif cid == b'data':
            body = data[i + 8:i + 8 + size]
        i += 8 + size + (size & 1)
    if fmt is None or body is None:
        raise AudioError(f'{Path(path).name} has no audio data')
    tag, channels, rate, _, _, bits = fmt
    if rate != RATE:
        raise AudioError(f'the DI must be 48 kHz, {Path(path).name} is {rate} Hz')
    if tag == 3 and bits == 32:
        samples = np.frombuffer(body, '<f4').astype(np.float32)
    elif tag == 1 and bits == 16:
        samples = np.frombuffer(body, '<i2') / 32768.0
    elif tag == 1 and bits == 32:
        samples = np.frombuffer(body, '<i4') / 2147483648.0
    elif tag == 1 and bits == 24:
        raw = np.frombuffer(body[:len(body) // 3 * 3], np.uint8).reshape(-1, 3).astype(np.int32)
        ints = raw[:, 0] | (raw[:, 1] << 8) | (raw[:, 2] << 16)
        samples = np.where(ints & 0x800000, ints - 0x1000000, ints) / 8388608.0
    else:
        raise AudioError(f'unsupported WAV format (format {tag}, {bits}-bit)')
    usable = len(samples) // channels * channels
    return samples[:usable].reshape(-1, channels).mean(axis=1).astype(np.float32)


def busiest(samples: np.ndarray, seconds: float = 8.0) -> np.ndarray:
    """The loudest `seconds` of the DI, in whole-second steps. Needs at least 4 s of playing."""
    n = len(samples) // RATE
    energy = np.array([float(np.mean(np.square(samples[k * RATE:(k + 1) * RATE], dtype=np.float64)))
                       for k in range(n)])
    if n == 0 or energy.max() <= 0:
        raise AudioError('the DI is silent')
    loud = energy > energy.max() * 10 ** (-SIGNAL_RANGE_DB / 10)
    if loud.sum() < MIN_SIGNAL_SECONDS:
        raise AudioError(f'the DI needs at least {MIN_SIGNAL_SECONDS} s of playing, it has {int(loud.sum())} s')
    width = min(int(seconds), n)
    start = int(np.argmax(np.convolve(energy, np.ones(width), 'valid')))
    return samples[start * RATE:(start + width) * RATE]


class Reamper:
    """Plays a clip into the pedal's USB audio input and measures what comes back."""

    def __init__(self, device_name: str = 'Sinco-Audio'):
        import sounddevice as sd
        self._sd = sd
        mme = [i for i, api in enumerate(sd.query_hostapis()) if api['name'] == 'MME']
        devices = list(enumerate(sd.query_devices()))

        def find(kind):
            for i, d in devices:
                if device_name in d['name'] and (not mme or d['hostapi'] in mme) and d[f'max_{kind}_channels'] >= 1:
                    return i
            raise AudioError(f'no "{device_name}" {kind} device found; is the pedal connected?')
        self._input, self._output = find('input'), find('output')

    def measure(self, clip: np.ndarray) -> Recording:
        clip = np.asarray(clip, dtype=np.float32)
        play = np.concatenate([np.zeros(int(LEAD_IN * RATE), np.float32), clip,
                               np.zeros(int(TAIL * RATE), np.float32)])
        try:
            recorded = self._sd.playrec(np.column_stack([play, play]), RATE, channels=2,
                                        device=(self._input, self._output), blocking=True)[:, 0]
        except self._sd.PortAudioError as e:
            raise AudioError(f'audio playback/recording failed: {e}') from e
        size = len(recorded) + len(clip)
        corr = np.fft.irfft(np.fft.rfft(recorded, size) * np.conj(np.fft.rfft(clip, size)), size)
        lag = int(np.argmax(np.abs(corr[:len(recorded) - len(clip) + 1])))
        aligned = recorded[lag:lag + len(clip)].astype(np.float64)
        peak = float(np.max(np.abs(recorded)))
        correlation = float(np.corrcoef(aligned, clip)[0, 1]) if np.std(aligned) > 0 else 0.0
        return Recording(lufs=integrated_lufs(aligned, RATE), correlation=correlation,
                         peak_db=20 * np.log10(peak) if peak > 0 else float('-inf'))

    def close(self) -> None:
        self._sd.stop()
