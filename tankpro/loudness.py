"""Integrated loudness (LUFS) per ITU-R BS.1770-4, mono, 48 kHz."""
import math

import numpy as np

RATE = 48000
SHELF = ((1.53512485958697, -2.69169618940638, 1.19839281085285), (-1.69065929318241, 0.73248077421585))
HIGHPASS = ((1.0, -2.0, 1.0), (-1.99004745483398, 0.99007225036621))
BLOCK, HOP = int(0.4 * RATE), int(0.1 * RATE)
ABSOLUTE_GATE, RELATIVE_GATE = -70.0, -10.0


def _biquad(x: list[float], coeffs) -> list[float]:
    (b0, b1, b2), (a1, a2) = coeffs
    y = [0.0] * len(x)
    x1 = x2 = y1 = y2 = 0.0
    for i, x0 in enumerate(x):
        y0 = b0 * x0 + b1 * x1 + b2 * x2 - a1 * y1 - a2 * y2
        y[i] = y0
        x2, x1, y2, y1 = x1, x0, y1, y0
    return y


def _loudness(power: float) -> float:
    return -0.691 + 10 * math.log10(power) if power > 0 else float('-inf')


def integrated_lufs(samples: np.ndarray, rate: int = RATE) -> float:
    if rate != RATE:
        raise ValueError(f'loudness is measured at {RATE} Hz, got {rate}')
    weighted = np.asarray(_biquad(_biquad(np.asarray(samples, dtype=np.float64).tolist(), SHELF), HIGHPASS))
    squares = np.concatenate([[0.0], np.cumsum(weighted * weighted)])
    starts = range(0, len(weighted) - BLOCK + 1, HOP)
    powers = np.array([(squares[s + BLOCK] - squares[s]) / BLOCK for s in starts])
    if powers.size == 0:
        return float('-inf')
    loud = np.array([_loudness(p) for p in powers])
    passed = powers[loud > ABSOLUTE_GATE]
    if passed.size == 0:
        return float('-inf')
    gate = _loudness(float(passed.mean())) + RELATIVE_GATE
    final = powers[(loud > ABSOLUTE_GATE) & (loud > gate)]
    return _loudness(float(final.mean()))
