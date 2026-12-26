"""POSIX subprocess regressions for the Python session and desktop examples."""

import errno
import os
import subprocess
import sys
import unittest
from contextlib import suppress
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

EXAMPLES = Path(__file__).resolve().parents[3] / "examples"
sys.path.insert(0, str(EXAMPLES))
import session_control


@unittest.skipUnless(os.name == "posix", "requires POSIX subprocesses")
class ExampleTests(unittest.TestCase):
    def test_missing_session_binary_closes_event_pipe(self):
        with TemporaryDirectory() as tmp:
            missing = str(Path(tmp) / "missing-client")
            read_fd, write_fd = os.pipe()
            try:
                with patch.object(session_control, "os", wraps=os) as session_os:
                    session_os.name = os.name
                    session_os.pipe.return_value = read_fd, write_fd
                    with self.assertRaises(FileNotFoundError) as error:
                        session_control.demo(missing, [])
                self.assertEqual(error.exception.filename, missing)
                for fd in (read_fd, write_fd):
                    with self.subTest(fd=fd):
                        with self.assertRaises(OSError) as error:
                            os.fstat(fd)
                        self.assertEqual(error.exception.errno, errno.EBADF)
            finally:
                for fd in (read_fd, write_fd):
                    with suppress(OSError):
                        os.close(fd)

    def test_desktop_exits_on_truncated_client_json(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            invite = root / "invite.json"
            invite.write_text('{"seat": 0}')
            child = root / "fake-client"
            child.write_text("#!/bin/sh\nprintf 'pose=['\n")
            child.chmod(0o700)
            env = dict(
                os.environ,
                SDL_VIDEODRIVER="dummy",
                SDL_AUDIODRIVER="dummy",
                OPENKART_DIRECT_CLIENT=str(child),
            )
            result = subprocess.run(
                [sys.executable, "-B", EXAMPLES / "direct_desktop.py", invite, "unused-pin"],
                env=env,
                capture_output=True,
                text=True,
                timeout=10,
            )
            self.assertNotEqual(result.returncode, 0, result.stderr)
            self.assertIn("Client output error", result.stderr)


if __name__ == "__main__":
    unittest.main()
