#!/usr/bin/env python3
"""Scan repository text files for source-cleanliness findings.

Findings cover:
  * code addresses, hexadecimal call chains, struct offsets and capture metadata,
  * leftover browser/script-runtime rewrite vocabulary,
  * private repository identifiers,
  * CJK characters in non-test production Rust code (three format-required
    surface tokens in the road/collision modules are allowlisted).

Use --details for file and line locations. --strict exits non-zero when any
finding remains or no files were scanned.
"""
import argparse
import os
import re
import sys
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SKIP_DIRS = {".git", "target", "__pycache__", "node_modules", ".venv", "venv"}
SCAN_SUFFIXES = {".rs", ".toml", ".md", ".yml", ".yaml", ".json"}

HEX_CHAIN = re.compile(r"[0-9A-Fa-f]{6,8}\s*->")
STRUCT_OFFSET = re.compile(r"\+0x[0-9A-Fa-f]+", re.IGNORECASE)
RESIDUE = re.compile(
    r"(?<![A-Za-z0-9_])(?:"
    r"js_num|js_number|js_whitespace|"
    r"DataView|WebGPU|wasm-bindgen|wasm_bindgen|OPT-DEFERRED|"
    r"web_position|replay_network|"
    r"Invalid canvas CSS|parity fixtures?"
    r")(?![A-Za-z0-9_])",
    re.IGNORECASE,
)
# Split the private identifier so the scanner text never repeats it verbatim.
PRIVATE_ORG = re.compile(r"sus" + r"pace[-]" + r"lab", re.IGNORECASE)
PUBLIC_RELEASES = re.compile(r"\]\(https://github\.com/(sus" + r"pace-lab)/openkart/releases\)")
PUBLIC_INSTALLERS = re.compile(
    r"https://raw\.githubusercontent\.com/(sus" + r"pace-lab)/openkart/main/install\.(?:sh|ps1)\b"
)
PRIVATE_REPO = re.compile(r"(?:web" + r"kart[-_]retro|kart[-_]study)\b", re.I)
PRIVATE_REFERENCE = re.compile(
    r"\b(?:main/|web\s+`|web adoption from |web migration points at `)[a-f0-9]{7,40}\b"
    r"|\b(?:web-host|engine)/src/[\w/.-]+\.ts\b"
    r"|\bengine/resources/src/parameters/[\w.-]+\.json\b",
    re.I,
)
CAPTURE = re.compile(
    r"\.local[/\\]+native[-_]capture\b|\boffline[-_](?:camera[-_]slots|driving[-_]review)[-_]v\d+\b",
    re.I,
)
FIXTURE_METADATA = re.compile(
    r'"(?:run[-_]?id|(?:source(?:Exe|Report)?|compatibilityExe|analysisArtifact|'
    r'artifact|runtime|survey|manifest|report|geometrySource|capture)SHA256|'
    r'sourceCommit|sourceHashes|offlineWidthReview|objectWrites|instructionLimit)"\s*:'
    r'|"report"\s*:\s*\{[^{}]*"sha256"\s*:'
    r'|"hex"\s*:\s*"[a-f0-9]{32,}"|"[a-f0-9]{40}:(?:src|engine|web-host)/',
    re.I,
)
ADDRESS = re.compile(
    r"0x[0-9a-f]{5,16}\b|\b(?=[0-9.]*[a-f])[0-9a-f]{6,8}\.\.[0-9a-f]{6,8}\b",
    re.I,
)
NUMERIC_CONTEXT = re.compile(
    r"(?:colou?rs?|tints?|[ab]?rgb[ab]?s?|masks?|hash(?:es)?|checksum|crc32|fnv|bits?|flags?)\b",
    re.I,
)
NUMERIC_ARRAY = re.compile(
    r'"[\w-]*(?:colors?|colours?|tints?|[ab]?rgb[ab]?s?|masks?|hashes|flags)"\s*:\s*'
    r'\[(?:[\s,]|"0x[a-f0-9]+")+\]',
    re.I,
)


def address_findings(text, offset=0):
    for match in ADDRESS.finditer(text):
        # Restrict context to this field/comment, even in minified JSON.
        start = max(text.rfind(separator, 0, match.start()) for separator in ("\n", ",", "{"))
        if not NUMERIC_CONTEXT.search(text[start + 1:match.start()]):
            yield (offset + match.start(), "code-address", match.group())


