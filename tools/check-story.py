"""P3563 CN. Exercise ordinary input and validate outcomes without saving game state."""
import argparse
import json
import os
from pathlib import Path
import subprocess

# WebKart headless-outcomes picks one per family, separating AI types 34 and 35.
# Pin the sample so adding a chapter cannot silently replace a regression case.
CASES = [
    ("chapter1:1:0", "TimeAttack", "timeout"),
    ("chapter1:3:0", "Shadow", "timeout"),
    ("chapter1:7:0", "Delivery", "timeout"),
    ("chapter1:8:0", "Tracing", "lostContact"),
    ("chapter1:11:0", "KnockOut", "eliminated"),
    ("chapter1:12:0", "CheckpointTimeAttack", "timeout"),
    ("chapter2:2:0", "CheckpointMaxSpeed", "timeout"),
    ("chapter2:3:0", "AiKart", "opponentFinished"),
    ("chapter4:6:0", "Escape", "caught"),
    ("chapter_NewChina2:8:0", "AiKart", "opponentFinished"),
    ("chapter_black1:20:0", "ItemAttack", "timeout"),
    ("chapter_black3:6:0", "StayZone", "timeout"),
    ("chapter_fengshen:3:0", "ItemAttackCheckPoint", "timeout"),
]


def validate(row, mission):
    if "error" in row:
        raise RuntimeError(f"{mission} {row['error']}")
    run = row["run"]
    story = run["story"]
    assert row["mission"] == story["mission"] == mission, row
    assert run["mode"] == "story" and run["elapsed_ms"] > 0, row
    assert not run["new_record"] and run["ghost"] in ("off", "story") and run["best_ms"] is None, row
    reason = story["reason"]
    assert (story["passed"] is None) == (reason is None) == (story["finish_ms"] is None), row
    if reason:
        assert story["passed"] == (reason in {
            "finishLine", "heldZone", "overtook", "escaped", "allSpeedGates", "survived"
        }), row
    if reason == "timeout":
        assert story["finish_ms"] > story["limit_ms"], row
    if reason == "speedBelowTarget":
        speed, target = story["checkpoint_speed"]
        assert speed < target, row
    if reason == "collisionLimit":
        assert story["collisions"] >= story["collision_limit"] > 0, row
    if reason == "caught":
        assert story["lead_m"] < 0, row
    if reason == "finishLine":
        assert run["completed_laps"] >= run["laps"], row
    return story


def sample(rows, idle):
    assert len(rows) == len(CASES)
    for row, (mission, kind, expected) in zip(rows, CASES):
        # The first time trial has no deadline, so use the next one for idle.
        if idle and kind == "TimeAttack":
            mission = "chapter1:2:0"
        story = validate(row, mission)
        assert story["kind"] == kind, row
        assert row["run"]["inputSource"] == ("storyIdle" if idle else "storyPilot")
        if idle:
            assert story["passed"] is False and story["reason"] == expected, row
        if kind == "AiKart":
            assert (story["ai_paths"] > 0) == (mission == "chapter_NewChina2:8:0"), row
        print(mission, kind, row["run"]["inputSource"], story["reason"] or "unfinished")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe")
    parser.add_argument("data")
    parser.add_argument("--all", action="store_true", help="also check every driving entry")
    parser.add_argument("--scripted", action="store_true",
                        help="run the Rust tests with simulated inputs instead of driving")
    args = parser.parse_args()

    def invoke(choice, *flags, stdin=""):
        return subprocess.run(
            [args.exe, "run", "--client", args.data, "--story", choice, *flags],
            input=stdin, text=True, stdout=subprocess.PIPE, check=True,
        ).stdout

    def sweep(ids, ticks, *flags):
        raw = invoke("sweep", "--headless", "--ticks", str(ticks), *flags,
                     stdin="".join(key + "\n" for key in ids))
        result = [json.loads(line) for line in raw.splitlines()]
        assert [row["mission"] for row in result] == ids
        return result

    if args.scripted:
        env = dict(os.environ, OPENKART_P3563_DATA=str(Path(args.data).resolve()))
        env.pop("OPENKART_STORY_PROBES", None)
        if args.all:
            entries = json.loads(invoke("audit"))["missions"]
            ready = [r for r in entries if r["status"] == "resolved"]
            missing = [r for r in entries
                       if r["status"] not in ("resolved", "requires_multiplayer")]
            if not ready:
                raise SystemExit("No driving missions resolved")
            env["OPENKART_STORY_PROBES"] = "\n".join(
                f"{r['mission']} {r['runtime_kind']}" for r in ready)
        subprocess.run(
            ["cargo", "test", "-p", "openkart-race-host", "--features", "desktop",
             "--lib", "story_p3563_", "--", "--ignored", "--nocapture"],
            cwd=Path(__file__).resolve().parents[1], env=env, check=True,
        )
        if args.all:
            print(len(ready), "scripted wins on original courses")
            if missing:
                raise SystemExit("\n".join(f"{r['mission']} {r.get('error', r['status'])}"
                                           for r in missing))
        return

    # A second choice on stdin must never start a second race.
    flags = ["--headless", "--story-idle", "--ticks", "37700"]
    play = [args.exe, "run", "--client", args.data, "--story", "play", *flags]
    result = subprocess.run(play, input="chapter_NewChina2\n5\nchapter1\n8\n",
                            text=True, capture_output=True, check=True)
    assert "--story chapter_NewChina2:5" in result.stderr and "--client" in result.stderr
    selected = json.loads(result.stdout)["story"]
    assert selected["mission"] == "chapter_NewChina2:5" and selected["reason"] == "caught"
    bad = subprocess.run(play, input="chapter1\ninvalid\nchapter1\n8\n",
                         text=True, capture_output=True)
    assert bad.returncode and not bad.stdout and "invalid selection" in bad.stderr
    print("Single mission and invalid selection verified", flush=True)

    for idle in (True, False):
        print("Headless story sweep", "idle" if idle else "pilot", flush=True)
        ids = [case[0] for case in CASES]
        if idle:
            ids[0] = "chapter1:2:0"
        sample(sweep(ids, 37700, "--story-idle" if idle else "--story-drive"), idle)

    key = "chapter_NewMoonhill:1:0"
    run = json.loads(invoke(key, "--headless", "--story-drive", "--ticks", "37700"))
    assert validate({"mission": key, "run": run}, key)["passed"] is True
    print(key, run["completed_laps"], run["story"]["finish_ms"])
    if args.all:
        entries = json.loads(invoke("audit"))["missions"]
        ids = [r["mission"] for r in entries if r["status"] != "requires_multiplayer"]
        errors = []
        for row in sweep(ids, 225):
            try:
                validate(row, row["mission"])
            except (RuntimeError, AssertionError) as exc:
                errors.append(str(exc))
        if errors:
            raise SystemExit("\n".join(errors))
        print(len(ids), "started")


if __name__ == "__main__":
    main()
