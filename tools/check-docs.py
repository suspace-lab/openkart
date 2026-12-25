"""Check local links and the documented race entry points against a built CLI."""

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
    "crates/direct/README",
    "docs/multiplayer",
    "docs/roadmap",
    "docs/public-api",
)
REFERENCES = ("docs/architecture.md", "docs/cli-reference.md", "docs/development.md")
ROOM_FLAGS = ("--local-player", "--connect", "--invite", "--pin", "--rules")


def anchors(page):
    for line in page.read_text(encoding="utf-8").splitlines():
        if line.startswith("#"):
            title = line.strip("# ").lower()
            yield re.sub(r"[^\w -]", "", title).replace(" ", "-")


def check_links(page):
    body = page.read_text(encoding="utf-8")
    for _, raw in re.findall(r"\[([^\]]*)\]\(([^\s)]+)\)", body):
        link = urlsplit(raw)
        if link.scheme or link.netloc:
            continue
        target = page.parent / unquote(link.path) if link.path else page
        fragment = unquote(link.fragment)
        if not target.exists() or (
            fragment and target.suffix == ".md" and fragment not in anchors(target)
        ):
            yield f"{page.relative_to(ROOT)} links to a missing target {raw}"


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

    reference = (ROOT / "docs/cli-reference.md").read_text(encoding="utf-8")
    run_section = reference.split("## `openkart run`", 1)[1].split("\n## ", 1)[0]
    for flag in ROOM_FLAGS:
        row = re.compile(rf"^\| `{flag}(?: |`)", re.MULTILINE)
        if not row.search(run_section) or len(row.findall(reference)) != 1:
            yield f"Expected one option row under openkart run for {flag}"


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
    pages.extend(ROOT / name for name in REFERENCES)
    errors = [error for page in pages for error in check_links(page)]
    errors.extend(check_options(binary))
    errors.extend(check_workspace())
    if errors:
        raise SystemExit("\n".join(errors))
    print(f"Checked {len(pages)} guides and {len(ROOM_FLAGS)} race options.")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: python3 tools/check-docs.py PATH_TO_OPENKART")
    main(sys.argv[1])