CJK_RANGES = (
    (0x2E80, 0x2FFF),
    (0x3000, 0x303F),
    (0x3040, 0x30FF),
    (0x3100, 0x312F),
    (0x3130, 0x318F),
    (0x31F0, 0x31FF),
    (0x3200, 0x32FF),
    (0x3400, 0x4DBF),
    (0x4E00, 0x9FFF),
    (0xAC00, 0xD7AF),
    (0xF900, 0xFAFF),
    (0xFF00, 0xFFEF),
)
CJK_RUN = re.compile(
    "[" + "".join(f"\\u{low:04x}-\\u{high:04x}" for low, high in CJK_RANGES) + "]+"
)
ALLOWED_CJK_FILES = {
    "crates/resources/src/road.rs",
    "crates/resources/src/track_summary/collision.rs",
}
ALLOWED_SURFACE_TOKENS = ("리셋", "점프", "촋")
CFG_TEST = re.compile(r"#\s*\[\s*cfg\s*\(\s*test\s*\)\s*\]")


def line_number(source, offset):
    return source.count("\n", 0, offset) + 1


def mask_rust_source(source, comments):
    """Blank comments and literals so brace and attribute scanning is safe."""
    chars = list(source)
    length = len(source)
    i = 0

    def blank(start, end):
        for index in range(start, min(end, length)):
            if chars[index] != "\n":
                chars[index] = " "

    while i < length:
        char = source[i]
        if char == "/" and i + 1 < length and source[i + 1] == "/":
            end = source.find("\n", i + 2)
            end = length if end < 0 else end
            comments.append((i, end))
            blank(i, end)
            i = end
            continue
        if char == "/" and i + 1 < length and source[i + 1] == "*":
            depth = 1
            end = i + 2
            while end < length and depth:
                if source.startswith("/*", end):
                    depth += 1
                    end += 2
                elif source.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
            comments.append((i, end))
            blank(i, end)
            i = end
            continue
        if char in "rbc" and (i == 0 or not (source[i - 1].isalnum() or source[i - 1] == "_")):
            raw_at = i
            if char in "bc" and i + 1 < length and source[i + 1] == "r":
                raw_at = i + 1
            if source[raw_at] == "r" and raw_at + 1 < length and source[raw_at + 1] in '"#':
                hashes = 0
                cursor = raw_at + 1
                while cursor < length and source[cursor] == "#":
                    hashes += 1
                    cursor += 1
                if cursor < length and source[cursor] == '"':
                    closing = '"' + "#" * hashes
                    end = source.find(closing, cursor + 1)
                    end = length if end < 0 else end + len(closing)
                    blank(i, end)
                    i = end
                    continue
        if char == '"':
            end = i + 1
            while end < length:
                if source[end] == "\\":
                    end += 2
                elif source[end] == '"':
                    end += 1
                    break
                else:
                    end += 1
            blank(i, end)
            i = end
            continue
        if char == "'":
            if i + 1 < length and source[i + 1] == "\\":
                end = i + 2
                while end < length and source[end] != "'":
                    end += 1
                if end < length:
                    end += 1
                blank(i, end)
                i = end
                continue
            if i + 2 < length and source[i + 1] != "\n" and source[i + 2] == "'":
                blank(i, i + 3)
                i += 3
                continue
        i += 1
    return "".join(chars)


def test_ranges(masked):
    """Return [start, end) ranges of inline `#[cfg(test)]` items."""
    ranges = []
    for match in CFG_TEST.finditer(masked):
        cursor = match.end()
        while cursor < len(masked) and masked[cursor].isspace():
            cursor += 1
        brace = masked.find("{", cursor)
        semi = masked.find(";", cursor)
        if semi >= 0 and (brace < 0 or semi < brace):
            ranges.append((match.start(), semi + 1))
            continue
        if brace < 0:
            ranges.append((match.start(), len(masked)))
            continue
        depth = 0
        end = brace
        while end < len(masked):
            if masked[end] == "{":
                depth += 1
            elif masked[end] == "}":
                depth -= 1
                if depth == 0:
                    end += 1
                    break
            end += 1
        ranges.append((match.start(), end))
    merged = []
    for start, end in sorted(ranges):
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(merged[-1][1], end))
        else:
            merged.append((start, end))
    return merged


