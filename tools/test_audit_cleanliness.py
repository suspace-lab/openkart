"""Exercise the strict CLI against an isolated, synthetic workspace."""
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path


class CleanlinessTest(unittest.TestCase):
    def scan(self, files, expected_status, expected_error=""):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "crates").mkdir()
            (root / "tools").mkdir()
            script = shutil.copy(Path(__file__).with_name("audit-cleanliness.py"), root / "tools")
            for name, source in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(source, encoding="utf-8")
            result = subprocess.run(
                [sys.executable, script, "--strict", "--details"],
                capture_output=True, text=True,
            )
            self.assertEqual(result.returncode, expected_status, result.stderr + result.stdout)
            self.assertEqual(result.stderr.strip(), expected_error)
            return result.stdout

    def test_rejects_empty_workspace(self):
        output = self.scan({}, 1, "error: no files were scanned")
        self.assertIn("files scanned: 0\n", output)

    def test_rejects_workspace_containing_only_skipped_files(self):
        output = self.scan({
            "target/generated.rs": "// generated",
            "notes.txt": "an unsupported suffix",
        }, 1, "error: no files were scanned")
        self.assertIn("files scanned: 0\n", output)

    def test_rejects_source_and_capture_traces(self):
        output = self.scan({
            "src/lib.rs": "// update at 0x123abc\n/* abc123..abc456 */",
            "notes.md": "getter0x123abc\nweb" + "kart-retro\nmain/abcd123",
            "tests/fixtures/sample.json": (
                '{"entry":"0x123abc","this":"0x12345678","returnAddress":"0x123456",'
                '"getter":"0x123456","address":"0x123456","runID":"example",'
                '"reportSHA256":"example","path":".local/native-capture/example",'
                '"name":"offline-camera-slots-v2","old":"offline-driving-review-v1"}'
            ),
        }, 1)
        self.assertEqual(output.count(": code-address:"), 8)
        self.assertEqual(output.count(": capture:"), 3)
        self.assertEqual(output.count(": fixture-metadata:"), 2)
        self.assertIn("notes.md:2: private-repo:", output)
        self.assertIn("notes.md:3: private-reference:", output)

    def test_public_releases_link_is_scoped(self):
        org = "sus" + "pace-lab"
        link = f"[Releases](https://github.com/{org}/openkart/releases)"
        self.scan({"README.md": link, "README.zh-CN.md": link}, 0)
        output = self.scan({
            "README.md": f"{link} {org}\n" + link.replace("/openkart/", "/other/"),
            "docs/README.md": link,
        }, 1)
        self.assertEqual(output.count(": private-org:"), 3)

    def test_allows_values_and_report_paths(self):
        self.scan({
            "src/lib.rs": (
                "let tint = 0x123abc; // color 0x123abc\n"
                "let hash = 0x12345678; /* mask 0xffffff */\n"
                'let text = r#"// 0x123abc"#;'
            ),
            "tests/fixtures/sample.json": (
                '{"centerArgb":"0xffaa00aa","mask":"0xffffff","hash":"0x12345678",'
                '"colors":["0x123abc", "0xabcdef"],'
                '"declaredControlWord":"0x7f"}'
            ),
            "reports.md": "/tmp/openkart-track-sweep.json",
        }, 0)


if __name__ == "__main__":
    unittest.main()
