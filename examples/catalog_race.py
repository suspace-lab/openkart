"""Look up an exact setup, plan it and simulate 300 ticks. Python 3.9+, stdlib only."""

import argparse
import json
import os
import shlex
import subprocess
import sys


def trace(argv, payload):
    # Print a replayable pipeline, but never feed its text to a shell.
    if os.name == "nt":
        def quote(value):
            return "'" + value.replace("'", "''") + "'"

        command = "& " + " ".join(map(quote, argv))
        if payload is not None:
            command = quote(payload) + " | " + command
    else:
        command = shlex.join(argv)
        if payload is not None:
            command = shlex.join(["printf", "%s", payload]) + " | " + command
    print(command, file=sys.stderr, flush=True)


def api(binary, *args, document=None):
    argv = [binary, "api", *args]
    payload = None
    if document is not None:
        argv += ["--input", "-"]
        payload = json.dumps(document, separators=(",", ":"))
    trace(argv, payload)
    result = subprocess.run(argv, input=payload, capture_output=True, encoding="utf-8")
    if result.returncode:
        try:
            error = json.loads(result.stderr)
            print(error["code"], error.get("field") or "", error["message"], file=sys.stderr)
        except (ValueError, KeyError, TypeError):
            print(result.stderr, file=sys.stderr)
        raise SystemExit(result.returncode)
    return json.loads(result.stdout)


def lookup(binary, pack, kind, query, revision):
    # Menu numbers are local to the unfiltered list. Join pages and select by ID.
    offset = 0
    items = []
    while offset is not None:
        page = api(binary, "catalog", "list", *pack, "--kind", kind,
                   "--search=" + query, "--offset", str(offset))
        if page["catalogRevision"] != revision:
            raise SystemExit("Catalog changed. Restart the query.")
        for item in page["items"]:
            if item["id"] == query:
                return item["id"]
            items.append(item)
        offset = page["nextOffset"]

    exact = [item for item in items if item["match"] in ("exactId", "exactName")]
    choices = exact or items
    if len(choices) != 1 or choices[0].get("candidateReason"):
        ids = ", ".join(item["id"] for item in choices[:8]) or "(no matches)"
        raise SystemExit(f"{kind}: supply an exact ID for {query!r}. Candidates: {ids}")
    return choices[0]["id"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", default="openkart")
    parser.add_argument("--client", required=True)
    parser.add_argument("--region", required=True, choices=["cn", "kr", "tw", "en", "zz"])
    parser.add_argument("--track", required=True)
    parser.add_argument("--kart", required=True)
    parser.add_argument("--kart-item-id", type=int, help="Row for a model with multiple variants")
    parser.add_argument("--character", required=True)
    parser.add_argument("--speed", help="Exact pack speed grade (defaults to defaultSpeed)")
    args = parser.parse_args()
    pack = ["--client", args.client, "--region", args.region]
    info = api(args.binary, "catalog", "pack", *pack)
    revision = info["catalogRevision"]
    speed = args.speed if args.speed is not None else info["defaultSpeed"]
    if not info["speeds"]:
        raise SystemExit("This pack has no speed grades.")
    if speed not in info["speeds"]:
        raise SystemExit(f"Choose --speed from: {', '.join(info['speeds'])}")
    spec = {"schema": "openkart.race-spec/1", "speed": speed}
    for key in ("track", "kart", "character"):
        spec[key + "Id"] = lookup(
            args.binary, pack, key + "s", getattr(args, key), revision)
    if args.kart_item_id is not None:
        spec["kartItemId"] = args.kart_item_id
    plan = api(args.binary, "race", "plan", *pack, document=spec)
    if plan["catalogRevision"] != revision:
        raise SystemExit("Catalog changed. Rebuild the plan.")
    result = api(args.binary, "race", "simulate", "--client", args.client,
                 "--ticks", "300", document=plan)
    print(json.dumps({"resolved": plan["resolved"], "result": result}))


if __name__ == "__main__":
    try:
        main()
    except OSError as error:
        sys.exit(str(error))
