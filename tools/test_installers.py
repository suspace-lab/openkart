"""Exercise the native installer against loopback GitHub responses."""

import os
import subprocess
import tempfile
import threading
import unittest
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path


WINDOWS = os.name == "nt"
ROOT = Path(__file__).resolve().parents[1]
API = "/repos/suspace-lab/openkart/releases/latest"
RELEASES = "/suspace-lab/openkart/releases"
LATEST = RELEASES + "/latest"


class GitHub(BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.requests.append(self.path)
        status, location, body = self.server.routes.get(self.path, (404, None, b""))
        self.send_response(status)
        if location:
            self.send_header("Location", location)
        if self.path == API:
            self.send_header("Content-Type", "application/json")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *args):
        pass


class InstallerTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.server = ThreadingHTTPServer(("127.0.0.1", 0), GitHub)
        cls.addClassCleanup(cls.server.server_close)
        threading.Thread(target=cls.server.serve_forever, daemon=True).start()
        cls.addClassCleanup(cls.server.shutdown)
        cls.host = f"http://127.0.0.1:{cls.server.server_port}"

    def check_install(self, api=403, page=302, location=RELEASES + "/tag/v1.2",
                      error=None, pinned=""):
        self.server.requests = []
        self.server.routes = {
            API: (api, None, b'{\n  "tag_name": "v2.0"\n}'),
            LATEST: (page, self.host + location if location else None, b""),
        }
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            target = root / ("openkart.exe" if WINDOWS else "openkart")
            target.write_bytes(b"original")
            script = root / ("install.ps1" if WINDOWS else "install.sh")
            source = (ROOT / script.name).read_text(encoding="utf-8")
            for domain in ("https://api.github.com", "https://github.com"):
                source = source.replace(domain, self.host)
            script.write_text(source, encoding="utf-8")
            command = ["sh"]
            if WINDOWS:
                command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]
            env = dict(os.environ, OPENKART_VERSION=pinned, OPENKART_INSTALL_DIR=directory,
                       NO_PROXY="127.0.0.1", no_proxy="127.0.0.1")
            result = subprocess.run(command + [str(script)], env=env, capture_output=True, timeout=40)
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(target.read_bytes(), b"original")
            expected = [] if pinned else [API]
            if not pinned and api != 200:
                expected.append(LATEST)
            stderr = b" ".join(result.stderr.split())
            if error:
                self.assertIn(error.encode(), stderr)
            else:
                # Stop at a missing manifest. Never install or change the Windows PATH.
                tag = pinned or ("v2.0" if api == 200 else "v1.2")
                expected.append(f"{RELEASES}/download/{tag}/SHA256SUMS.txt")
                self.assertIn(b"could not download", stderr)
            self.assertEqual(self.server.requests, expected, result.stderr)

    def test_api_and_pinned_version(self):
        self.check_install(api=200)
        self.check_install(pinned="v3.0-beta.1")

    def test_rate_limit(self):
        self.check_install(api=403)
        self.check_install(api=429, page=307)

    def test_no_stable_release(self):
        self.check_install(api=404, location=RELEASES, error="no stable")
        self.check_install(page=200, location=None, error="HTTP 200")

    def test_fail_closed(self):
        self.check_install(page=500, location=None, error="OPENKART_VERSION")
        self.check_install(location="/another/repo/releases/tag/v1", error="unexpected")
        self.check_install(location=RELEASES + "/tag/v1/extra", error="invalid release tag")
        self.check_install(location=RELEASES + "/tag/v1?query", error="invalid release tag")
        self.check_install(pinned="..", error="invalid release tag")


if __name__ == "__main__":
    unittest.main()
