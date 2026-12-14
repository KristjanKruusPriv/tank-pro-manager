"""Local six-track separation and mixing for the desktop app."""

import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time
import uuid
import wave
from contextlib import ExitStack
from pathlib import Path

STEM_NAMES = ("vocals", "drums", "bass", "guitar", "piano", "other")
STEM_MODEL = "htdemucs_6s"
STEM_PACKAGE = "https://github.com/openmirlab/demucs-infer/archive/refs/tags/v4.4.0.zip"
STEM_LAUNCHER = "from demucs_infer.separate import main; main()"


class StemCancelled(RuntimeError):
    pass


class StemStudio:
    def __init__(self, session):
        self.session = session
        self.engine = session.data_dir / "audio-engine"
        self.cancel = threading.Event()
        self.output = None
        self.title = None
        self.duration = 0.0
        self.gains = (1.0,) * len(STEM_NAMES)

    @property
    def python(self):
        return self.engine / ("Scripts/python.exe" if os.name == "nt" else "bin/python")

    def state(self):
        return {
            "ready": self.python.is_file() and (self.engine / "ready").is_file(),
            "title": self.title,
            "seconds": self.duration,
            "folder": str(self.output) if self.output is not None else None,
            "names": STEM_NAMES if self.output is not None else (),
        }

    def check_cancelled(self):
        if self.cancel.is_set():
            raise StemCancelled("Audio operation cancelled.")

    def process(self, args, label, *, env=None, timeout=1800):
        # The app's JSON protocol uses stdout. Keep child output separate.
        with tempfile.TemporaryFile() as log:
            options = {"creationflags": subprocess.CREATE_NO_WINDOW} if os.name == "nt" else {}
            process = subprocess.Popen(
                [str(part) for part in args], stdout=log, stderr=subprocess.STDOUT,
                stdin=subprocess.DEVNULL, env=env, **options,
            )
            try:
                limit = time.monotonic() + timeout
                while process.poll() is None:
                    self.check_cancelled()
                    if time.monotonic() >= limit:
                        raise RuntimeError(f"{label} took too long.")
                    self.cancel.wait(0.2)
                self.check_cancelled()
                if process.returncode:
                    log.seek(max(0, log.tell() - 4096))
                    output = log.read().decode("utf-8", "replace")
                    detail = next((line.strip() for line in reversed(output.splitlines()) if line.strip()), "")
                    raise RuntimeError(f"{label} failed. {detail[:200]}")
            finally:
                if process.poll() is None:
                    process.terminate()
                    try:
                        process.wait(timeout=5)
                    except subprocess.TimeoutExpired:
                        process.kill()
                        process.wait()

    def start(self, kind, work, message, total=1):
        self.session._not_busy()
        self.cancel.clear()
        self.session.job = {"state": "running", "kind": kind, "done": 0, "total": total, "message": message}

        def run():
            try:
                work()
                self.session.job.update(state="done", done=self.session.job["total"])
            except StemCancelled:
                self.session.job.update(state="cancelled", message="Audio operation cancelled.")
            except Exception as error:
                self.session.job.update(state="failed", error=str(error))

        threading.Thread(target=run, daemon=True).start()

    def setup(self):
        def install():
            python = [sys.executable]
            if getattr(sys, "frozen", False):
                launcher = shutil.which("py" if os.name == "nt" else "python3.12")
                if launcher is None:
                    raise RuntimeError("Install Python 3.12 to set up audio separation.")
                python = [launcher, "-3.12"] if os.name == "nt" else [launcher]
            marker = self.engine / "ready"
            marker.unlink(missing_ok=True)
            self.engine.parent.mkdir(parents=True, exist_ok=True)
            self.process([*python, "-m", "venv", self.engine], "Creating the audio environment")
            self.session.job.update(done=1, message="Downloading the audio engine")
            self.process(
                [self.python, "-m", "pip", "--disable-pip-version-check", "install",
                 "torch==2.8.0", "--index-url", "https://download.pytorch.org/whl/cpu"],
                "Installing the audio engine",
            )
            self.session.job.update(done=2, message="Installing the six-track splitter")
            self.process([self.python, "-m", "pip", "--disable-pip-version-check", "install", STEM_PACKAGE],
                         "Installing the six-track splitter")
            self.process([self.python, "-c", STEM_LAUNCHER, "--help"], "Checking the installed splitter")
            marker.touch()

        self.start("audio_setup", install, "Preparing the audio engine", 3)

    def split(self, source, destination):
        source, destination = Path(source), Path(destination)
        if not self.state()["ready"]:
            raise RuntimeError("Set up the audio splitter first.")
        if not source.is_file() or not destination.is_dir():
            raise ValueError("Choose an existing song and output folder.")

        def separate():
            env = os.environ.copy()
            engine_cache = self.engine / "models"
            env["TORCH_HOME"] = str(engine_cache)
            installed = Path(r"D:\M-EFCS\ffmpeg.exe")
            if installed.is_file() and not shutil.which("ffmpeg"):
                env["PATH"] = str(installed.parent) + os.pathsep + env.get("PATH", "")
            with tempfile.TemporaryDirectory(prefix=".splitting-", dir=destination) as temp:
                work = Path(temp)
                self.session.job.update(done=1, message="Separating six tracks. The first run may download the model.")
                self.process(
                    [self.python, "-c", STEM_LAUNCHER, "-n", STEM_MODEL, "-d", "cpu",
                     "-o", work, source],
                    "Separating the song", env=env, timeout=3600,
                )
                separated = work / STEM_MODEL / source.stem
                if any(not (separated / f"{name}.wav").is_file() for name in STEM_NAMES):
                    raise RuntimeError("The audio engine did not produce all six tracks.")
                self.session.job.update(done=2, message="Checking the separated tracks")
                with ExitStack() as stack:
                    _, rate, _, frames = self.open_tracks(stack, separated)
                    duration = frames / rate
                self.check_cancelled()
                output = destination / f"{source.stem[:70]} - stems {uuid.uuid4().hex[:8]}"
                separated.rename(output)
                self.output, self.title, self.duration = output, source.name, duration

        self.start("audio_split", separate, "Reading the song", 3)

    def set_gains(self, gains):
        if len(gains) != len(STEM_NAMES):
            raise ValueError("Expected six audio levels.")
        self.gains = tuple(max(0.0, min(1.0, float(gain))) for gain in gains)

    @staticmethod
    def open_tracks(stack, folder):
        tracks = []
        for name in STEM_NAMES:
            path = folder / f"{name}.wav"
            if not path.is_file():
                raise ValueError(f"The folder is missing {name}.wav.")
            tracks.append(stack.enter_context(wave.open(str(path), "rb")))
        first = tracks[0]
        rate, channels, frames = first.getframerate(), first.getnchannels(), first.getnframes()
        if not frames or any(
            (track.getframerate(), track.getnchannels(), track.getsampwidth(), track.getnframes())
            != (rate, channels, 2, frames) for track in tracks
        ):
            raise RuntimeError("The six WAV tracks must use matching, nonempty 16-bit audio formats.")
        return tracks, rate, channels, frames

    def open_existing(self, folder):
        self.session._not_busy()
        source = Path(folder)
        with ExitStack() as stack:
            _, rate, _, frames = self.open_tracks(stack, source)
        self.output, self.title, self.duration = source, source.name, frames / rate

    def mix(self, destination=None, start=0.0):
        import numpy as np

        if self.output is None:
            raise RuntimeError("Separate a song first.")
        with ExitStack() as stack:
            tracks, rate, channels, frames = self.open_tracks(stack, self.output)
            position = min(frames, max(0, round(float(start) * rate)))
            for track in tracks:
                track.setpos(position)

            if destination is None:
                import sounddevice as sd
                stream = stack.enter_context(sd.OutputStream(samplerate=rate, channels=channels, dtype="float32"))
                writer = None
            else:
                writer = stack.enter_context(wave.open(str(destination), "wb"))
                writer.setparams((channels, 2, rate, frames, "NONE", "not compressed"))

            self.session.job.update(done=position, total=frames, seconds=position / rate)
            while position < frames:
                self.check_cancelled()
                count = min(4096, frames - position)
                combined = np.zeros(count * channels, dtype=np.float32)
                for track, gain in zip(tracks, self.gains):
                    samples = np.frombuffer(track.readframes(count), dtype="<i2")
                    if len(samples) != len(combined):
                        raise RuntimeError("A separated track ended early.")
                    if gain:
                        combined += samples * gain
                if writer is None:
                    stream.write(np.clip(combined / 32768.0, -1, 1).reshape(-1, channels))
                else:
                    writer.writeframesraw(np.clip(combined, -32768, 32767).astype("<i2").tobytes())
                position += count
                self.session.job.update(done=position, seconds=position / rate)

    def play(self, gains, start):
        self.session._not_busy()
        self.set_gains(gains)
        self.start("audio_play", lambda: self.mix(start=start), "Playing stem mix")

    def export(self, path, gains):
        self.session._not_busy()
        self.set_gains(gains)
        destination = Path(path)
        if self.output is None:
            raise RuntimeError("Separate a song first.")
        if destination.resolve() in {p.resolve() for p in self.output.glob("*.wav")}:
            raise ValueError("Choose a different name so the original tracks stay available.")

        def save_mix():
            with tempfile.NamedTemporaryFile(prefix=".mix-", suffix=".wav", dir=destination.parent, delete=False) as file:
                temporary = Path(file.name)
            try:
                self.mix(temporary)
                self.check_cancelled()
                os.replace(temporary, destination)
            finally:
                temporary.unlink(missing_ok=True)

        self.start("audio_export", save_mix, "Exporting the stem mix")

    def dispatch(self, op, args):
        if op == "audio_setup":
            return self.setup()
        if op == "audio_split":
            return self.split(args["song"], args["folder"])
        if op == "audio_open":
            return self.open_existing(args["folder"])
        if op == "audio_play":
            return self.play(args["gains"], args.get("start", 0))
        if op == "audio_export":
            return self.export(args["path"], args["gains"])
        if op == "audio_mix":
            if self.session.job.get("kind") == "audio_play" and self.session.job.get("state") == "running":
                self.set_gains(args["gains"])
            return None
        if op == "audio_stop":
            if self.session.job.get("kind", "").startswith("audio_"):
                self.cancel.set()
            return None
        raise ValueError("Unknown audio action.")
