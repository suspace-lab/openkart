"""QUIC process test for content rooms. Run from the repository root (POSIX)."""

import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import time

bins = Path(os.getenv("CARGO_TARGET_DIR", "target")) / (
    "release" if "--release" in sys.argv else "debug"
)
host = bins / "direct-server"
client = bins / "direct-client"


def flags(path):
    return ["--content", path, "--kart", "box", "--character", "pilot"]


def fixture(root):
    loose, packed = root / "loose", root / "release"
    script = Path("docs/content-v1/example.md").read_text().split("<<'PY'\n")[1].split("\nPY\n")[0]
    subprocess.run([sys.executable, "-c", script, loose], check=True, stdout=subprocess.DEVNULL)
    subprocess.run([sys.executable, "tools/content-test-leaves.py", loose], check=True)
    subprocess.run([bins / "openkart-content-tools", "pack", loose, "--output", packed],
                   check=True, stdout=subprocess.DEVNULL)
    missing = shutil.copytree(loose, root / "missing")
    shutil.rmtree(missing / "deps/example.vehicle")
    moved = shutil.copytree(loose, root / "moved")
    route = moved / "tracks/ring/route.json"
    data = json.loads(route.read_text())
    data["spawns"][0][0] -= 1
    route.write_text(json.dumps(data))
    wrong_pin = shutil.copytree(loose, root / "wrong-pin")
    physics = wrong_pin / "deps/example.vehicle/karts/box/physics.json"
    physics.write_text(physics.read_text().replace("6000", "6001"))
    return loose, packed, missing, moved, wrong_pin


def check_record(room, count, result, loose, packed, moved):
    replay = room / "race.okr"
    raw = replay.read_bytes()
    record = json.loads(raw.split(b"\n", 1)[1])
    assert record["agreement"]["track"] == "example.ring/ring"
    assert record["agreement"]["rules"]["kart"] == "example.vehicle/box"
    assert b"example.rider" not in raw and bytes(room.parent) not in raw
    expected = f"race={record['race']} {result}"
    for source in (loose, packed):
        output = subprocess.check_output([host, "--verify", replay, *flags(source)], text=True)
        assert output.strip() == expected
    wal = subprocess.check_output([host, "--recover", room / "results.wal"], text=True)
    assert wal.strip() == expected
    masks = [set() for _ in range(count)]
    for row in record["steps"]:
        assert len(row["inputs"]) == count
        for slot, command in enumerate(row["inputs"]):
            if "Received" in command:
                masks[slot].add(command["Received"][1][0])
    assert all(1 in held for held in masks) and 5 in masks[0]
    legacy = subprocess.run([host, "--verify", replay, loose], capture_output=True)
    assert legacy.returncode and b"requires --content" in legacy.stderr
    for source, error in [(moved, "incompatible checkpoints"), (packed, "rules digest")]:
        path = replay
        if source == packed:
            record["agreement"]["rules_digest"][0] ^= 1
            body = json.dumps(record, separators=(",", ":")).encode()
            path = room / "invalid.okr"
            path.write_bytes(hashlib.sha256(body).hexdigest().encode() + b"\n" + body)
        failed = subprocess.run([host, "--verify", path, *flags(source)], capture_output=True)
        assert failed.returncode and error in failed.stderr.decode(), failed.stderr


def logged_processes(root, children):
    def spawn(name, *args):
        with (root / name).open("w") as log:
            child = subprocess.Popen(args, stdin=subprocess.PIPE, stdout=log, stderr=subprocess.STDOUT)
        children[name] = child
        return child

    def wait(name, prefix, min_step=0, occurrence=1, timeout=20):
        for _ in range(timeout * 20):
            lines = (root / name).read_text().splitlines()
            matches = [line for line in lines if line.startswith(prefix) and (
                not min_step or int(line.split()[0].split("=")[1]) >= min_step)]
            if len(matches) >= occurrence:
                return matches[occurrence - 1]
            if children[name].poll() is not None:
                break
            time.sleep(0.05)
        raise RuntimeError(f"{name} did not report {prefix}\n" + "\n".join(lines[-12:]))

    return spawn, wait


