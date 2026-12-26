"""Unix session owner. Set METAL_HOST to use the windowless Metal bridge."""
import json
import os
import selectors
import socket
import subprocess
import sys
import tempfile
import time


def metal(library):
    """Return endpoint, inheritable descriptors and a nonblocking frame consumer."""
    import ctypes
    import uuid
    bridge = ctypes.CDLL(library)
    name = "org.openkart.preview." + uuid.uuid4().hex
    port = bridge.host_open(name.encode())
    if not port:
        raise RuntimeError("Metal preview unavailable")
    return name, (), lambda pid: bridge.host_receive(port, pid)


def demo(binary, args, preview=None):
    if os.name != "posix":
        raise SystemExit("This example uses Unix stream socket pairs")
    viewer = "--showroom" in args or "--replay" in args
    if viewer and not preview:
        raise ValueError("Viewer demo needs a frame consumer")
    inherited = ()
    if preview:
        endpoint, inherited, receive = preview
        args = ["--host", "hosted", "--render-size", "640x480", "--render-fps", "60",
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
                    "--events-scope", "lifecycle", *args,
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

            while poll.get_map():
                if "control" in seen and time.monotonic() >= heartbeat and phase != "exit":
                    command("heartbeat")
                    heartbeat = time.monotonic() + 0.25
                if preview and receive(process.pid):
                    if "frame" not in seen:
                        print("first frame imported", file=sys.stderr)
                    seen.add("frame")
                for key, _ in poll.select(0.005 if preview else 0.05):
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
                                event("logicalAction", logicalAction="forward", down=False)
                                phase = "tap"
                            elif phase == "pause" and msg["state"] == "paused":
                                command("exit")
                                phase = "exit"
                        elif phase == "tap" and msg["appliedThrough"] == seq:
                            command("pause")
                            phase = "pause"
                if time.monotonic() - start > 60 and phase != "exit" and "control" in seen:
                    command("exit")
                    phase = "exit"
            return process.wait()


if __name__ == "__main__":
    library = os.environ.get("METAL_HOST")
    sys.exit(demo(sys.argv[1], sys.argv[2:], metal(library) if library else None))
