import hashlib
import json
import pathlib
import subprocess
import tempfile
import unittest

import release_manifest as manifest


class ManifestTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = pathlib.Path(self.tmp.name)
        self.script = str(pathlib.Path(manifest.__file__).resolve())
        def git(*args):
            subprocess.run(["git", "-c", "user.name=Test", "-c", "user.email=test@example.invalid",
                            "-c", "commit.gpgSign=false", "-c", "tag.gpgSign=false", *args],
                           cwd=self.root, check=True, capture_output=True)
        self.git = git
        git("init", "-q")
        git("commit", "--allow-empty", "-qm", "release fixture")
        git("tag", "v1.0.0")
        lines = []
        for name in manifest.ARCHIVES:
            data = name.encode()
            (self.root / name).write_bytes(data)
            lines.append(f"{hashlib.sha256(data).hexdigest()}  {name}\n")
        (self.root / "SHA256SUMS").write_text("".join(lines))
        self.run_tool("create")

    def run_tool(self, operation, success=True, *, candidate=False):
        import sys
        result = subprocess.run([sys.executable, self.script, operation, "v1.0.0", ".", "RELEASE.json",
                                 *(["--candidate"] if candidate else [])],
                                cwd=self.root, capture_output=True, text=True)
        self.assertEqual(result.returncode == 0, success, result.stderr)

    def test_clean(self):
        self.run_tool("check")

    def test_candidate_requires_exact_head_and_is_never_a_release(self):
        cargo = self.root / "Cargo.toml"
        cargo.write_text('[package]\nversion = "1.0.0"\n')
        self.run_tool("check", False, candidate=True)
        self.git("tag", "-d", "v1.0.0")
        self.run_tool("create", candidate=True)
        self.run_tool("check", candidate=True)
        self.git("tag", "v1.0.0")
        self.run_tool("check", False)
        cargo.write_text('[package]\nversion = "1.1.0"\n')
        self.run_tool("create", False, candidate=True)
        cargo.write_text('[package]\nversion = "1.0.0"\n')
        self.git("commit", "--allow-empty", "-qm", "different source")
        self.run_tool("check", False, candidate=True)

    def test_modified_archive(self):
        (self.root / manifest.ARCHIVES[0]).write_bytes(b"changed")
        self.run_tool("check", False)

    def test_missing_archive(self):
        (self.root / manifest.ARCHIVES[1]).unlink()
        self.run_tool("check", False)

    def test_checksum_list_with_extra_file(self):
        with (self.root / "SHA256SUMS").open("a") as out:
            out.write("0" * 64 + "  extra\n")
        self.run_tool("check", False)

    def test_changed_tag(self):
        self.git("commit", "--allow-empty", "-qm", "different source")
        self.git("tag", "-f", "v1.0.0")
        self.run_tool("check", False)

    def test_wrong_manifest(self):
        p = self.root / "RELEASE.json"
        data = json.loads(p.read_bytes())
        data["tag"] = "v2.0.0"
        p.write_text(json.dumps(data))
        self.run_tool("check", False)


if __name__ == "__main__":
    unittest.main()
