"""Line-based desktop adapter for the existing Tank Pro device tools."""
import json
import os
import struct
import sys
import threading
import time
from tempfile import NamedTemporaryFile
from pathlib import Path

from . import backup, jobs, preset
from .device import AMP_SLOTS, CAB_SLOTS, DS_SLOTS, PRESET_EDIT, PRESET_SIZE, PRESET_SLOTS, SETTINGS
from .levels import VOL_OFFSET
from .server import MAX_DI_UPLOAD, MAX_UPLOAD, Session
from .stems import StemStudio

MODEL_LIMITS = {3: DS_SLOTS, 4: AMP_SLOTS, 5: CAB_SLOTS}
PRESET_ORDER = slice(34, 44)
BANK_TRAILER = b"PATCHEND"
copied_record = None
last_active_slot = None


def require_exclusive():
    if session.app_running():
        raise RuntimeError("Close the original pedal editor before using the USB connection.")


# Firmware 40, by block and model ID. FX2 shares FX1's definitions.
EFFECTS = json.loads(Path(__file__).with_name("effects.json").read_text())
EFFECTS[2] = EFFECTS[1]


def controls(block, model):
    if not 0 <= block < len(EFFECTS) or model < 0:
        raise ValueError("Invalid pedal block or model.")
    if block in MODEL_LIMITS:
        return EFFECTS[block][0][1]
    if model >= len(EFFECTS[block]):
        raise ValueError("Unsupported effect model.")
    return EFFECTS[block][model][1]


def unpack(record):
    return {
        "name": preset.name(record),
        "volume": record[VOL_OFFSET],
        "pan": struct.unpack_from("<h", record, 18)[0],
        "bpm": struct.unpack_from("<h", record, 22)[0],
        "parameters": [list(struct.unpack_from("<12h", record, 64 + 24*i)) for i in range(10)],
        "order": list(record[PRESET_ORDER]),
        "enabled": [b == 1 for b in record[preset.ENABLE_OFFSET:preset.ENABLE_OFFSET + 10]],
        "models": list(record[preset.MODEL_OFFSET:preset.MODEL_OFFSET + 10]),
    }


def changes(record, request):
    updated = bytearray(record)
    volume = int(request["volume"])
    if volume != record[VOL_OFFSET]:
        if not 0 <= volume <= 100:
            raise ValueError("Preset volume must be between 0 and 100.")
        updated[VOL_OFFSET] = volume
    name = request["name"]
    if name != preset.name(record):
        name = name.strip().encode("latin-1")
        if not name or len(name) > preset.NAME_LENGTH or any(b < 32 for b in name):
            raise ValueError("Use 1 to 16 letters, numbers, or punctuation for the preset name.")
        updated[:preset.NAME_LENGTH] = name.ljust(preset.NAME_LENGTH, b"\0")
    if len(request["enabled"]) != 10:
        raise ValueError("Expected ten pedal switches.")
    for i, enabled in enumerate(request["enabled"]):
        offset = preset.ENABLE_OFFSET + i
        if bool(enabled) != (record[offset] == 1):
            updated[offset] = int(bool(enabled))
    order = request.get("order")
    if order is not None:
        if sorted(order) != list(range(10)):
            raise ValueError("Each effect must occur exactly once in the signal chain.")
        updated[PRESET_ORDER] = bytes(order)
    for index, model in request["models"].items():
        i, model = int(index), int(model)
        if i in MODEL_LIMITS:
            if not 0 <= model < MODEL_LIMITS[i]:
                raise ValueError("Model slot is out of range.")
        else:
            params = controls(i, model)
            if model != record[preset.MODEL_OFFSET + i]:
                defaults = [default for _, _, _, default in params]
                struct.pack_into("<12h", updated, 64 + 24*i, *defaults, *([0]*(12-len(defaults))))
        updated[preset.MODEL_OFFSET + i] = model
    if request.get("pan") is not None:
        pan = int(request["pan"])
        if not -100 <= pan <= 100:
            raise ValueError("Pan must be between L100 and R100.")
        struct.pack_into("<h", updated, 18, pan)
    if request.get("bpm") is not None:
        bpm = int(request["bpm"])
        if not 40 <= bpm <= 240:
            raise ValueError("Tempo must be between 40 and 240 BPM.")
        struct.pack_into("<h", updated, 22, bpm)
    for key, (model, value) in request.get("knobs", {}).items():
        block, knob = divmod(int(key), 12)
        params = controls(block, model)
        if knob >= len(params):
            raise ValueError("Unknown pedal parameter.")
        _, low, high, _ = params[knob]
        if updated[preset.MODEL_OFFSET + block] != model:
            raise ValueError("The pedal model changed. Reload the preset.")
        if not low <= value <= high:
            raise ValueError("Pedal parameter out of range.")
        struct.pack_into("<h", updated, 64 + 2*int(key), value)
    return bytes(updated)


