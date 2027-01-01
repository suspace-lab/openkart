"""Unix session owner. Set METAL_HOST to use the windowless Metal bridge."""
import argparse
import json
import math
import os
import selectors
import socket
import subprocess
import sys
import tempfile
import time


def metal(library):
    """Return the endpoint, descriptors, consumer and Metal bridge."""
    import ctypes
    import uuid
    bridge = library if isinstance(library, ctypes.CDLL) else ctypes.CDLL(library)
    name = "org.openkart.preview." + uuid.uuid4().hex
    port = bridge.host_open(name.encode())
    if not port:
        raise RuntimeError("Metal preview unavailable")
    return name, (), lambda pid: bridge.host_receive(port, pid), bridge


def demo(binary, args, preview=None):
    if os.name != "posix":
        raise SystemExit("This example uses Unix stream socket pairs")
    viewer = "--showroom" in args or "--replay" in args
    if viewer and not preview:
        raise ValueError("Viewer demo needs a frame consumer")
    benchmark = args[:1] == ["--bench"]
    if benchmark:
        if viewer or not preview:
            raise ValueError("--bench requires METAL_HOST and a live race")
        parser = argparse.ArgumentParser(allow_abbrev=False)
        parser.add_argument("--render-size", default="2560x1440")
        parser.add_argument("--render-fps", default="360")
        parser.add_argument("--sample-seconds", type=int, default=5,
                            help="Driving sample length after the first 500 ms")
        parser.add_argument("--display", action="store_true",
                            help="Show a screen-sized Metal window on macOS 14+")
        parser.add_argument("--import-times", action="store_true",
                            help="Include relative texture import timestamps in nanoseconds")
        settings, args = parser.parse_known_args(args[1:])
        if settings.sample_seconds < 1:
            parser.error("--sample-seconds must be positive")
        end_ms = 500 + 1000 * settings.sample_seconds
    samples = []
    presented = []
    display = None
    measuring = False
    inherited = ()
    if preview:
        endpoint, inherited, receive, bridge = preview
        size, fps = ("640x480", "60")
        if benchmark:
            size, fps = settings.render_size, settings.render_fps
            if settings.display:
                import ctypes
                display = bridge
                if not display.host_start_display():
                    raise RuntimeError("Metal display requires macOS 14+ and a screen")
                display.host_presented_ns.restype = ctypes.c_uint64
        args = ["--host", "hosted", "--render-size", size, "--render-fps", fps,
                "--preview-v1", endpoint, *args]
    read_fd, write_fd = os.pipe()
    control, control_child = socket.socketpair()
    driving, driving_child = socket.socketpair()
    with tempfile.TemporaryDirectory() as root, selectors.DefaultSelector() as poll:
        with os.fdopen(read_fd, "rb", buffering=0) as events, driving, control:
            env = {k: v for k, v in os.environ.items() if not k.startswith("OPENKART_")}
            env.update(OPENKART_GHOST_DIR=os.path.join(root, "records"),
                       OPENKART_CONFIG=os.path.join(root, "config.yaml"))
            descriptors = (write_fd, control_child.fileno(), *inherited)
            if not viewer:
                descriptors += (driving_child.fileno(),)
                args = ["--input-v1", str(driving_child.fileno()), "--events-extra", "edges",
                        "--records", "off", *args]
            try:
                process = subprocess.Popen([
                    binary, "session", "--events-v1", str(write_fd),
                    "--control-v1", str(control_child.fileno()),
                    "--events-scope", "drive" if benchmark else "lifecycle", *args,
                ], pass_fds=descriptors, stdin=subprocess.DEVNULL, env=env)
            finally:
                os.close(write_fd)
                control_child.close()
                driving_child.close()
            streams = [(events, "session"), (control, "control")]
            if not viewer:
                streams.append((driving, "input"))
            for stream, name in streams:
                poll.register(stream, selectors.EVENT_READ, (name, bytearray()))
            token = None
            seen = set()
            episode = request = seq = 0
            start = time.monotonic()
            heartbeat = start
            phase = "loading"

            def send(stream, schema, **fields):
                packet = dict(schema=f"openkart.{schema}/1", launchId=token,
                              episode=episode, **fields)
                stream.sendall((json.dumps(packet) + "\n").encode())

            def command(op, **args):
                nonlocal request
                request += 1
                send(control, "control", id=request, op=op, **({"args": args} if args else {}))
                return request

            def event(kind, **fields):
                nonlocal seq
                seq += 1
                send(driving, "input", inputSeq=seq, focusEpoch=1,
                     timeMs=int((time.monotonic() - start) * 1000),
                     event=dict(kind=kind, **fields))

            timeout_seconds = 60 + settings.sample_seconds if benchmark else 60
            timeout = 0 if benchmark else (0.005 if preview else 0.05)
            while poll.get_map():
                if "control" in seen and time.monotonic() >= heartbeat and phase not in ("exit", "measured"):
                    command("heartbeat")
                    heartbeat = time.monotonic() + 0.25
                imported = receive(process.pid) if preview else False
                if imported == -1:
                    process.terminate()
                    process.wait()
                    raise SystemExit("Display benchmark cancelled")
                if display and measuring:
                    stamp = display.host_presented_ns()
                    if stamp and (not presented or stamp > presented[-1]):
                        presented.append(stamp)
                if imported:
                    if "frame" not in seen:
                        print("first frame imported", file=sys.stderr)
                    seen.add("frame")
                    if measuring:
                        samples.append(time.monotonic_ns())
                for key, _ in poll.select(timeout):
                    name, buffer = key.data
                    block = os.read(key.fd, 16384)
                    if not block:
                        poll.unregister(key.fileobj)
                        seen.discard(name)
                        continue
                    buffer.extend(block)
                    while b"\n" in buffer:
                        line, _, rest = buffer.partition(b"\n")
                        buffer[:] = rest
                        msg = json.loads(line)
                        if msg["schema"] != f"openkart.{name}/1":
                            raise ValueError("Unexpected protocol")
                        if msg.get("type") == "hello":
                            token = token or msg["launchId"]
                            if token != msg["launchId"]:
                                raise ValueError("Mismatched endpoints")
                            seen.add(name)
                        elif name == "session":
                            if benchmark and msg.get("observation") and phase == "driving":
                                obs = msg["observation"]
                                if obs["phase"] == 2 and obs["elapsedMs"] >= 500:
                                    if not (msg["actionMask"] & 1):
                                        raise RuntimeError("Throttle lost during benchmark")
                                    measuring = True
                                    if obs["elapsedMs"] >= end_ms:
                                        measuring = False
                                        command("exit")
                                        phase = "measured"
                            elif not benchmark:
                                print(msg, file=sys.stderr)
                        elif name == "control" and msg.get("code") == "busy" and phase == "loading":
                            continue
                        elif not msg["applied"]:
                            raise ValueError(msg["code"])
                        elif name == "control":
                            episode = msg["episode"]
                            ready = len(seen) == len(streams) + int(bool(preview))
                            if viewer:
                                if phase == "loading" and ready:
                                    if "--showroom" in args:
                                        pending = command("orbit", x=0.25, y=0.3, zoom=1.1)
                                    else:
                                        pending = command("seek", positionMs=0)
                                    phase = "changing"
                                elif phase == "changing" and msg["id"] == pending:
                                    print("revision", msg["revision"], file=sys.stderr)
                                    command("exit")
                                    phase = "exit"
                            elif phase == "loading" and msg["state"] == "running" and ready:
                                event("focusGained", heldMask=0)
                                event("logicalAction", logicalAction="forward", down=True)
                                if benchmark:
                                    phase = "driving"
                                    continue
                                event("logicalAction", logicalAction="forward", down=False)
                                phase = "tap"
                            elif phase == "pause" and msg["state"] == "paused":
                                command("exit")
                                phase = "exit"
                        elif phase == "tap" and msg["appliedThrough"] == seq:
                            command("pause")
                            phase = "pause"
                if time.monotonic() - start > timeout_seconds and phase not in ("exit", "measured") and "control" in seen:
                    command("exit")
                    phase = "exit"
            status = process.wait()
            if benchmark and not status:
                if phase != "measured" or len(samples) < 2:
                    raise RuntimeError("Incomplete driving sample")
                gaps = sorted((b - a) / 1e6 for a, b in zip(samples, samples[1:]))
                # For a random initial refresh phase, a gap g contributes
                # min(g, period) ms with a fresh frame in the last period.
                total = sum(gaps)
                screen = {}
                if display:
                    if len(presented) < 2:
                        raise RuntimeError("No Metal presentation sample")
                    screen = dict(
                        observedPresentFps=round(1e9 * (len(presented) - 1) /
                                                 (presented[-1] - presented[0]), 2),
                        maxObservedPresentIntervalMs=round(max(
                            b - a for a, b in zip(presented, presented[1:])) / 1e6, 3),
                    )
                print(json.dumps({
                    **screen,
                    "renderSize": size,
                    "targetFps": int(fps),
                    "sampleSeconds": settings.sample_seconds,
                    "intervalsOver120HzPeriod": sum(g > 1000 / 120 for g in gaps),
                    "estimatedFreshRefreshPct": {
                        str(hz): round(100 * sum(min(g, 1000 / hz) for g in gaps) / total, 2)
                        for hz in (180, 300)
                    },
                    "importedFrames": len(samples),
                    **({"importTimesNs": [t - samples[0] for t in samples]}
                       if settings.import_times else {}),
                    "importFps": round(1000 * len(gaps) / total, 2),
                    "importIntervalMs": {
                        f"p{p}": round(gaps[math.ceil(len(gaps) * p / 100) - 1], 3)
                        for p in (50, 95, 99, 100)
                    },
                }))
            return status


if __name__ == "__main__":
    library = os.environ.get("METAL_HOST")
    args = sys.argv[2:]
    check_alpha = "--check-showroom-alpha" in args
    if check_alpha:
        import ctypes
        if "--showroom" not in args or not library:
            raise SystemExit("--check-showroom-alpha requires --showroom and METAL_HOST")
        args.remove("--check-showroom-alpha")
        library = ctypes.CDLL(library)
        library.host_check_showroom_alpha.restype = None
        library.host_check_showroom_alpha()
    status = demo(sys.argv[1], args, metal(library) if library else None)
    if check_alpha and not status and not library.host_showroom_alpha_passed():
        raise SystemExit("Expected a showroom frame with transparent background and opaque model")
    sys.exit(status)
