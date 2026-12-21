"""Run after cargo build --locked -p openkart-direct --bins (POSIX)."""
import json
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time

n = int(sys.argv[1])
root = Path(tempfile.mkdtemp(prefix=f"direct-{n}-"))
print(root, flush=True)
data = os.environ["OPENKART_TEST_P3563_DATA"]
assert os.environ["OPENKART_GHOST_DIR"]
track = "village_R01"
room = root / "room"
children = []


def spawn(name, role, *args):
    with (root / name).open("w") as log:
        child = subprocess.Popen([f"target/debug/direct-{role}", *args],
                                 stdout=log, stderr=subprocess.STDOUT)
    children.append(child)
    return child


def wait_line(name, prefix):
    for _ in range(500):
        for line in (root / name).read_text().splitlines():
            if line.startswith(prefix):
                return line
        time.sleep(.05)
    raise RuntimeError((root / name).read_text())


try:
    server = spawn("server", "server", "127.0.0.1:0", str(n), track, data, room)
    line = wait_line("server", "listen=")
    addr, pin = [x.split("=")[1] for x in line.split()]

    def client(i, name=None, file=None, cert=pin, course=track):
        return spawn(name or str(i), "client", addr, course, data,
                     file or room / f"{i}.json", cert)

    initial = json.loads((room / "1.json").read_text())
    def reject(name, **changes):
        file = root / f"{name}.json"
        file.write_text(json.dumps(dict(initial, **changes)))
        assert client(1, name, file).wait(15) != 0

    if n == 2:
        reject("wrong", token=[0]*32)
        reject("cross", seat=2)
        reject("old", race=initial["race"] ^ 1)
        assert client(1, "pin", cert="0"*64).wait(15) != 0
        assert client(1, "track", course="village_R02").wait(15) != 0
        assert "manifest rejected" in (root / "server").read_text()
    clients = {i: client(i) for i in range(1, n+1)}
    wait_line("server", "start")
    reject("reuse")
    if n == 2:
        viewer = client("watch")
        wait_line("watch", "baseline=")
        viewer.kill()
        viewer.wait()
        clients["watch-again"] = client("watch", "watch-again")
        wait_line("watch-again", "baseline=")
    time.sleep(7)
    clients[1].kill()
    clients[1].wait()
    (root / "1").rename(root / "killed")
    before = json.loads((room / "1.json").read_text())
    clients[1] = client(1)
    wait_line("1", "baseline=")
    assert before["token"] != json.loads((room / "1.json").read_text())["token"]
    reject("reconnect-reuse", **before)
    if n == 8 and "--dnf" in sys.argv:
        slow = clients.pop(8)
        slow.send_signal(signal.SIGSTOP)
        time.sleep(6)
        slow.kill()
        slow.wait()
        assert client(8, "expired").wait(15) != 0
    assert server.wait(210) == 0
    result = wait_line("server", "result=")
    assert json.loads(result[7:])["dnf"] == ([8] if 8 not in clients and n == 8 else [])
    for i, child in clients.items():
        assert child.wait(10) == 0
        assert (root / str(i)).read_text().splitlines().count(result) == 1
    if n == 2:
        watched = (root / "watch-again").read_text().splitlines()
        assert any(line.startswith("snapshot=") for line in watched)
        assert any(line.startswith("gate=") for line in watched)

    journal = room / "results.wal"
    pending = root / "pending.wal"
    pending.write_bytes(journal.read_bytes().splitlines(keepends=True)[0])
    for path in (journal, pending):
        recovered = subprocess.check_output(
            ["target/debug/direct-server", "--recover", path], text=True)
        assert recovered.strip() == f"race={initial['race']} {result}"
    assert pending.read_bytes() == journal.read_bytes()
    print("PASS", root)
finally:
    for child in children:
        if child.poll() is None:
            child.kill()
        child.wait()