def run(root, count, children):
    loose, packed, missing, moved, wrong_pin = fixture(root)
    room = root / "room"
    if count == 2:
        short = shutil.copytree(loose, root / "one-slot")
        route = short / "tracks/ring/route.json"
        data = json.loads(route.read_text())
        data["spawns"] = data["spawns"][:1]
        route.write_text(json.dumps(data))
        missing_data = root / "item-rules.json"
        missing_data.write_text(json.dumps({"items": {"seed": 1}}))
        for selectors, seats, error in [
            (flags(short), "2", b"Missing grid slot"),
            (flags(loose), "9", b"driving seats"),
            (flags(loose)[:-2], "2", b"--character"),
            (["--rules", missing_data, *flags(loose)], "2", b"Missing"),
        ]:
            failed = subprocess.run([host, *selectors, "127.0.0.1:0", seats, "ring", room],
                                    capture_output=True, timeout=5)
            assert failed.returncode and error in failed.stderr, failed.stderr
            assert not room.exists()

    spawn, wait = logged_processes(root, children)

    options = []
    if count == 2:
        rules = root / "rules.json"
        rules.write_text(json.dumps({"teams": [1, 2], "contact": True}))
        options = ["--rules", rules]
    server = spawn("server", host, *options, *flags(loose), "127.0.0.1:0", str(count), "ring", room)
    addr, pin = [v.split("=")[1] for v in wait("server", "listen=").split()]

    def join(name, seat, source, *extra):
        return spawn(name, client, *options, *extra, *flags(source), addr, "ring", room / f"{seat}.json", pin)

    for name, seat, source, reason in [
        ("absent", 1, root / "no-pack", "not_found"),
        ("leaf", 1, missing, "deps/example.vehicle"),
        ("dependency", 1, wrong_pin, "dependency_mismatch"),
        ("slot", 1, moved, "incompatible checkpoints"),
        ("viewer", "watch", moved, "incompatible checkpoints"),
    ]:
        invite = room / f"{seat}.json"
        before = invite.read_bytes()
        assert join(name, seat, source).wait(10) != 0
        assert reason in (root / name).read_text(), (root / name).read_text()
        assert invite.read_bytes() == before

    # Exercise actual press and release transitions during countdown, then
    # rejoin from another storage format with the automatic driver.
    first = join("manual", 1, packed, "--drive")
    live = [str(i) for i in range(2, count + 1)]
    if count == 2:
        parked = join("parked", 2, loose, "--drive")
    else:
        for i in live:
            join(i, i, loose if int(i) % 2 == 0 else packed)
    wait("manual", "baseline=")
    for mask in ((5, 1, 0) if count == 2 else (5, 1)):
        first.stdin.write(f"{mask}\n".encode())
        first.stdin.flush()
        wait("manual", f"key={mask}")
        time.sleep(0.25)
    join("watch", "watch", packed)
    wait("watch", "baseline=")
    invite = room / "1.json"
    before = invite.read_bytes()
    if count == 2:
        # A second launch prepares with the current ticket but fails to load.
        # The original driver keeps sending real inputs until late in the window.
        start = int(wait("watch", "snapshot=", 216).split()[0].split("=")[1])
        for offset in (0, 600):
            wait("watch", "snapshot=", start + offset)
            name = f"preparing-{offset}"
            assert join(name, 1, missing).wait(10) != 0
            output = (root / name).read_text()
            assert "Reconnect preparation acknowledged" in output
            assert "deps/example.vehicle" in output and before == invite.read_bytes()
        wait("watch", "snapshot=", start + 625)
    else:
        time.sleep(2.7)
    first.kill()
    first.wait()
    if count == 2:
        # Past the first 750-step window, within 250 steps of input loss.
        # The duplicate must not have moved the deadline.
        wait("watch", "snapshot=", start + 800)
        parked.kill()
        parked.wait()
        join("2", 2, loose)
    join("rejoined", 1, loose)
    baseline = int(wait("rejoined", "baseline=").split()[0].split("=")[1])
    assert baseline > 188 and before != invite.read_bytes()
    if count == 2:
        output = (root / "rejoined").read_text()
        assert "Reconnect preparation window expired" in output
        assert "Reconnect preparation acknowledged" not in output
    assert server.wait(65) == 0
    result = wait("server", "result=")
    finish = json.loads(result[7:])
    assert not finish["dnf"] and len(finish["ranked"]) == count, finish
    for name in [*live, "watch", "rejoined"]:
        assert children[name].wait(10) == 0
        assert (root / name).read_text().splitlines().count(result) == 1
    wait("watch", "snapshot=")
    wait("watch", "gate=")
    check_record(room, count, result, loose, packed, moved)
    print(f"{count} drivers, rejoined at {baseline}, verified {finish['steps']} steps")


