"""Opt-in GPU check. Pass the CLI binary. Requires ffmpeg and OPENKART_TEST_P3563_DATA."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def rgb(path):
    return subprocess.check_output([
        "ffmpeg", "-v", "error", "-i", path, "-pix_fmt", "rgb24", "-f", "rawvideo", "-"
    ])


def verify(root, name, pair):
    stem = name + ("-pair" if pair else "-solo")
    off, crt = (rgb(root / f"{stem}-{effect}.png") for effect in ("off", "crt-heavy"))
    assert len(off) == len(crt) and off
    # Both panes must change. This also catches a filter applied only to one camera.
    width = round((len(off) / 3 * 16 / 9) ** 0.5)
    assert len(off) == width * (width * 9 // 16) * 3
    for half in range(2):
        start = half * width // 2 * 3
        ranges = range(start, len(off), width * 3)
        sums = [sum(sum(frame[i:i + width // 2 * 3]) for i in ranges) for frame in (off, crt)]
        print(stem, half, *sums)
        assert 0 < sums[1] < sums[0]


def run(binary, root):
    repo = Path(__file__).resolve().parents[4]
    example = (repo / "docs/content-v1/example.md").read_text().split("<<'PY'\n")[1].split("\nPY\n")[0]
    subprocess.run([sys.executable, "-c", example, root / "example"], cwd=repo, check=True)
    config = root / "config.yaml"
    env = dict(os.environ, OPENKART_CONFIG=str(config), OPENKART_GHOST_DIR=str(root / "records"))
    for name, args in [
        ("orig", ["--client", os.environ["OPENKART_TEST_P3563_DATA"], "--track", "village_R01",
                  "--kart", "dragonSaberX", "--character", "bazzi"]),
        ("own", ["--content", root / "example"]),
    ]:
        for pair in [False, True]:
            stem = name + ("-pair" if pair else "-solo")
            for effect in ["off", "crt-heavy"]:
                config.write_text(f"video:\n  display_filter: {effect}\n")
                output = root / f"{stem}-{effect}.png"
                command = [binary, "--config", config, "run", *args, "--region", "cn", "--records",
                           "off", "--width", "960", "--height", "540", "--screenshot", output]
                if pair:
                    command.append("--local-player")
                subprocess.run(command, env=env, check=True, stdout=subprocess.DEVNULL, timeout=180)
            verify(root, name, pair)
    assert not (root / "records").exists()


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as folder:
        run(Path(sys.argv[1]).resolve(), Path(folder))
