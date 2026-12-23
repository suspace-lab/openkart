"""Opt-in smoke test. Use the caller's local pack without retaining any assets."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def run(executable, client, region, capture):
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        env = dict(os.environ, OPENKART_CONFIG=str(root / "missing.yaml"),
                   OPENKART_GHOST_DIR=str(root / "records"), HOME=directory,
                   USERPROFILE=directory)
        binding = ["--client", client]
        pack = binding + ["--region", region]

        def invoke(command, args, document=None, expected=0):
            argv = [executable, *command.split(), *args]
            if document is not None:
                argv += ["--input", "-"]
            result = subprocess.run(argv, input=json.dumps(document), cwd=root,
                                    env=env, capture_output=True, text=True, timeout=180)
            assert result.returncode == expected, (command, result.returncode)
            if expected:
                assert not result.stdout
                return json.loads(result.stderr)
            assert not result.stderr, command
            return json.loads(result.stdout)

        def items(kind):
            return invoke("api catalog list", pack + ["--kind", kind, "--limit", "100"])["items"]

        # Explicit synthetic test policy: pick one row and pass all selectors.
        model = next(k for k in items("karts") if k.get("kartItemIds"))
        kart = model["id"]
        row = model["kartItemIds"][0]
        invoke("api catalog tuning", pack + ["--kart-id", kart, "--kart-item-id",
                                            str(row), "--section", "tunes"])
        player = {"format": "openkart.profile/1"}
        patch = invoke("api tune compile", pack, {
            "schema": "openkart.tune-compile/1", "profile": player,
            "kartId": kart, "kartItemId": row, "changes": {"resetPerformance": True},
        })
        target = ["--profile", str(root / "player.json")]
        revision = invoke("api profile create", target, player)["resultRevision"]
        invoke("api profile patch", target + ["--if-revision", revision], patch)
        spec = {"schema": "openkart.race-spec/1", "trackId": items("tracks")[0]["id"],
                "kartId": kart, "characterId": items("characters")[0]["id"],
                "kartItemId": row, "profile": invoke("api profile read", target)["profile"]}
        selectors = pack + ["--track", spec["trackId"], "--profile", target[1],
                            "--character", spec["characterId"], "--bypass-param-confirm"]
        assert invoke("check", selectors + ["--explain"])["explanation"]["records"] == "off"
        made = subprocess.run([executable, "share", "make", *selectors], cwd=root,
                              env=env, capture_output=True, text=True, timeout=180,
                              stdin=subprocess.DEVNULL)
        assert made.returncode == 0
        assert invoke("share decode", [made.stdout.strip()])["kartId"] == kart
        plan = invoke("api race plan", pack, spec)
        assert client not in json.dumps(plan)
        changed = invoke("api race plan", pack, dict(spec, laps=1 if plan["resolved"]["laps"] != 1 else 2))
        catalog = invoke("api catalog pack", pack)
        assert plan["catalogRevision"] == changed["catalogRevision"] == catalog["catalogRevision"]
        assert plan["selectionRevision"] != changed["selectionRevision"]
        missing = invoke("api render preview", pack + ["--kind", "kart", "--id", "missing",
                         "--size", "96x96", "--output", str(root / "missing.png")], expected=3)
        assert missing["field"] == "--id" and missing["code"] == "not_found"
        token = invoke("api share encode", [], plan)
        decoded = invoke("api share decode", [], token)
        assert client not in json.dumps(decoded)
        assert invoke("api race plan", pack, decoded)["resolved"]["kartId"] == kart
        simulate = binding + ["--ticks", "5"]
        receipt = invoke("api race simulate", simulate, plan)
        assert receipt["records"] == "off"
        assert (receipt["hostCalls"], receipt["episodeAdvances"]) == (5, 4)
        stale = dict(plan, rulesRevision="changed")
        assert invoke("api race simulate", simulate, stale, 5)["code"] == "stale_plan"
        if capture:
            image = root / "frame.png"
            args = binding + ["--screenshot", str(image)]
            assert invoke("api race capture", args, plan)["outcome"] == "captured"
            assert image.read_bytes().startswith(b"\x89PNG")
            assert invoke("api race capture", args, plan, 5)["code"] == "already_exists"
            assert list(root.glob("*.png")) == [image]
        assert not (root / "records").exists()


if __name__ == "__main__":
    run(str(Path(sys.argv[1]).resolve()), str(Path(os.environ["OPENKART_TEST_CLIENT"]).resolve()),
        os.environ["OPENKART_TEST_REGION"], os.environ.get("OPENKART_TEST_CAPTURE") == "1")
