"""Exercise both directions of real QUIC on loopback, including reliable streams."""

import asyncio
import json
import os
import random
import re
import sys
from pathlib import Path
from tempfile import TemporaryDirectory


class Link(asyncio.DatagramProtocol):
    def __init__(self, host, rtt, loss, seed):
        self.host = host
        self.peer = None
        self.rng = random.Random(seed)
        self.delay = rtt / 2
        self.loss = loss
        self.dropped = 0

    def connection_made(self, transport):
        self.socket = transport

    def datagram_received(self, data, addr):
        if addr == self.host:
            target = self.peer
        else:
            if self.peer is None:
                self.peer = addr
            if addr != self.peer:
                return
            target = self.host
        if self.rng.random() * 100 < self.loss:
            self.dropped += 1
            return
        delay = (self.delay + self.rng.uniform(-24, 24)) / 1000
        asyncio.get_running_loop().call_later(delay, self.send, data, target)

    def send(self, data, addr):
        if not self.socket.is_closing():
            self.socket.sendto(data, addr)


async def run(rtt, loss):
    children, links = [], []
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        room = root / "room"
        data = os.environ["OPENKART_TEST_P3563_DATA"]
        rules = root / "rules.json"
        rules.write_text(
            json.dumps(
                dict(
                    contact=True, teams=[1, 2], items=dict(seed=683, boxes=[[535.3, 30.2, -638.59]])
                )
            )
        )

        async def spawn(name, role, *args):
            with (root / name).open("wb") as log:
                p = await asyncio.create_subprocess_exec(
                    f"target/release/direct-{role}",
                    "--rules",
                    rules,
                    *args,
                    stdout=log,
                    stderr=asyncio.subprocess.STDOUT,
                )
            children.append(p)
            return p

        try:
            await spawn("server", "server", "127.0.0.1:0", "2", "desert_I01", data, room)
            for _ in range(300):
                match = re.search(
                    r"listen=127.0.0.1:(\d+) pin=(\w+)", (root / "server").read_text()
                )
                if match:
                    break
                await asyncio.sleep(0.05)
            assert match, (root / "server").read_text()[-300:]
            for i in (1, 2):
                relay = Link(("127.0.0.1", int(match[1])), rtt, loss, 683 + i)
                links.append(relay)
                await asyncio.get_running_loop().create_datagram_endpoint(
                    lambda: relay, local_addr=("127.0.0.1", 0)
                )
                address = "127.0.0.1:%s" % relay.socket.get_extra_info("sockname")[1]
                await spawn(
                    str(i),
                    "client",
                    "--display",
                    address,
                    "desert_I01",
                    data,
                    room / f"{i}.json",
                    match[2],
                )
            for _ in range(240):
                await asyncio.sleep(1)
                for name in ("1", "2"):
                    with (root / name).open("rb") as log:
                        log.seek(max(0, (root / name).stat().st_size - 200000))
                        bad = re.search(rb"using authoritative display: (.+)", log.read())
                        assert not bad, (rtt, loss, name, bad[1])
                if all(p.returncode is not None for p in children):
                    break
            codes = await asyncio.wait_for(asyncio.gather(*(p.wait() for p in children)), 5)
            logs = [(root / name).read_text() for name in ["server", "1", "2"]]
            assert not any(codes), [re.sub(r"pin=\w+", "pin=<hidden>", log)[-250:] for log in logs]
            results = [re.findall(r"^result=(.+)$", log, re.M) for log in logs]
            assert len(results[0]) == 1 and results[0] == results[1] == results[2]
            result = json.loads(results[0][0])
            corrections = sorted(
                float(x) for log in logs[1:] for x in re.findall(r"^correction=(.+)$", log, re.M)
            )
            assert all(
                "pose=" in log and "using authoritative display" not in log for log in logs[1:]
            )
            assert corrections
            assert sum(link.dropped for link in links) > 0 or not loss
            stats = [
                list(map(int, re.search(r"tx_B_pkt=(\d+)/\d+ rx_B_pkt=(\d+)", log).groups()))
                for log in logs[1:]
            ]
            print(
                json.dumps(
                    dict(
                        rtt=rtt,
                        loss=loss,
                        steps=result["steps"],
                        dnf=result["dnf"],
                        dropped=sum(link.dropped for link in links),
                        samples=len(corrections),
                        p95_m=round(corrections[int(len(corrections) * 0.95)], 4),
                        queue=re.search(r"queue_p50_p95_max=(.+)", logs[0])[1],
                        tx_rx_Bps=[
                            [round(v / (result["steps"] * 0.016)) for v in row] for row in stats
                        ],
                    )
                ),
                flush=True,
            )
            if result["dnf"]:
                assert result["ranked"] and result["steps"] == result["ranked"][0]["step"] + 601, (
                    "input timeout",
                    rtt,
                    loss,
                    result["steps"],
                    result["dnf"],
                )
                raise AssertionError(f"late finisher at RTT={rtt} loss={loss}")
        finally:
            for link in links:
                link.socket.close()
            for child in children:
                if child.returncode is None:
                    child.kill()
                await child.wait()


async def matrix():
    failures = []
    for rtt in [int(sys.argv[1])] if len(sys.argv) > 1 else [50, 100, 200]:
        results = await asyncio.gather(run(rtt, 0), run(rtt, 5), return_exceptions=True)
        failures.extend(e for e in results if isinstance(e, Exception))
    if failures:
        raise ExceptionGroup("QUIC matrix", failures)


if __name__ == "__main__":
    if not __debug__:
        raise SystemExit(
            "Direct verification requires Python assertions. Disable -O and PYTHONOPTIMIZE."
        )
    asyncio.run(matrix())
