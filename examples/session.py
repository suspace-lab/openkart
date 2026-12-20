"""Launch OpenKart and consume its local session pipe. Python 3.9+, standard library."""

from array import array
import json
import os
import subprocess
import sys
import tempfile

SESSION = "openkart.session/1"
DRIVE = "openkart.drive/1"


def discover(binary):
    raw = subprocess.check_output([binary, "schema", "--command", "session", "--json"])
    contract = json.loads(raw).get("eventStream", {})
    if contract.get("schema") != SESSION or contract.get("driveSchema") != DRIVE:
        raise ValueError("Incompatible OpenKart session protocol")
    return contract


def launch(binary, args, write_fd, env):
    options = {"close_fds": True, "stdin": subprocess.DEVNULL, "env": env}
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


def consume(reader, pid, on_event):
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
        if seq == 0 and (event["type"] != "hello" or event.get("driveSchema") != DRIVE):
            raise ValueError("Missing or incompatible session hello")
        seq += 1
        on_event(event)
        if event["type"] == "end":
            return


def watch(binary, args, on_event):
    """Run once. Keep callbacks short and let the game finish if observation fails."""
    discover(binary)
    with tempfile.TemporaryDirectory() as root:
        env = os.environ.copy()
        if not env.get("OPENKART_GHOST_DIR"):
            env["OPENKART_GHOST_DIR"] = os.path.join(root, "ghosts")
        if not any(x == "--config" or x.startswith("--config=") for x in args):
            args = ["--config", os.path.join(root, "config.yaml"), *args]
        read_fd, write_fd = os.pipe()
        with os.fdopen(read_fd, "rb") as reader:
            try:
                child = launch(binary, args, write_fd, env)
            finally:
                os.close(write_fd)
            try:
                consume(reader, child.pid, on_event)
            finally:
                reader.close()
                status = child.wait()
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
