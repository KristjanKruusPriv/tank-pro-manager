"""Local web UI: a JSON API on 127.0.0.1 plus one static page."""
import argparse
import json
import socket
import threading
import time
import urllib.parse
import webbrowser
from dataclasses import asdict
from http import HTTPStatus
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

from . import guard, jobs, preset
from .device import DeviceError, TankPro
from .nam import to_blob

SUPPORTED_FIRMWARE = 38
WEB = Path(__file__).parent / 'web'
MAX_UPLOAD = 4 * 1024 * 1024
MAX_DI_UPLOAD = 200 * 1024 * 1024


class ApiError(Exception):
    def __init__(self, status: int, message: str):
        super().__init__(message)
        self.status = status


def default_pedal(log):
    from .transport import MidiTransport
    return TankPro(MidiTransport(), log=log)


class Session:
    """Everything the page works on. One device connection; device access is serialized."""

    def __init__(self, data_dir: Path, pedal_factory=default_pedal, app_running=guard.official_app_running,
                 reamper_factory=None):
        self.data_dir = Path(data_dir)
        self.pedal_factory = pedal_factory
        self.app_running = app_running
        self.reamper_factory = reamper_factory
        info = self.data_dir / 'di.json'
        self.di_info = json.loads(info.read_text()) if info.exists() and (self.data_dir / 'di.wav').exists() else None
        self.lock = threading.RLock()
        self.pedal = None
        self.device = None
        self.version_ack = False
        self.amp_names: list[str] = []
        self.preset_names: list[str] = []
        self.files: dict[str, jobs.NamFile] = {}
        self.job = {'state': 'idle'}
        self.log_file = None

    # --- helpers ---------------------------------------------------------------------------------

    def _log(self, direction: str, data: bytes) -> None:
        if self.log_file is None:
            folder = self.data_dir / 'logs'
            folder.mkdir(parents=True, exist_ok=True)
            self.log_file = open(folder / f'{time.strftime("%Y%m%d-%H%M%S")}.log', 'a', buffering=1)
        self.log_file.write(f'{time.strftime("%H:%M:%S")} {direction:3} {data.hex(" ")}\n')

    def _not_busy(self) -> None:
        if self.job['state'] == 'running':
            raise ApiError(HTTPStatus.CONFLICT, 'A batch is still running.')

    def _require_pedal(self) -> TankPro:
        if self.pedal is None:
            raise ApiError(HTTPStatus.CONFLICT, 'Connect to the pedal first.')
        return self.pedal

    def _require_writable(self) -> TankPro:
        pedal = self._require_pedal()
        self._not_busy()
        if self.app_running():
            raise ApiError(HTTPStatus.CONFLICT, 'Close M-EFCS first: two programs must not write to the pedal at once.')
        if self.device['firmware'] != SUPPORTED_FIRMWARE and not self.version_ack:
            raise ApiError(HTTPStatus.CONFLICT, f'Firmware {self.device["firmware"]} is untested. '
                                                'Confirm the warning before writing.')
        return pedal

    def _refresh_names(self) -> None:
        self.amp_names = self.pedal.read_amp_names()
        self.preset_names = self.pedal.read_preset_names()

    def _file(self, file_id: str) -> jobs.NamFile:
        if file_id not in self.files:
            raise ApiError(HTTPStatus.NOT_FOUND, 'No such file.')
        return self.files[file_id]

    def _plan(self, body: dict) -> jobs.Plan:
        if not self.amp_names:
            raise ApiError(HTTPStatus.CONFLICT, 'Connect to the pedal first.')
        try:
            template = body.get('template')
            return jobs.make_plan(list(self.files.values()), int(body['amp_start']), self.amp_names,
                                  template=int(template) if template else None,
                                  preset_start=int(body['preset_start']) if template else None,
                                  preset_names=self.preset_names)
        except (KeyError, TypeError, ValueError) as e:
            raise ApiError(HTTPStatus.BAD_REQUEST, str(e)) from e

    # --- API -------------------------------------------------------------------------------------

    def state(self) -> dict:
        return {
            'connected': self.pedal is not None,
            'device': self.device,
            'firmware_ok': bool(self.device) and (self.device['firmware'] == SUPPORTED_FIRMWARE or self.version_ack),
            'official_app_running': self.app_running(),
            'amp_names': self.amp_names,
            'presets': [{'slot': n, 'label': preset.label(n), 'name': name}
                        for n, name in enumerate(self.preset_names, 1)],
            'files': [file_summary(f) for f in self.files.values()],
            'job': self.job,
            'levels': {'di': self.di_info},
        }

    def connect(self) -> dict:
        self._not_busy()
        with self.lock:
            if self.pedal is None:
                try:
                    pedal = self.pedal_factory(self._log)
                except OSError as e:
                    raise ApiError(HTTPStatus.SERVICE_UNAVAILABLE, f'Cannot open the pedal: {e}') from e
                try:
                    name, firmware = pedal.identify()
                    self.pedal, self.device = pedal, {'name': name, 'firmware': firmware}
                    self._refresh_names()
                except DeviceError as e:
                    pedal.close()
                    self.pedal = self.device = None
                    raise ApiError(HTTPStatus.SERVICE_UNAVAILABLE, f'The pedal did not answer: {e}') from e
            return self.state()

    def disconnect(self) -> dict:
        self._not_busy()
        with self.lock:
            if self.pedal is not None:
                self.pedal.close()
            self.pedal = self.device = None
            self.amp_names, self.preset_names = [], []
            return self.state()

    def ack_firmware(self) -> dict:
        self.version_ack = True
        return self.state()

    def add_file(self, filename: str, content: bytes) -> dict:
        f = jobs.prepare_nam(filename, content)
        self.files[f.id] = f
        return file_summary(f)

    def rename_file(self, file_id: str, name: str) -> dict:
        f = self._file(file_id)
        f.name = name[:13]
        return file_summary(f)

    def remove_file(self, file_id: str) -> None:
        self._file(file_id)
        del self.files[file_id]

    def clear_files(self) -> None:
        self.files.clear()

    def audition(self, file_id: str) -> dict:
        f = self._file(file_id)
        if f.error:
            raise ApiError(HTTPStatus.BAD_REQUEST, f.error)
        self._not_busy()
        with self.lock:
            pedal = self._require_writable()
            try:
                pedal.audition(to_blob(f.data, f.name))
            except DeviceError as e:
                raise ApiError(HTTPStatus.BAD_GATEWAY, str(e)) from e
        return {'auditioning': f.name.strip()}

    def plan(self, body: dict) -> dict:
        try:
            return plan_summary(self._plan(body))
        except jobs.PlanError as e:
            raise ApiError(HTTPStatus.BAD_REQUEST, str(e)) from e

    def run(self, body: dict) -> dict:
        if body.get('confirm') is not True:
            raise ApiError(HTTPStatus.BAD_REQUEST, 'Writing needs an explicit confirmation.')
        self._not_busy()
        with self.lock:
            pedal = self._require_writable()
            try:
                plan = self._plan(body)
            except jobs.PlanError as e:
                raise ApiError(HTTPStatus.BAD_REQUEST, str(e)) from e
            self.job = {'state': 'running', 'kind': 'batch', 'done': 0,
                        'total': len(plan.amps) + len(plan.presets), 'message': 'starting'}
        threading.Thread(target=self._run_job, args=(pedal, plan), daemon=True).start()
        return self.job

    def _run_job(self, pedal, plan) -> None:
        def progress(done, total, message):
            self.job.update(done=done, total=total, message=message)
        with self.lock:
            try:
                result = jobs.run(pedal, plan, self.data_dir / 'backups', progress)
                self.job = {'state': 'done', 'kind': 'batch', 'done': self.job['total'], 'total': self.job['total'],
                            'backup': result.backup.name, 'mismatches': result.mismatches}
            except jobs.JobError as e:
                self.job = {'state': 'failed', 'kind': 'batch', 'error': str(e), 'completed': e.completed,
                            'backup': e.backup.name if e.backup else None}
            try:
                self._refresh_names()
            except DeviceError:
                pass

    def set_di(self, filename: str, content: bytes) -> dict:
        from .audio import RATE, AudioError, busiest, load_wav
        self.data_dir.mkdir(parents=True, exist_ok=True)
        incoming = self.data_dir / 'di-upload.tmp'
        incoming.write_bytes(content)
        try:
            samples = load_wav(incoming)
            busiest(samples)
        except AudioError as e:
            incoming.unlink(missing_ok=True)
            raise ApiError(HTTPStatus.BAD_REQUEST, str(e)) from e
        incoming.replace(self.data_dir / 'di.wav')
        self.di_info = {'name': filename, 'seconds': round(len(samples) / RATE, 1)}
        (self.data_dir / 'di.json').write_text(json.dumps(self.di_info))
        return self.di_info

    def run_levels(self, body: dict) -> dict:
        if body.get('confirm') is not True:
            raise ApiError(HTTPStatus.BAD_REQUEST, 'Writing needs an explicit confirmation.')
        if not self.di_info:
            raise ApiError(HTTPStatus.CONFLICT, 'Choose a DI file first.')
        try:
            first, last = int(body['first']), int(body['last'])
        except (KeyError, TypeError, ValueError) as e:
            raise ApiError(HTTPStatus.BAD_REQUEST, 'first and last preset are required') from e
        self._not_busy()
        with self.lock:
            pedal = self._require_writable()
            self.job = {'state': 'running', 'kind': 'levels', 'done': 0, 'total': 2 * (last - first + 1),
                        'message': 'starting', 'started': time.time()}
        threading.Thread(target=self._run_levels, args=(pedal, first, last), daemon=True).start()
        return self.job

    def _run_levels(self, pedal, first: int, last: int) -> None:
        from .audio import AudioError, Reamper, busiest, load_wav
        from .levels import LevelError, run_level_match

        def progress(done, total, message):
            self.job.update(done=done, total=total, message=message)
        with self.lock:
            reamper = None
            try:
                clip = busiest(load_wav(self.data_dir / 'di.wav'))
                reamper = (self.reamper_factory or Reamper)()
                result = run_level_match(pedal, reamper, clip, first, last, self.data_dir / 'backups', progress)
                self.job = {'state': 'done', 'kind': 'levels', 'done': self.job['total'], 'total': self.job['total'],
                            'target': result.target, 'backup': result.backup.name,
                            'rows': [dict(asdict(r), label=preset.label(r.slot)) for r in result.rows]}
            except LevelError as e:
                self.job = {'state': 'failed', 'kind': 'levels', 'error': str(e),
                            'completed': [f'preset {preset.label(s)}' for s in e.changed],
                            'backup': e.backup.name if e.backup else None}
            except (AudioError, DeviceError) as e:
                self.job = {'state': 'failed', 'kind': 'levels', 'error': str(e), 'completed': [], 'backup': None}
            except Exception as e:  # never leave the job "running": that would block every other action
                self.job = {'state': 'failed', 'kind': 'levels', 'error': f'unexpected error: {e!r}',
                            'completed': [], 'backup': None}
            finally:
                if reamper is not None:
                    reamper.close()
            try:
                self._refresh_names()
            except DeviceError:
                pass

    def backups(self) -> list[dict]:
        root = self.data_dir / 'backups'
        out = []
        for folder in sorted(root.glob('*/manifest.json'), reverse=True) if root.exists() else []:
            m = json.loads(folder.read_text())
            out.append({'name': folder.parent.name, 'created': m['created'],
                        'amps': m['amps'], 'presets': m['presets']})
        return out

    def restore(self, body: dict) -> dict:
        name = str(body.get('backup', ''))
        folder = self.data_dir / 'backups' / name
        if not name or '/' in name or '\\' in name or '..' in name or not (folder / 'manifest.json').exists():
            raise ApiError(HTTPStatus.NOT_FOUND, 'No such backup.')
        self._not_busy()
        with self.lock:
            pedal = self._require_writable()
            try:
                notes = jobs.restore(pedal, folder)
                self._refresh_names()
            except DeviceError as e:
                raise ApiError(HTTPStatus.BAD_GATEWAY, str(e)) from e
        return {'notes': notes}