def run_series(root, children):
    loose, packed, *_ = fixture(root)
    series = root / "series"
    spawn, wait = logged_processes(root, children)
    server = spawn("server", host, "--rounds", "2", *flags(loose), "127.0.0.1:0", "2", "ring", series)
    previous = None
    for number in (1, 2):
        room = series / f"round-{number}"
        addr, pin = [part.split("=", 1)[1] for part in wait("server", "listen=", occurrence=number).split()]
        assert wait("server", f"round={number}/2 ") == f"round={number}/2 invites={room}"
        invitation = json.loads((room / "1.json").read_text())
        if previous:
            old_addr, old_pin, old_invitation, old_path = previous
            assert addr == old_addr and pin != old_pin
            assert invitation["race"] != old_invitation["race"]
            assert invitation["token"] != old_invitation["token"]
            saved = old_path.read_bytes()
            stale = spawn("stale", client, *flags(loose), addr, "ring", old_path, old_pin)
            assert stale.wait(10) != 0 and old_path.read_bytes() == saved
        previous = (addr, pin, invitation, room / "1.json")

        def join(seat):
            name = f"round-{number}-{seat}"
            spawn(name, client, *flags(packed), addr, "ring", room / f"{seat}.json", pin)
            return name

        watcher = join("watch")
        wait(watcher, "ready=0/2")
        first = join(1)
        wait(first, "ready=1/2")
        wait(watcher, "ready=1/2")
        second = join(2)
        wait(second, "ready=2/2")
        result = wait("server", "result=", occurrence=number, timeout=65)
        finish = json.loads(result[7:])
        assert not finish["dnf"] and len(finish["ranked"]) == 2, finish
        for name in (first, second, watcher):
            assert children[name].wait(10) == 0
            assert (root / name).read_text().splitlines().count(result) == 1

        expected = f"race={invitation['race']} {result}"
        if number == 1:
            wait("server", "round=2/2 ")
        else:
            assert server.wait(10) == 0
        assert subprocess.check_output(
            [host, "--verify", room / "race.okr", *flags(packed)], text=True, timeout=15
        ).strip() == expected
        assert subprocess.check_output(
            [host, "--recover", room / "results.wal"], text=True, timeout=5
        ).strip() == expected
        print(f"round {number}: two drivers, verified {finish['steps']} steps")


for count in (0,) if "--series" in sys.argv else (2, 8):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        os.environ["OPENKART_GHOST_DIR"] = str(root / "ghost")
        children = {}
        try:
            if count:
                run(root, count, children)
            else:
                run_series(root, children)
            assert not (root / "ghost").exists()
        finally:
            for child in children.values():
                if child.poll() is None:
                    child.kill()
                child.wait()
