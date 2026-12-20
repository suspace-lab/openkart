"""Unix process checks with separate terminal channels and a file-size limit."""
import json
import os
from pathlib import Path
import pty
import resource
import select
import signal
import subprocess
import sys

exe = sys.argv[1]
target = Path.cwd() / "player"
original = b'{"format":"openkart.profile/1"}'
target.write_bytes(original)
patch = b'{"schema":"openkart.profile-patch/1","set":{"kart":"test"},"unset":[]}'
argv = [exe, "api", "profile", "patch", "--profile", target, "--input", "-"]


def terminal(args, status):
    masters, slaves = zip(*(pty.openpty() for _ in range(3)))
    try:
        result = subprocess.run(
            args, stdin=slaves[0], stdout=slaves[1], stderr=slaves[2], timeout=10
        )
        assert result.returncode == status, result
        expected = masters[2 if status else 1]
        assert select.select(masters, [], [], 0)[0] == [expected]
        data = os.read(expected, 4096)
        assert b"\x1b" not in data and data.endswith(b"\n")
        return json.loads(data)
    finally:
        for fd in masters + slaves:
            os.close(fd)


compile_args = [exe, "api", "tune", "compile", "--client", ".", "--region", "en", "--input", "-"]
assert terminal(compile_args, 3)["code"] == "interaction_required"
assert terminal([exe, "api", "catalog", "pack", "--client", ".", "--region", "en"], 4)["code"] == "invalid_pack"
assert not terminal([exe, "profile", "edit", "--json", "--profile", target, "--unset", "kart", "--dry-run"], 0)["committed"]
for data in [b"{}", b'{"schema":"a","schema":"b"}']:
    out = subprocess.run(compile_args, input=data, capture_output=True, timeout=10)
    assert out.returncode == 4 and not out.stdout and json.loads(out.stderr)["code"] == "invalid_document"
assert terminal(argv, 3)["code"] == "interaction_required"
assert terminal(argv[:-1], 2)["code"] == "usage"
assert terminal([exe, "api", "profile", "read", "--profile", target], 0)["profile"]["equipment"] == {}
for data in [b"", original + original, b" " * (1024 * 1024) + original]:
    out = subprocess.run(argv, input=data, capture_output=True, timeout=10)
    assert out.returncode == 4 and not out.stdout and json.loads(out.stderr)["code"] == "invalid_document"
with target.open("rb") as source:
    out = subprocess.run(argv, stdin=source, capture_output=True, timeout=10)
    assert out.returncode == 5 and not out.stdout and json.loads(out.stderr)["code"] == "unsafe_target"

# Fail while writing the staging file, after the lock has been obtained.
signal.signal(signal.SIGXFSZ, signal.SIG_IGN)
resource.setrlimit(resource.RLIMIT_FSIZE, (1, 1))
out = subprocess.run(argv, input=patch, capture_output=True, restore_signals=False, timeout=10)
assert out.returncode == 6 and not out.stdout and json.loads(out.stderr)["code"] == "io_error", out
assert target.read_bytes() == original and list(Path.cwd().iterdir()) == [target]
