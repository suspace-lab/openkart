"""Launch OpenKart and consume its local session pipe. Python 3.9+, standard library."""

from array import array
import json
import os
import queue
import threading
import subprocess
import sys
import tempfile

SESSION = "openkart.session/1"
DRIVE = "openkart.drive/1"


def discover(binary, scope="drive", env=None):
    raw = subprocess.check_output([binary, "schema", "--command", "session", "--json"], timeout=10, env=env)
    contract = json.loads(raw).get("eventStream", {})
    if contract.get("schema") != SESSION or (scope == "drive" and contract.get("driveSchema") != DRIVE):
        raise ValueError("Incompatible OpenKart session protocol")
    return contract


def launch(binary, args, write_fd, env):
    options = {"close_fds": True, "stdin": subprocess.DEVNULL, "env": env}
    options.update(stdout=subprocess.PIPE, stderr=subprocess.PIPE)
    endpoint = write_fd
    if os.name == "nt":
        import msvcrt

        endpoint = msvcrt.get_osfhandle(write_fd)
        info = subprocess.STARTUPINFO()
        info.lpAttributeList = {"handle_list": [endpoint]}
        options["startupinfo"] = info
        os.set_handle_inheritable(endpoint, True)
    else:
        options["pass_fds"] = (endpoint,)
    return subprocess.Popen(
        [binary, "session", "--events-v1", str(endpoint), *args], **options
    )


def consume(reader, pid, on_event, scope="drive"):
    seq = 0
    while True:
        line = reader.readline(65536)
        if not line.endswith(b"\n"):
            raise ValueError("Missing end event or incomplete session record")
        event = json.loads(line)
        if (event.get("schema"), event.get("sessionId"), event.get("seq")) != (
            SESSION, pid, seq
        ):
            raise ValueError("Unexpected event version, session or sequence number")
        if seq == 0 and (event["type"] != "hello" or event.get("scope") != scope
                         or (scope == "drive" and event.get("driveSchema") != DRIVE)):
            raise ValueError("Missing or incompatible session hello")
        seq += 1
        on_event(event)
        if event["type"] == "end":
            return


def option(args, name, default=None):
    for index, arg in enumerate(args):
        if arg.startswith(name + "="):
            return arg.split("=", 1)[1]
        if arg == name and index + 1 < len(args):
            return args[index + 1]
    return default


def watch(binary, args, on_event, timeout=21600):
    """Return the child status. Observation failures never restart or kill a race."""
    scope = option(args, "--events-scope", "drive")
    with tempfile.TemporaryDirectory() as root:
        env = {k: v for k, v in os.environ.items() if not k.startswith("OPENKART_")}
        env["OPENKART_GHOST_DIR"] = os.path.join(root, "ghosts")
        discover(binary, scope, env)
        if option(args, "--records") is None:
            args = ["--records", "off", *args]
        if option(args, "--config") is None:
            args = ["--config", os.path.join(root, "config.yaml"), *args]
        read_fd, write_fd = os.pipe()
        reader = os.fdopen(read_fd, "rb")
        try:
            child = launch(binary, args, write_fd, env)
        except BaseException:
            reader.close()
            raise
        finally:
            os.close(write_fd)

        hello = threading.Event()
        finished = threading.Event()
        pending = queue.Queue(maxsize=128)
        errors = []

        def receive(event):
            hello.set()
            pending.put_nowait(event)

        def read_events():
            try:
                with reader:
                    consume(reader, child.pid, receive, scope)
            except Exception as exc:
                errors.append(f"observation interrupted: {exc!r}")
            finally:
                hello.set()
                finished.set()

        def deliver():
            while not finished.is_set() or not pending.empty():
                try:
                    event = pending.get(timeout=0.1)
                except queue.Empty:
                    continue
                try:
                    on_event(event)
                except Exception as exc:
                    errors.append(f"callback failed: {exc!r}")
                    return

        def drain(stream, dest):
            with stream:
                while True:
                    block = stream.read1(65536)
                    if not block:
                        return
                    if dest is not None:
                        try:
                            dest.buffer.write(block)
                            dest.buffer.flush()
                        except (OSError, AttributeError) as exc:
                            errors.append(f"output forwarding failed: {exc}")
                            dest = None

        threads = [threading.Thread(target=fn, args=values, daemon=True)
                   for fn, values in [(drain, (child.stdout, sys.stdout)),
                                      (drain, (child.stderr, sys.stderr)),
                                      (read_events, ()), (deliver, ())]]
        for thread in threads:
            thread.start()
        if not hello.wait(min(5, timeout)):
            print("Session hello overdue", file=sys.stderr)
        try:
            status = child.wait(timeout=timeout)
        except subprocess.TimeoutExpired:
            threading.Thread(target=child.wait, daemon=True).start()
            raise TimeoutError(f"Session {child.pid} still running, observation timed out") from None
        for thread in threads:
            thread.join(timeout=2)
            if thread.is_alive():
                errors.append("stream or callback timed out")
        for error in errors:
            print(error, file=sys.stderr)
        return status


def raw_row(hello, step):
    """Pack a drive step as the same 48 + 7 float32 values as the raw RL ABI."""
    obs = step["observation"]
    row = array("f")
    for name in hello["observationFields"]:
        value = obs[name]
        if name == "ahead":
            for point in value:
                row.extend([*point, 1] if point is not None else [0] * 4)
        elif isinstance(value, list):
            row.extend(value)
        else:
            row.append(value)
    if len(row) != hello["observationWidth"]:
        raise ValueError("Unexpected observation width")
    for name in hello["statusFields"]:
        value = step["status"][name]
        row.append(0 if value is None else value)
    return row


def display(event):
    kind = event["type"]
    if kind == "step":
        observation = event["observation"]
        print(f'Lap {observation["lap"]}  {observation["speedKmh"]:.1f} km/h', file=sys.stderr)
    else:
        print(kind, event.get("outcome", ""), file=sys.stderr)


if __name__ == "__main__":
    if len(sys.argv) < 2:
        sys.exit("Usage: python3 session.py OPENKART [--events-scope lifecycle] RUN_ARGS...")
    sys.exit(watch(sys.argv[1], sys.argv[2:], display))
