"""Exercise the installed CN 3563 item pack in the host, renderer and direct room."""

import argparse
import json
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "data", type=Path, help="client Data directory containing aaa.pk"
    )
    parser.add_argument(
        "--full",
        action="store_true",
        help="also run the model archive, network and race replay checks",
    )
    parser.add_argument(
        "--drive",
        action="store_true",
        help="also load each story item race and drive the first 450 ticks",
    )
    args = parser.parse_args()
    data = args.data.resolve(strict=True)
    if not (data / "aaa.pk").is_file():
        parser.error("expected a Data directory containing aaa.pk")
    target = ROOT / "target"
    target.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target) as temp:
        report = Path(temp) / "item-report.json"
        env = dict(
            os.environ,
            OPENKART_P3563_DATA=str(data),
            OPENKART_TEST_P3563_DATA=str(data),
            OPENKART_GHOST_DIR=temp,
            OPENKART_ITEM_REPORT=str(report),
        )

        def run(package, *filters):
            subprocess.run(
                [
                    "cargo",
                    "test",
                    "--locked",
                    "-p",
                    package,
                    "--features",
                    "openkart-race-host/desktop"
                    if package == "openkart-direct"
                    else "desktop",
                    "--lib",
                    "--",
                    *filters,
                    "--include-ignored",
                    *([] if package == "openkart-direct" else ["--nocapture"]),
                    "--test-threads=1",
                ],
                cwd=ROOT,
                env=env,
                check=True,
            )

        run(
            "openkart-race-host",
            "story::items::",
            "item_media::",
            "pack_item_cues_survive_preload",
            "grid_item_motion_escape_and_rewind",
            "shared_grid_equipment_uses_the_selected_rider",
            "host::world::reticle::",
            "hud::ui::scanner::",
            *(["m4c_"] if args.full else []),
        )
        if args.full:
            run("openkart-race-engine", "item_scene_sweep", "desktop_item_playback")
            run(
                "openkart-direct",
                "item_room_transfers",
                "shared_rider_",
                "omitted_box_list",
                "m7_m6_faults",
                "native_client_and_automatic_driver_agree",
            )

        result = json.loads(report.read_text())
        if args.drive:
            race = subprocess.run(
                [
                    "cargo",
                    "run",
                    "--locked",
                    "-p",
                    "openkart-cli",
                    "--bin",
                    "openkart",
                    "--",
                    "--config",
                    str(Path(temp) / "config.yaml"),
                    "run",
                    "--client",
                    str(data),
                    "--story",
                    "sweep",
                    "--headless",
                    "--story-drive",
                    "--ticks",
                    "450",
                ],
                input="\n".join(result["missions"]) + "\n",
                text=True,
                stdout=subprocess.PIPE,
                cwd=ROOT,
                env=env,
                check=True,
            )
            rows = [json.loads(line) for line in race.stdout.splitlines()]
            if [row["mission"] for row in rows] != result["missions"]:
                raise RuntimeError("unexpected mission list in story sweep")
            missing = []
            for row in rows:
                # This course is absent from the CN 3563 release. Preserve its
                # exact diagnostic and reject any new or different failure.
                if (
                    row.get("error")
                    == (
                        "story xyy_1:9:0 requires the missing track model xyy_I01/track.1s"
                    )
                    and row["mission"] == "xyy_1:9:0"
                ):
                    print(f"Unavailable: {row['error']}")
                    missing.append(row["mission"])
                    continue
                items = row.get("run", {}).get("story", {}).get("items", {})
                if not (items.get("cubes") and items.get("model_count")):
                    raise RuntimeError(f"failed to load item race {row}")
            (target / "item-missions.jsonl").write_text(race.stdout)
            print(
                f"{len(rows) - len(missing)}/{len(rows)} story item races loaded and driven"
            )
        output = target / report.name
        report.replace(output)
        print(
            f"{result['levels']} mission configurations, {len(result['items'])} items, "
            f"{result['authoredModelColumns']} model references. Report saved to {output}"
        )


if __name__ == "__main__":
    main()