def is_test_path(relative):
    parts = [part.lower() for part in relative.parts]
    if any(part in {"tests", "test", "benches"} for part in parts):
        return True
    name = relative.name.lower()
    return (
        name == "tests.rs"
        or name.endswith("_tests.rs")
        or name.endswith("_test.rs")
        or name.endswith(".test.rs")
    )


def without_ranges(source, ranges):
    if not ranges:
        return source
    chars = list(source)
    for start, end in ranges:
        for index in range(max(0, start), min(len(chars), end)):
            if chars[index] != "\n":
                chars[index] = " "
    return "".join(chars)


def findings(relative, source):
    text_findings = []
    patterns = [
        (HEX_CHAIN, "hex-chain"),
        (STRUCT_OFFSET, "struct-offset"),
        (RESIDUE, "residue"),
        (PRIVATE_ORG, "private-org"),
        (PRIVATE_REPO, "private-repo"),
        (PRIVATE_REFERENCE, "private-reference"),
        (CAPTURE, "capture"),
    ]
    suffix = relative.suffix.lower()
    if suffix == ".json" and ("fixtures" in relative.parts or is_test_path(relative)):
        patterns.append((FIXTURE_METADATA, "fixture-metadata"))
    if suffix == ".rs":
        comments = []
        masked = mask_rust_source(source, comments)
        for start, end in comments:
            text_findings.extend(address_findings(source[start:end], start))
    elif suffix in {".md", ".json"}:
        # Preserve offsets when skipping arrays of literal colors, masks or hashes.
        prose = source
        if suffix == ".json":
            prose = NUMERIC_ARRAY.sub(lambda m: " " * len(m.group()), source)
        text_findings.extend(address_findings(prose))
    # Only the public Releases and installer destinations in the root READMEs are exempt.
    public_org_offsets = set()
    if relative.as_posix() in {"README.md", "README.zh-CN.md"}:
        public_org_offsets = {link.start(1) for link in PUBLIC_RELEASES.finditer(source)}
        public_org_offsets.update(link.start(1) for link in PUBLIC_INSTALLERS.finditer(source))
    for pattern, label in patterns:
        for match in pattern.finditer(source):
            if pattern is PRIVATE_ORG and match.start() in public_org_offsets:
                continue
            text_findings.append(
                (match.start(), label, " ".join(match.group().split()))
            )
    if relative.suffix.lower() == ".rs" and not is_test_path(relative):
        checked = source
        if relative.as_posix() in ALLOWED_CJK_FILES:
            for token in ALLOWED_SURFACE_TOKENS:
                checked = checked.replace(token, " " * len(token))
        checked = without_ranges(checked, test_ranges(masked))
        for match in CJK_RUN.finditer(checked):
            text_findings.append(
                (match.start(), "cjk", match.group()[:48])
            )
    text_findings.sort(key=lambda item: (item[0], item[1]))
    return text_findings


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--details", action="store_true")
    parser.add_argument(
        "--strict", action="store_true", help="exit 1 when findings remain or no files were scanned"
    )
    args = parser.parse_args()

    counts = Counter()
    for crate in sorted((ROOT / "crates").iterdir()):
        if (crate / "Cargo.toml").is_file():
            counts[crate.name] = 0
    counts["workspace"] = 0
    scanned_files = 0

    for directory, dirs, files in os.walk(ROOT):
        dirs[:] = sorted(directory_name for directory_name in dirs if directory_name not in SKIP_DIRS)
        for name in sorted(files):
            path = Path(directory) / name
            if path.is_symlink() or path.suffix.lower() not in SCAN_SUFFIXES:
                continue
            relative = path.relative_to(ROOT)
            try:
                source = path.read_text(encoding="utf-8")
            except (UnicodeDecodeError, OSError):
                continue
            scanned_files += 1
            bucket = (
                relative.parts[1]
                if len(relative.parts) > 2 and relative.parts[0] == "crates"
                else "workspace"
            )
            for offset, label, text in findings(relative, source):
                counts[bucket] += 1
                if args.details:
                    print(f"{relative.as_posix()}:{line_number(source, offset)}: {label}: {text}")
    for bucket, count in sorted(counts.items()):
        print(f"{bucket}: {count}")
    print(f"files scanned: {scanned_files}")
    total = sum(counts.values())
    print(f"total: {total}")
    if args.strict and scanned_files == 0:
        print("error: no files were scanned", file=sys.stderr)
        return 1
    return int(args.strict and total > 0)


if __name__ == "__main__":
    raise SystemExit(main())
