"""Linux: rotate three separately built measure.rs binaries and emit JSONL."""
import itertools
import json
import os
import subprocess
import sys
import tempfile


def measure(executable, *args):
    with tempfile.TemporaryFile() as output:
        with subprocess.Popen([executable, *args], stdout=output) as proc:
            _, status, usage = os.wait4(proc.pid, 0)
            proc.returncode = os.waitstatus_to_exitcode(status)
            if proc.returncode:
                raise subprocess.CalledProcessError(proc.returncode, proc.args)
        output.seek(0)
        print(json.dumps(dict(args=proc.args, rss_kib=usage.ru_maxrss,
                              cpu_s=usage.ru_utime + usage.ru_stime,
                              output=output.read().decode().splitlines())), flush=True)


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("compare.py PRE_P00 P00 P0")
    versions = sys.argv[1:]
    for i, workers in enumerate(itertools.permutations(["1", "2", "4"])):
        order = versions[i % 3:] + versions[:i % 3]
        if i >= 3:
            order.reverse()
        for version in order:
            measure(version, "village_R01")
            measure(version, "abyss_I01")
            for n in workers:
                measure(version, "village_R01", n)
