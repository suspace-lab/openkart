"""Run the actual skills installer in a terminal with isolated user and project roots."""
import os
from pathlib import Path
import pty
import select
import subprocess
import sys
import time

exe = sys.argv[1]
root = Path.cwd()
home = root / "profile"
env = dict(PATH=os.environ["PATH"], HOME=str(home), USERPROFILE=str(home))
stub = subprocess.check_output([exe, "skills", "get", "--stub"], env=env)


def run(answer, *args, status=0, ci=False):
    master, slave = pty.openpty()
    try:
        process = subprocess.Popen(
            [exe, "skills", "install", *args],
            stdin=slave, stdout=slave, stderr=slave,
            env=dict(env, CI="1") if ci else env,
        )
        data, sent = b"", False
        deadline = time.monotonic() + 15
        try:
            while True:
                assert time.monotonic() < deadline, data
                if select.select([master], [], [], 0.05)[0]:
                    data += os.read(master, 4096)
                    if not sent and b"to cancel: " in data:
                        assert answer is not None, data
                        os.write(master, answer.encode() + b"\n")
                        sent = True
                elif process.poll() is not None:
                    break
        finally:
            if process.poll() is None:
                process.kill()
            process.wait()
        assert process.returncode == status, data
        assert sent == (answer is not None), data
        return data
    finally:
        os.close(master)
        os.close(slave)


menu = run("")
for name in [b"Codex", b"Claude Code", b"Pi", b"DeepSeek Harness", b"WorkBuddy"]:
    assert name in menu
for invalid in ["1,0", "2,6", "3,", "bad"]:
    run(invalid, status=1)
assert not home.exists()
output = run("2, 5,2")
assert output.count(b"Installed ") == 2 and b"Upload and enable" in output
assert {p.name for p in home.iterdir()} == {".claude", ".workbuddy"}
claude = home / ".claude/skills/openkart/SKILL.md"
assert claude.read_bytes() == stub
claude.write_bytes(b"mine")
assert b"skills get --stub" in run("2,3,4", status=1)
assert claude.read_bytes() == b"mine"
assert not (home / ".agents").exists()
assert b"Shared directory only" in run(None, ci=True)
for parent in [".agents", ".pi/agent", ".dsh", ".workbuddy"]:
    assert (home / parent / "skills/openkart/SKILL.md").read_bytes() == stub
assert b"Unchanged" in run(None, "--harness", "pi")
run(None, "legacy")
run("2,3", "--project")
for folder in ["legacy", ".claude/skills", ".pi/skills"]:
    assert (root / folder / "openkart/SKILL.md").read_bytes() == stub

(root / ".git").mkdir()
nested = root / "nested"
nested.mkdir()
os.chdir(nested)
output = run("1", "--project")
shared = next(line for line in output.splitlines() if b"1. Codex" in line)
assert b"DeepSeek reads only the repository root" in shared
assert (nested / ".agents/skills/openkart/SKILL.md").read_bytes() == stub
assert not (root / ".agents").exists()
