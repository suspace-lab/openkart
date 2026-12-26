"""Cargo target runner. Pair the direct and race-host libtest processes on macOS."""

import json
import os
from pathlib import Path
import subprocess
import sys


def main(command):
    pending = Path(os.environ["OPENKART_PENDING_DIRECT"])
    target = Path(command[0]).name.split("-")[0]
    if target == "openkart_direct":
        # Cargo supplies a package-specific cwd and dynamic library search path.
        # The workflow owns a private temporary directory and checks for leftovers.
        with pending.open("x") as stream:
            package_env = {
                key: value for key, value in os.environ.items()
                if key.startswith(("CARGO_PKG_", "CARGO_MANIFEST_", "DYLD_"))
            }
            json.dump([command, os.getcwd(), package_env], stream)
        return 0
    if target == "openkart_race_host" and pending.exists():
        direct, cwd, package_env = json.loads(pending.read_text())
        env = dict(os.environ, **package_env)
        env["OPENKART_GHOST_DIR"] += "-direct"
        with subprocess.Popen(direct, cwd=cwd, env=env) as child:
            host_status = subprocess.call(command)
            direct_status = child.wait()
        pending.unlink()
        return host_status or direct_status
    os.execv(command[0], command)


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
