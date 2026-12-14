"""Convert a TONE3000 SlimmableContainer .nam file into the Tank Pro's "A2 Lite" model blob.

Blob layout (7836 bytes):
  0     b'NAM\\0'
  4     name, 13 bytes + NUL
  18    bytes 100, 150, 80, 40, 0, 0         (fixed for A2 Lite models)
  24    float32 150, -20, 20, 425, -15, 15, 1800, -10, 10   (fixed)
  60    the lite sub-model's weights as float32, NAM tensor order, every weight tensor's
        axes reversed ([out][in][k] -> [k][in][out]); biases and head scale unchanged
  7544  b'BEND' + 12 zero bytes
  7560  float32 residual DC level after layers 0..21, then the sum of all layers'
        activations (silent input), 3 channels each
"""
import json
import struct
from pathlib import Path

NAME_LENGTH = 13
HEADER_BYTES = bytes([100, 150, 80, 40, 0, 0])
HEADER_FLOATS = (150.0, -20.0, 20.0, 425.0, -15.0, 15.0, 1800.0, -10.0, 10.0)
LEAKY_SLOPE = 0.01

LITE_LAYERS = {
    'input_size': 1, 'condition_size': 1, 'channels': 3, 'bottleneck': 3,
    'head': {'out_channels': 1, 'kernel_size': 16, 'bias': True},
    'kernel_sizes': [6] * 14 + [15, 15] + [6] * 7,
    'dilations': [1, 3, 7, 17, 41, 101, 239] * 2 + [1, 13] + [1, 3, 7, 17, 41, 101, 239],
}


class NamError(ValueError):
    pass


def load(path) -> dict:
    try:
        with open(path, encoding='utf-8') as f:
            return json.load(f)
    except (OSError, UnicodeDecodeError, json.JSONDecodeError) as e:
        raise NamError(f'cannot read {Path(path).name}: {e}') from e


def model_name(nam: dict, path) -> str:
    name = (nam.get('metadata') or {}).get('name') or Path(path).stem
    return name[:NAME_LENGTH]


def _lite(nam: dict) -> dict:
    if nam.get('architecture') != 'SlimmableContainer':
        raise NamError('not a SlimmableContainer NAM file (only TONE3000 A2 files with a lite model are supported)')
    if nam.get('sample_rate', 48000) != 48000:
        raise NamError(f"sample rate {nam.get('sample_rate')} is not 48000")
    try:
        lite = min(nam['config']['submodels'], key=lambda s: s['max_value'])['model']
        layers = lite['config']['layers']
    except (KeyError, TypeError, ValueError) as e:
        raise NamError(f'malformed SlimmableContainer: {e}') from e
    cfg = layers[0] if len(layers) == 1 else {}
    expected_activation = {'type': 'LeakyReLU', 'negative_slope': LEAKY_SLOPE}
    if (lite.get('architecture') != 'WaveNet'
            or any(cfg.get(k) != v for k, v in LITE_LAYERS.items())
            or any(a != expected_activation for a in cfg.get('activation', [None]))
            or any(g != 'none' for g in cfg.get('gating_mode', ['none']))
            or not (cfg.get('layer1x1') or {}).get('active')
            or (cfg.get('head1x1') or {}).get('active')):
        raise NamError('the lite model has an unsupported architecture')
    return lite


def _tensors(cfg: dict) -> list[tuple]:
    """(shape) of each tensor in NAM export order; 3-tuples are weights, 1-tuples are vectors."""
    c, k_head = cfg['channels'], cfg['head']['kernel_size']
    shapes = [(c, cfg['input_size'], 1)]
    for k in cfg['kernel_sizes']:
        shapes += [(c, c, k), (c,), (c, cfg['condition_size'], 1), (c, c, 1), (c,)]
    shapes += [(cfg['head']['out_channels'], c, k_head), (cfg['head']['out_channels'],), (1,)]
    return shapes


def _size(shape) -> int:
    n = 1
    for s in shape:
        n *= s
    return n


def _reordered(weights: list[float], cfg: dict) -> list[float]:
    out, pos = [], 0
    for shape in _tensors(cfg):
        n = _size(shape)
        t = weights[pos:pos + n]
        if len(shape) == 3:
            o_, i_, k_ = shape
            t = [t[o * i_ * k_ + i * k_ + k] for k in range(k_) for i in range(i_) for o in range(o_)]
        out += t
        pos += n
    return out


def _dc_levels(weights: list[float], cfg: dict) -> list[float]:
    """Residual DC level after each layer but the last, then the sum of all layers' activations,
    for a silent input (what the pedal needs to start the model without a transient)."""
    c = cfg['channels']
    pos = c * cfg['input_size']
    x, total, levels = [0.0] * c, [0.0] * c, []
    kernels = cfg['kernel_sizes']
    for n, k in enumerate(kernels):
        conv = weights[pos:pos + c * c * k]; pos += c * c * k
        conv_b = weights[pos:pos + c]; pos += c
        pos += c * cfg['condition_size']  # input mixin: multiplies the (silent) input
        w1 = weights[pos:pos + c * c]; pos += c * c
        b1 = weights[pos:pos + c]; pos += c
        pre = [sum(conv[o * c * k + i * k + t] * x[i] for i in range(c) for t in range(k)) + conv_b[o]
               for o in range(c)]
        act = [v if v > 0 else LEAKY_SLOPE * v for v in pre]
        x = [x[o] + sum(w1[o * c + i] * act[i] for i in range(c)) + b1[o] for o in range(c)]
        total = [a + b for a, b in zip(total, act)]
        if n < len(kernels) - 1:
            levels += x
    return levels + total


def to_blob(nam: dict, name: str) -> bytes:
    lite = _lite(nam)
    cfg = lite['config']['layers'][0]
    weights = lite['weights']
    expected = sum(_size(s) for s in _tensors(cfg))
    if len(weights) != expected:
        raise NamError(f'lite model has {len(weights)} weights, expected {expected}')
    name_field = name.encode('ascii', 'replace')[:NAME_LENGTH].ljust(NAME_LENGTH + 1, b'\0')
    levels = _dc_levels(weights, cfg)
    return b''.join([
        b'NAM\0', name_field, HEADER_BYTES, struct.pack('<9f', *HEADER_FLOATS),
        struct.pack(f'<{expected}f', *_reordered(weights, cfg)),
        b'BEND' + bytes(12), struct.pack(f'<{len(levels)}f', *levels),
    ])
