import os
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


RUNNER = Path(__file__).resolve().with_name("macos-runner.py")


class RunnerTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.pending = self.root / "direct.json"

    def run_target(self, name, code, status=0):
        cwd = self.root / name
        cwd.mkdir(exist_ok=True)
        target = cwd / (name + "-abc")
        target.write_text(f"#!{sys.executable}\n" + code)
        target.chmod(0o700)
        return subprocess.run(
            [sys.executable, RUNNER, target, str(status)], cwd=cwd, timeout=10,
            env=dict(os.environ, OPENKART_PENDING_DIRECT=str(self.pending),
                     OPENKART_GHOST_DIR="ghost", CARGO_PKG_NAME=name),
        ).returncode

    def test_overlap_and_exit_status(self):
        # Both children must reach the barrier before either can finish.
        code = """
import os, sys, time
from pathlib import Path
name = Path.cwd().name
assert name == os.environ["CARGO_PKG_NAME"]
direct = name == "openkart_direct"
assert os.environ["OPENKART_GHOST_DIR"] == ("ghost-direct" if direct else "ghost")
Path("../" + name + ".ready").touch()
for _ in range(300):
    if len(list(Path("..").glob("*.ready"))) == 2:
        sys.exit(int(sys.argv[1]))
    time.sleep(0.01)
sys.exit(99)
"""
        for direct, host in [(0, 0), (7, 0), (0, 8)]:
            with self.subTest(direct=direct, host=host):
                for marker in self.root.glob("*.ready"):
                    marker.unlink()
                self.assertEqual(self.run_target("openkart_direct", code, direct), 0)
                self.assertTrue(self.pending.exists())
                self.assertEqual(self.run_target("openkart_race_host", code, host), host or direct)
                self.assertFalse(self.pending.exists())

    def test_other_targets_and_unpaired_host(self):
        for name in ("other", "openkart_race_host"):
            self.assertEqual(self.run_target(name, "raise SystemExit(4)"), 4)


if __name__ == "__main__":
    unittest.main()