def file_summary(f: jobs.NamFile) -> dict:
    return {'id': f.id, 'filename': f.filename, 'name': f.name, 'error': f.error}


def plan_summary(plan: jobs.Plan) -> dict:
    return {
        'amps': [{'slot': a.slot, 'name': a.name.strip(), 'previous': a.previous,
                  'previous_is_user': a.previous_is_user, 'file': a.file.filename} for a in plan.amps],
        'presets': [dict(asdict(p), label=preset.label(p.slot)) for p in plan.presets],
        'template': plan.template,
        'skipped': [{'file': f, 'reason': r} for f, r in plan.skipped],
    }


def make_handler(session: Session, allowed_hosts: set[str]):
    class Handler(BaseHTTPRequestHandler):
        def log_message(self, fmt, *args):
            pass

        def _send(self, status: int, body: bytes, content_type: str) -> None:
            self.send_response(status)
            self.send_header('Content-Type', content_type)
            self.send_header('Content-Length', str(len(body)))
            self.send_header('Cache-Control', 'no-store')
            self.send_header('X-Content-Type-Options', 'nosniff')
            self.end_headers()
            self.wfile.write(body)

        def _json(self, status: int, payload) -> None:
            self._send(status, json.dumps(payload).encode(), 'application/json')

        def _guard(self, mutating: bool) -> None:
            if self.headers.get('Host', '') not in allowed_hosts:
                raise ApiError(HTTPStatus.FORBIDDEN, 'Unexpected Host header.')
            if mutating and self.headers.get('X-TankPro') != '1':
                raise ApiError(HTTPStatus.FORBIDDEN, 'Missing X-TankPro header.')

        def _body(self, limit: int = MAX_UPLOAD) -> bytes:
            length = int(self.headers.get('Content-Length') or 0)
            if length > limit:
                raise ApiError(HTTPStatus.REQUEST_ENTITY_TOO_LARGE, 'File too large.')
            return self.rfile.read(length)

        def _dispatch(self, method: str) -> None:
            path = urllib.parse.urlparse(self.path).path
            try:
                self._guard(method != 'GET')
                if method == 'GET' and path == '/':
                    return self._send(200, (WEB / 'index.html').read_bytes(), 'text/html; charset=utf-8')
                if method == 'GET' and path == '/api/state':
                    return self._json(200, session.state())
                if method == 'GET' and path == '/api/backups':
                    return self._json(200, session.backups())
                if method == 'POST' and path == '/api/files':
                    name = urllib.parse.unquote(self.headers.get('X-Filename', 'upload.nam'))
                    return self._json(200, session.add_file(Path(name).name, self._body()))
                if method == 'POST' and path == '/api/levels/di':
                    name = urllib.parse.unquote(self.headers.get('X-Filename', 'di.wav'))
                    return self._json(200, session.set_di(Path(name).name, self._body(MAX_DI_UPLOAD)))
                body = json.loads(self._body() or b'{}') if method == 'POST' else {}
                routes = {
                    ('POST', '/api/connect'): lambda: session.connect(),
                    ('POST', '/api/disconnect'): lambda: session.disconnect(),
                    ('POST', '/api/ack-firmware'): lambda: session.ack_firmware(),
                    ('POST', '/api/files/clear'): lambda: session.clear_files(),
                    ('POST', '/api/plan'): lambda: session.plan(body),
                    ('POST', '/api/run'): lambda: session.run(body),
                    ('POST', '/api/restore'): lambda: session.restore(body),
                    ('POST', '/api/levels/run'): lambda: session.run_levels(body),
                }
                if (method, path) in routes:
                    return self._json(200, routes[(method, path)]())
                parts = path.strip('/').split('/')
                if len(parts) == 3 and parts[:2] == ['api', 'files'] and method == 'DELETE':
                    session.remove_file(parts[2])
                    return self._json(200, {})
                if len(parts) == 4 and parts[:2] == ['api', 'files'] and method == 'POST':
                    if parts[3] == 'name':
                        return self._json(200, session.rename_file(parts[2], str(body.get('name', ''))))
                    if parts[3] == 'audition':
                        return self._json(200, session.audition(parts[2]))
                raise ApiError(HTTPStatus.NOT_FOUND, 'Not found.')
            except ApiError as e:
                self._json(e.status, {'error': str(e)})
            except json.JSONDecodeError:
                self._json(HTTPStatus.BAD_REQUEST, {'error': 'Request body is not JSON.'})

        def do_GET(self):
            self._dispatch('GET')

        def do_POST(self):
            self._dispatch('POST')

        def do_DELETE(self):
            self._dispatch('DELETE')

    return Handler


