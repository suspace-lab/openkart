"""Check guide links and generated command coverage against a built CLI."""

import json
import re
import subprocess
import sys
import tomllib
from pathlib import Path
from urllib.parse import unquote, urlsplit

ROOT = Path(__file__).resolve().parents[1]
GUIDES = (
    "README",
    "tutorial/getting-started",
    "tutorial/configuration",
    "tutorial/player-profiles",
    "crates/direct/README",
)
ROOM_FLAGS = ("--local-player", "--connect", "--invite", "--pin", "--rules")


def anchors(page):
    for line in page.read_text(encoding="utf-8").splitlines():
        if line.startswith("#"):
            title = line.strip("# ").lower()
            yield re.sub(r"[^\w -]", "", title).replace(" ", "-")


def local_links(page):
    body = page.read_text(encoding="utf-8")
    for _, raw in re.findall(r"\[([^\]]*)\]\(([^\s)]+)\)", body):
        link = urlsplit(raw)
        if link.scheme or link.netloc:
            continue
        target = page.parent / unquote(link.path) if link.path else page
        yield target.resolve(), unquote(link.fragment), raw


def check_links(page):
    for target, fragment, raw in local_links(page):
        if not target.exists() or (
            fragment and target.suffix == ".md" and fragment not in anchors(target)
        ):
            yield f"{page.relative_to(ROOT)} links to a missing target {raw}"


def check_navigation(pages):
    remaining = set(pages)
    pending = [ROOT / "docs/README.md", ROOT / "docs/README.zh-CN.md"]
    for index in pending:
        if index not in remaining:
            yield f"Missing documentation index: {index.relative_to(ROOT)}"
    while pending:
        page = pending.pop()
        if page in remaining:
            remaining.remove(page)
            pending.extend(target for target, _, _ in local_links(page))
    for page in sorted(remaining):
        yield f"Unreachable from the documentation index: {page.relative_to(ROOT)}"


def check_options(binary):
    for command, allowed in (
        (("run",), ROOM_FLAGS),
        (("session",), ("--local-player",)),
        (("share", "make"), ()),
    ):
        help_text = subprocess.check_output([binary, *command, "--help"], text=True)
        options = set(re.findall(r"^\s+(--[\w-]+)", help_text, re.MULTILINE))
        if ("--dry-run" in options) != (command == ("run",)):
            yield f"Check --dry-run visibility in {' '.join(command)} --help"
        for flag in ROOM_FLAGS:
            if (flag in options) != (flag in allowed):
                yield f"Check {flag} visibility in {' '.join(command)} --help"

    reference = (ROOT / "docs/cli/commands.md").read_text(encoding="utf-8")
    sections = reference.split("\n## ")[1:]
    commands = json.loads(subprocess.check_output([binary, "schema"]))["commands"]
    expected = {"openkart " + cmd["path"].replace(".", " ") for cmd in commands}
    names = [section.splitlines()[0].strip("`") for section in sections]
    if len(names) != len(expected) or set(names) != expected:
        yield f"Check generated command headings: {expected ^ set(names)}"
    for name, section in zip(names, sections):
        if f"**Usage:** `{name} " not in section and f"**Usage:** `{name}`" not in section:
            yield f"Incorrect usage for {name}"
        path = ".".join(name.split()[1:])
        schema = json.loads(subprocess.check_output([binary, "schema", "--command", path]))
        flags = {flag["name"] for flag in schema["flags"] if flag["name"].startswith("--")}
        documented = set(re.findall(r"^\* `(--[\w-]+)", section, re.MULTILINE))
        if flags != documented:
            yield f"Check generated options for {name}: {flags ^ documented}"


def check_workspace():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        workspace = tomllib.load(manifest)["workspace"]
    expected = workspace["package"]["rust-version"]
    for name in (
        "README.md",
        "README.zh-CN.md",
        "docs/development.md",
        "tutorial/getting-started.md",
        "tutorial/getting-started.zh-CN.md",
    ):
        versions = re.findall(r"Rust (1\.\d+)\b", (ROOT / name).read_text(encoding="utf-8"))
        if not versions or set(versions) != {expected}:
            yield f"Check the Rust build requirement in {name} against {expected}"
    members = workspace["members"]
    names = set()
    for member in members:
        with (ROOT / member / "Cargo.toml").open("rb") as manifest:
            names.add(tomllib.load(manifest)["package"]["name"])
    for name in ("README.md", "README.zh-CN.md", "docs/architecture.md"):
        text = (ROOT / name).read_text(encoding="utf-8")
        documented = set(
            re.findall(r"^\| (?:`crates/[^|]+\| )?`(openkart-[a-z-]+)` \|", text, re.M)
        )
        for package in sorted(names ^ documented):
            yield f"Check the workspace entry for {package} in {name}"


def main(binary):
    pages = [ROOT / f"{name}{suffix}" for name in GUIDES for suffix in (".md", ".zh-CN.md")]
    docs = sorted((ROOT / "docs").rglob("*.md"))
    pages.extend(docs)
    pages.extend((ROOT / "crates/cli/skills/openkart").rglob("*.md"))
    errors = [error for page in pages for error in check_links(page)]
    errors.extend(check_navigation(docs))
    errors.extend(check_options(binary))
    errors.extend(check_workspace())
    if errors:
        raise SystemExit("\n".join(errors))
    print(f"Checked {len(pages)} guides, command coverage and {len(ROOM_FLAGS)} race options.")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python3 tools/check-docs.py PATH_TO_OPENKART")
    main(sys.argv[1])
