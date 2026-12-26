"""SDL dummy video/audio, real direct client and server, synthetic keyboard events."""

import asyncio
import json
import os
import subprocess
import sys
import threading
import time
from pathlib import Path
from tempfile import TemporaryDirectory

from impaired import Link

if not __debug__:
    raise SystemExit(
        "Direct verification requires Python assertions. Disable -O and PYTHONOPTIMIZE."
    )

os.environ.update(SDL_VIDEODRIVER="dummy", SDL_AUDIODRIVER="dummy")
sys.path.insert(0, str(Path(__file__).resolve().parents[3] / "examples"))
import direct_desktop as app

pg = app.pg
frames = 0
keys = 0
position = None
original = app.View.draw
original_message = app.View.message
accepted = []


def observe(view, name, value):
    if name == "accepted":
        accepted.append(value)
    original_message(view, name, value)


def exercise(view):
    global frames, keys, position
    original(view)
    if time.monotonic() - start > 45:
        raise TimeoutError("no desktop progress")
    if not view.state:
        return
    frames += 1
    step = view.state["end"]
    if position is None:
        position = view.state["state"]["position"]
        assert view.lines and view.tones
    sequence = [
        (5, pg.KEYDOWN, pg.K_UP),
        (202, pg.KEYDOWN, pg.K_SPACE),
        (215, pg.KEYUP, pg.K_SPACE),
        (255, pg.KEYUP, pg.K_UP),
    ]
    if keys < len(sequence) and step >= sequence[keys][0]:
        _, kind, key = sequence[keys]
        pg.event.post(pg.event.Event(kind, key=key))
        keys += 1
    if step > 300 and view.pose:
        assert keys == 4 and position != view.state["state"]["position"]
        assert accepted == [1, 129, 1, 0], f"unexpected accepted controls {accepted}"
        assert view.state["held"] == 0, "authority still has a held key"
        assert len(view.state["cars"]) == 2
        assert pg.surfarray.array3d(view.screen).std() > 10
        if os.getenv("OPENKART_DISPLAY_CAPTURE"):
            pg.image.save(view.screen, os.environ["OPENKART_DISPLAY_CAPTURE"])
        pg.event.post(pg.event.Event(pg.QUIT))


if __name__ == "__main__":
    start = time.monotonic()
    app.View.draw = exercise
    app.View.message = observe
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        room = root / "room"
        rules = root / "rules.json"
        rules.write_text(
            json.dumps(dict(contact=True, items=dict(seed=683, boxes=[[535.3, 30.2, -638.59]])))
        )
        data = os.environ["OPENKART_TEST_P3563_DATA"]
        flags = ["--rules", str(rules)]
        server = subprocess.Popen(
            ["target/release/direct-server", *flags, "127.0.0.1:0", "2", "desert_I01", data, room],
            stdout=subprocess.PIPE,
            text=True,
        )
        bot = None
        loop = None
        try:
            addr, pin = [part.split("=")[1] for part in server.stdout.readline().split()]
            args = [*flags, addr, "desert_I01", data]
            bot = subprocess.Popen(
                ["target/release/direct-client", *args, room / "2.json", pin],
                stdout=subprocess.DEVNULL,
            )
            if len(sys.argv) == 3:
                rtt, loss = map(int, sys.argv[1:])
                loop = asyncio.new_event_loop()
                host, port = addr.split(":")
                relay = Link((host, int(port)), rtt, loss, 684)
                loop.run_until_complete(
                    loop.create_datagram_endpoint(lambda: relay, local_addr=("127.0.0.1", 0))
                )
                args[2] = f"127.0.0.1:{relay.socket.get_extra_info('sockname')[1]}"
                worker = threading.Thread(target=loop.run_forever)
                worker.start()
                print(f"RTT={rtt} loss={loss}")
            app.main([*args, str(room / "1.json"), pin])
            assert keys == 4 and frames > 10
            print(f"PASS frames={frames} key_edges={keys}")
        finally:
            if loop and loop.is_running():
                loop.call_soon_threadsafe(loop.stop)
                worker.join()
                relay.socket.close()
                loop.close()
            for child in [bot, server]:
                if child:
                    child.terminate()
                    child.wait()