def active_slot(pedal, status=None):
    global last_active_slot
    if status is None:
        status = pedal.read_settings()
    last_active_slot = status[0] + 1 if status[0] == status[1] and status[0] < PRESET_SLOTS else None
    return last_active_slot


def select_active(pedal, slot):
    pedal.select_preset(slot)
    deadline = time.monotonic() + 1.0
    while active_slot(pedal) != slot:
        if time.monotonic() >= deadline:
            raise RuntimeError("The pedal did not confirm the selected preset.")
        time.sleep(0.05)


def update_preset(request, op):
    with session.lock:
        pedal = session._require_writable()
        slot = int(request["slot"])
        if op in ("apply", "preview"):
            current_slot = active_slot(pedal)
            if current_slot != slot:
                if op == "preview":
                    raise RuntimeError("The pedal changed to another preset. Use Apply to pedal to switch back.")
                select_active(pedal, slot)
            current = pedal.read_current_preset()
            updated = changes(current, request)
            switched = {
                i for i in range(10) if i not in MODEL_LIMITS
                and current[preset.MODEL_OFFSET+i] != updated[preset.MODEL_OFFSET+i]
            }
            for field in (
                slice(0, preset.NAME_LENGTH), slice(VOL_OFFSET, VOL_OFFSET + 1), PRESET_ORDER,
                slice(preset.ENABLE_OFFSET, preset.MODEL_OFFSET),
                slice(preset.MODEL_OFFSET, preset.MODEL_OFFSET + 10), slice(18, 20), slice(22, 24),
                *(slice(64 + 24*i, 88 + 24*i) for i in switched),
                *(slice(64 + 2*int(k), 66 + 2*int(k)) for k in request.get("knobs", {}) if int(k)//12 not in switched),
            ):
                if current[field] != updated[field]:
                    pedal.write(PRESET_EDIT, field.start, updated[field])
            readback = pedal.read_current_preset()
        else:
            stored = pedal.read_preset(slot)
            current = pedal.read_current_preset() if active_slot(pedal) == slot else stored
            updated = changes(current, request)
            destination = int(request["destination"]) if op == "save_as" else slot
            if not 1 <= destination <= PRESET_SLOTS:
                raise ValueError("Destination preset is out of range.")
            if stored != updated or destination != slot:
                pedal.write_preset(destination, updated)
            readback = pedal.read_preset(destination)
            session.preset_names[destination - 1] = preset.name(readback).strip()
            if readback != updated:
                raise RuntimeError("The stored preset differs from the requested preset.")
        if any(a != b and b != c for a, b, c in zip(current, updated, readback)):
            raise RuntimeError("The pedal returned different values. Read the preset again.")
        return None if op == "save_as" else unpack(readback)


def preset_file(path, count):
    size = count * PRESET_SIZE
    data = file_content(path, size + len(BANK_TRAILER))
    if len(data) == size + len(BANK_TRAILER) and data.endswith(BANK_TRAILER):
        data = data[:-len(BANK_TRAILER)]
    elif count != 1 or len(data) != size:
        kind = "single preset" if count == 1 else "bank of 120 presets"
        raise ValueError(f"Choose a valid Tank Pro {kind} file.")
    records = [data[i:i + PRESET_SIZE] for i in range(0, size, PRESET_SIZE)]
    for record in records:
        if sorted(record[PRESET_ORDER]) != list(range(10)):
            raise ValueError("A preset has an invalid signal chain. No slots were changed.")
        if any(value > 1 for value in record[preset.ENABLE_OFFSET:preset.MODEL_OFFSET]):
            raise ValueError("A preset has an invalid effect switch value. No slots were changed.")
    return records


def export_presets(path, slots, draft=None):
    with session.lock:
        session._not_busy()
        require_exclusive()
        pedal = session._require_pedal()
        if draft is None:
            data = b"".join(pedal.read_preset(slot) for slot in slots)
        else:
            slot, = slots
            source = pedal.read_current_preset() if active_slot(pedal) == slot else pedal.read_preset(slot)
            data = changes(source, draft)
    if len(slots) == PRESET_SLOTS:
        data += BANK_TRAILER
    destination = Path(path)
    with NamedTemporaryFile(dir=destination.parent, prefix=".preset-", delete=False) as temporary:
        pending = Path(temporary.name)
        try:
            temporary.write(data)
            temporary.close()
            os.replace(pending, destination)
        finally:
            temporary.close()
            pending.unlink(missing_ok=True)
    return {"count": len(slots)}


def write_presets(replacements):
    with session.lock:
        pedal = session._require_writable()
        session.job = {"state": "running", "kind": "presets", "done": 0,
                       "total": len(replacements), "message": "Backing up destination presets"}

    def run():
        written = []
        with session.lock:
            try:
                folder = jobs._new_backup_dir(session.data_dir / "backups")
                entries = []
                for slot in replacements:
                    previous = pedal.read_preset(slot)
                    file = f"preset-{slot:03}.bin"
                    (folder / file).write_bytes(previous)
                    entries.append({"slot": slot, "previous": preset.name(previous), "file": file})
                manifest = {"created": time.strftime("%Y-%m-%d %H:%M:%S"), "amps": [], "presets": entries}
                (folder / "manifest.json").write_text(json.dumps(manifest, indent=2))
                session.job["backup"] = folder.name
                for slot, record in replacements.items():
                    session.job["message"] = f"Writing preset {preset.label(slot)}"
                    pedal.write_preset(slot, record)
                    written.append(preset.label(slot))
                    actual = pedal.read_preset(slot)
                    if actual != record:
                        raise RuntimeError(f"Readback differed in preset {preset.label(slot)}.")
                    session.preset_names[slot - 1] = preset.name(actual).strip()
                    session.job["done"] = len(written)
                session.job.update(state="done", message="Presets saved and verified")
            except Exception as error:
                session.job.update(state="failed", error=str(error), completed=written)
    threading.Thread(target=run, daemon=True).start()


def slot_arg(value):
    slot = int(value)
    if not 1 <= slot <= PRESET_SLOTS:
        raise ValueError("Preset slot is out of range.")
    return slot


def file_content(path, limit):
    with Path(path).open("rb") as f:
        data = f.read(limit + 1)
    if len(data) > limit:
        raise ValueError("This file exceeds the size supported by the companion tool.")
    return data


def backup_list():
    entries = session.backups()
    for entry in entries:
        manifest = session.data_dir / "backups" / entry["name"] / "manifest.json"
        metadata = json.loads(manifest.read_text())
        entry["kind"] = metadata.get("kind", "preset")
        if entry["kind"] == "full":
            entry["ds_count"] = len(metadata["ds"])
            entry["cab_count"] = len(metadata["cabs"])
    return entries


def full_backup(restore_from=None):
    session._not_busy()
    with session.lock:
        require_exclusive()
        pedal = session._require_writable() if restore_from else session._require_pedal()
        session.job = {"state": "running", "kind": "restore_full" if restore_from else "backup",
                       "done": 0, "total": PRESET_SLOTS + DS_SLOTS + AMP_SLOTS + CAB_SLOTS,
                       "message": "Checking backup" if restore_from else "Reading the pedal"}

    def progress(done, total, message):
        session.job.update(done=done, total=total, message=message)

    def before_write(folder):
        session.job["backup"] = folder.name
        require_exclusive()

    def run():
        root = session.data_dir / "backups"
        with session.lock:
            try:
                if restore_from:
                    backup.restore_full(pedal, restore_from, root, progress, before_write)
                    session._refresh_names()
                    status = pedal.read_settings()
                    active_slot(pedal, status)
                    session.job.update(models={"3": pedal.read_ds_names(), "5": pedal.read_cab_names()},
                                       settings=settings_values(status))
                else:
                    folder = backup.full_backup(pedal, root, progress)
                    session.job["backup"] = folder.name
                session.job.update(state="done")
            except Exception as error:
                message = str(error)
                if restore_from and "backup" in session.job:
                    message = f'{session.job["message"]} failed. {message} The pedal may be partially restored. Reconnect before continuing.'
                session.job.update(state="failed", error=message)
    threading.Thread(target=run, daemon=True).start()


def backup_folder(name):
    if not name or Path(name).name != name or name in {".", ".."}:
        raise ValueError("Choose a backup from the list.")
    folder = session.data_dir / "backups" / name
    if not (folder / "manifest.json").is_file():
        raise ValueError("This backup no longer exists.")
    return folder


# Tank Pro v40. Only these individual fields may be written in the status area.
# (offset, format, minimum, maximum)
SETTINGS_FIELDS = {
    "output": (4, "B", 0, 2), "usb": (5, "B", 0, 3),
    "volume.0": (2, "B", 0, 100), "volume.1": (212, "B", 0, 100),
    "looper.0": (18, "B", 0, 100), "looper.1": (14, "B", 0, 100),
    "auto": (17, "B", 0, 3), "position": (16, "B", 0, 1), "sync": (19, "B", 0, 2),
    "drum": (22, "B", 0, 100), "linked": (29, "?", 0, 1), "tempo": (24, "B", 40, 240),
    **{f"eq.q.{i}": (40+i, "B", 7, 100) for i in range(4)},
    **{f"eq.gain.{i}": (44+i, "b", -18, 18) for i in range(4)},
    **{f"eq.freq.{i}": (48+2*i, "H", 20, 20000) for i in range(4)},
    "eq.low_cut": (56, "H", 19, 20000), "eq.high_cut": (58, "H", 20, 20500),
    "eq.enabled": (60, "?", 0, 1),
}


def settings_values(raw):
    values = {key: struct.unpack_from("<"+fmt, raw, offset)[0]
              for key, (offset, fmt, _, _) in SETTINGS_FIELDS.items()}
    for i in range(2):
        values[f"tails.{i}"] = 2 if raw[221] & (4 << i) else int(bool(raw[221] & (1 << i)))
    return values


def apply_settings(pedal, edits):
    raw = pedal.read_settings()
    current = settings_values(raw)
    tails = raw[221]
    writes = {}
    for key, (old, value) in edits.items():
        if key not in current or type(value) is not type(current[key]):
            raise ValueError("Invalid pedal setting.")
        if current[key] != old:
            raise RuntimeError("Settings changed on the pedal. Reload before applying.")
        if key.startswith("tails."):
            if value not in (0, 1, 2):
                raise ValueError("Invalid effect tail mode.")
            shift = int(key[-1])
            tails = (tails & ~(5 << shift)) | ((0, 1, 5)[value] << shift)
            writes[221] = bytes([tails])
        else:
            offset, fmt, low, high = SETTINGS_FIELDS[key]
            if not low <= value <= high or (key == "eq.high_cut" and 20000 < value < 20500):
                raise ValueError(f"{key} is outside the pedal range.")
            writes[offset] = struct.pack("<"+fmt, value)
    if 24 in writes and writes.get(29, raw[29:30]) != bytes([0]):
        raise ValueError("Turn off BPM Sync before changing drum tempo.")
    # Unlink before changing drum BPM or the pedal also changes the live preset.
    if 29 in writes:
        pedal.write(SETTINGS, 29, writes.pop(29))
    for offset, payload in writes.items():
        pedal.write(SETTINGS, offset, payload)
    result = settings_values(pedal.read_settings())
    if any(result[key] != value for key, (_, value) in edits.items()):
        raise RuntimeError("Settings readback differed. Reload to check the pedal.")
    return result


def drum_loop(bpm, volume, steps):
    import numpy as np
    if len(steps) != 3 or any(type(mask) is not int or not 0 <= mask <= 65535 for mask in steps):
        raise ValueError("Choose a 16-step drum pattern.")
    length = round(44100 * 240 / bpm)
    t = np.arange(round(44100 * 60 / bpm)) / 44100
    noise = np.random.default_rng(0).uniform(-1, 1, len(t))
    kick = np.sin(2*np.pi*(52*t - 2*np.exp(-45*t))) * np.exp(-13*t)
    snare = (noise + 0.4*np.sin(2*np.pi*175*t)) * np.exp(-22*t)
    hats = np.diff(noise, prepend=0) * np.exp(-100*t) * 0.16
    mix = np.zeros(length + len(t), dtype="float32")
    for mask, sound in zip(steps, (kick, snare, hats)):
        for i in range(16):
            if mask & (1 << i):
                start = round(length * i / 16)
                mix[start:start+len(t)] += sound
    mix[:len(t)] += mix[length:]
    return np.clip(mix[:length] * (volume / 500), -1, 1)


def dispatch(op, a):
    global copied_record, last_active_slot
    if op in ("settings", "apply_settings", "pedal_drum"):
        require_exclusive()
        with session.lock:
            pedal = session._require_pedal()
            session._not_busy()
            if session.device["firmware"] != 40:
                raise RuntimeError("Device settings require Tank Pro firmware 40.")
            if op == "pedal_drum":
                if not isinstance(a.get("play"), bool):
                    raise ValueError("Choose Play or Stop.")
                session._require_writable().set_drums(a["play"])
                return a["play"]
            if op == "settings":
                return settings_values(pedal.read_settings())
            return apply_settings(session._require_writable(), a)
    if op == "drum":
        if not a:
            import sounddevice as sd
            sd.stop()
            return False
        session._not_busy()
        bpm, volume = int(a["bpm"]), int(a["volume"])
        if not 40 <= bpm <= 240 or not 0 <= volume <= 100:
            raise ValueError("Invalid drum tempo or volume.")
        loop = drum_loop(bpm, volume, a["steps"])
        if a.get("export"):
            import wave
            with wave.open(a["export"], "wb") as wav:
                wav.setparams((1, 2, 44100, 0, "NONE", ""))
                wav.writeframes((loop * 32767).astype("<i2").tobytes())
            return "exported"
        import sounddevice as sd
        sd.play(loop, 44100, loop=True)
        return True
    if op.startswith("audio_"):
        return audio_studio.dispatch(op, a or {})
    if op == "discover":
        require_exclusive()
        pedal = session.pedal_factory(session._log)
        try:
            name, firmware = pedal.identify()
            return {"name": name, "firmware": firmware}
        finally:
            pedal.close()
    if op == "connect":
        require_exclusive()
        session.version_ack = False
        session.connect()
        names, notes = {}, []
        for key, read in [("3", session.pedal.read_ds_names), ("5", session.pedal.read_cab_names)]:
            try:
                names[key] = read()
            except RuntimeError as error:
                notes.append(str(error))
        settings = {}
        try:
            status = session.pedal.read_settings()
            active_slot(session.pedal, status)
            if session.device["firmware"] == 40:
                settings = {"settings": settings_values(status)}
        except RuntimeError as error:
            notes.append(str(error))
            last_active_slot = None
        return {"models": names, "notes": notes, **settings}
    if op == "state":
        return None
    if op == "disconnect":
        session.disconnect()
        copied_record = last_active_slot = None
        session.version_ack = False
        return None
    if op == "ack":
        session.ack_firmware()
        return None
    if op == "load":
        session._not_busy()
        require_exclusive()
        slot = slot_arg(a["slot"])
        with session.lock:
            pedal = session._require_pedal()
            if a.get("live") and active_slot(pedal) == slot:
                return unpack(pedal.read_current_preset())
            return unpack(pedal.read_preset(slot))
    if op == "activate":
        with session.lock:
            pedal = session._require_writable()
            slot = slot_arg(a["slot"])
            select_active(pedal, slot)
            return unpack(pedal.read_current_preset())
    if op in ("save", "save_as", "apply", "preview"):
        return update_preset(a, op)
    if op == "copy":
        with session.lock:
            session._not_busy()
            require_exclusive()
            pedal = session._require_pedal()
            slot = slot_arg(a["slot"])
            source = pedal.read_current_preset() if active_slot(pedal) == slot else pedal.read_preset(slot)
            copied_record = changes(source, a)
        return None
    if op == "paste":
        if copied_record is None:
            raise ValueError("Copy a preset first.")
        return write_presets({slot_arg(a["slot"]): copied_record})
    if op == "swap":
        slot, destination = slot_arg(a["slot"]), slot_arg(a["destination"])
        if slot == destination:
            raise ValueError("Choose a different destination preset.")
        with session.lock:
            pedal = session._require_writable()
            return write_presets({slot: pedal.read_preset(destination), destination: pedal.read_preset(slot)})
    if op == "export_one":
        return export_presets(a["path"], [slot_arg(a["slot"])], a)
    if op == "export_bank":
        return export_presets(a["path"], list(range(1, PRESET_SLOTS + 1)))
    if op == "import_one":
        record, = preset_file(a["path"], 1)
        return write_presets({slot_arg(a["slot"]): record})
    if op == "import_bank":
        records = preset_file(a["path"], PRESET_SLOTS)
        return write_presets(dict(enumerate(records, 1)))
    if op == "add":
        for name in a["paths"]:
            path = Path(name)
            session.add_file(path.name, file_content(path, MAX_UPLOAD))
        return None
    if op == "rename":
        return session.rename_file(a["id"], a["name"])
    if op == "remove":
        return session.remove_file(a["id"])
    if op == "audition":
        return session.audition(a["id"])
    if op == "plan":
        return session.plan(a)
    if op == "run":
        return session.run(a)
    if op == "di":
        path = Path(a["path"])
        return session.set_di(path.name, file_content(path, MAX_DI_UPLOAD))
    if op == "levels":
        first, last = int(a["first"]), int(a["last"])
        if not 1 <= first <= last <= 120:
            raise ValueError("Choose an ascending range of preset slots.")
        return session.run_levels(a)
    if op == "import_backup":
        session._not_busy()
        folder = backup.import_backup(Path(a["path"]), session.data_dir / "backups")
        return {"name": folder.name, "backups": backup_list()}
    if op == "backups":
        return backup_list()
    if op == "backup":
        return full_backup()
    if op == "verify":
        return {"damaged": backup.damaged_files(backup_folder(a["backup"]))}
    if op == "restore_full":
        return full_backup(backup_folder(a["backup"]))
    if op == "restore":
        folder = backup_folder(a["backup"])
        manifest = json.loads((folder / "manifest.json").read_text())
        if manifest.get("kind") == "full" and backup.damaged_files(folder):
            raise ValueError("Backup integrity check failed. No presets were written.")
        return session.restore(a)
    raise ValueError("Unsupported desktop action.")


def main(data_dir):
    global session, audio_studio
    session = Session(data_dir)
    audio_studio = StemStudio(session)
    sys.stdin.reconfigure(encoding="utf-8")
    try:
        for line in sys.stdin:
            try:
                request = json.loads(line)
                response = {"data": dispatch(request["op"], request.get("args", {}))}
            except Exception as error:
                response = {"error": str(error)}
            response["state"] = session.state()
            response["state"]["audio"] = audio_studio.state()
            response["active_slot"] = last_active_slot
            print(json.dumps(response, ensure_ascii=True), flush=True)
    finally:
        if session.job.get("kind", "").startswith("audio_"):
            audio_studio.cancel.set()
        while session.job["state"] == "running":
            time.sleep(0.2)
        if session.pedal is not None:
            session.pedal.close()