def serve(session: Session, port: int) -> ThreadingHTTPServer:
    server = ThreadingHTTPServer(('127.0.0.1', port), None)
    actual = server.server_address[1]
    server.RequestHandlerClass = make_handler(session, {f'127.0.0.1:{actual}', f'localhost:{actual}'})
    return server


def already_running(port: int) -> bool:
    """True when something already listens on this local port."""
    try:
        with socket.create_connection(('127.0.0.1', port), timeout=0.5):
            return True
    except OSError:
        return False


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(description='Bulk NAM and preset loader for the M-Vave Tank Pro')
    parser.add_argument('--port', type=int, default=8765)
    parser.add_argument('--data', type=Path, default=Path.home() / 'Documents' / 'TankProTool',
                        help='folder for backups and logs')
    parser.add_argument('--no-browser', action='store_true')
    args = parser.parse_args(argv)
    if args.port and already_running(args.port):
        # Windows lets a second server bind the same port, and two copies must not share the pedal.
        print(f'Tank Pro tool is already running on port {args.port}; opening it.')
        if not args.no_browser:
            webbrowser.open(f'http://127.0.0.1:{args.port}/')
        return
    server = serve(Session(args.data), args.port)
    url = f'http://127.0.0.1:{server.server_address[1]}/'
    print(f'Tank Pro tool running at {url}  (backups and logs in {args.data}); Ctrl+C to stop')
    if not args.no_browser:
        webbrowser.open(url)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass


if __name__ == '__main__':
    main()
