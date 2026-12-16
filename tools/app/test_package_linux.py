"""Synthetic packaging and fresh-prefix launch checks. No plugin imports."""

import hashlib
import io
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
import zipfile

import package_appimage
import package_linux as bundle


class LinuxBundle(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="ch-bundle-test-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.source = self.root / "source"
        self.source.mkdir()
        self.git("init", "-q", "--template=")
        for path in bundle.RUNTIME_FILES:
            self.write_source(path, b"committed fixture\n")
        for prefix in bundle.PYTHON_SOURCES:
            self.write_source(prefix + "__init__.py", b"# committed fixture\n")
        for path in bundle.RELEASE_FILES:
            self.write_source(path, (Path(__file__).resolve().parents[2] / path).read_bytes())
        self.write_source("app/src-tauri/Cargo.toml", b'[package]\nversion = "1.2.3"\n')
        self.git("add", ".")
        self.git("-c", "user.name=Bundle Test", "-c", "user.email=test@example.invalid",
                 "-c", "commit.gpgsign=false", "commit", "-qm", "Verified fixture")
        self.sha = self.git("rev-parse", "HEAD").decode().strip()

        self.rust_zip = self.root / "rust.zip"
        binaries = io.BytesIO()
        with tarfile.open(fileobj=binaries, mode="w:gz") as archive:
            for name in bundle.BINARIES:
                content = bytearray(1024)
                content[:6] = b"\x7fELF\x02\x01"
                content[16:20] = b"\x03\x00\x3e\x00"
                bundle.add_bytes(archive, name, content, 0o755)
        with zipfile.ZipFile(self.rust_zip, "w") as archive:
            archive.writestr(bundle.BINARY_ARCHIVE, binaries.getvalue())
        self.report = self.root / "report.json"
        self.evidence = {"schema": 1, "status": "passed", "runId": 42, "sha": self.sha,
                         "artifacts": {"rust": {
                             "errors": [], "zipSha256": hashlib.sha256(self.rust_zip.read_bytes()).hexdigest(),
                             "binaries": [{"name": name, "mode": "755", "bytes": 1024}
                                          for name in bundle.BINARIES]}}}
        self.write_report()
        self.output = self.root / "bundle.tar.gz"

    def git(self, *args):
        environment = dict(os.environ, GIT_CONFIG_GLOBAL=os.devnull, GIT_CONFIG_NOSYSTEM="1")
        return subprocess.check_output(["git", "-C", self.source, *args], env=environment)

    def write_source(self, path, content):
        file = self.source / path
        file.parent.mkdir(parents=True, exist_ok=True)
        file.write_bytes(content)

    def write_report(self):
        self.report.write_text(json.dumps(self.evidence), encoding="utf-8")

    def package(self):
        bundle.build(self.source, self.report, self.rust_zip, self.output)

    def test_exact_verified_archive_ignores_worktree_and_no_clobber(self):
        self.write_source("plugins/telegram/uv.lock", b"uncommitted edit")
        self.write_source("plugins/telegram/.venv/bin/python", b"local virtual environment")
        self.write_source("plugins/telegram/telegram_plugin/ignored_session.py", b"untracked")
        self.package()
        original = self.output.read_bytes()
        with tarfile.open(self.output) as archive:
            root = "contact-hub-1.2.3-linux-x86_64/"
            self.assertEqual(archive.getmember(root + "bin/contact-hub").mode, 0o755)
            self.assertEqual(archive.getmember(root + "libexec/contact-hub").mode, 0o755)
            self.assertEqual(archive.getmember(root + "install").mode, 0o755)
            self.assertEqual(archive.getmember(root + "share/contact-hub.png").mode, 0o644)
            self.assertEqual(archive.extractfile(root + "plugins/telegram/uv.lock").read(),
                             b"committed fixture\n")
            build = json.load(archive.extractfile(root + "BUILD.json"))
            self.assertEqual(build["commit"], self.sha)
            self.assertEqual(build["installManifest"], 1)
            self.assertEqual(set(build["files"]), {name.removeprefix(root) for name in archive.getnames()}
                                                    - {"BUILD.json"})
            for name, metadata in build["files"].items():
                member = archive.getmember(root + name)
                self.assertEqual(metadata, {"size": member.size, "mode": member.mode,
                                             "sha256": hashlib.sha256(archive.extractfile(member).read()).hexdigest()})
            self.assertFalse(any(".venv" in path or "ignored_session" in path for path in archive.getnames()))
        with self.assertRaises(FileExistsError):
            self.package()
        self.assertEqual(self.output.read_bytes(), original)

    def test_failed_or_mismatched_ci_cannot_produce_a_bundle(self):
        self.evidence["status"] = "failed"
        self.write_report()
        with self.assertRaisesRegex(ValueError, "passing"):
            self.package()
        self.evidence["status"] = "passed"
        self.evidence["artifacts"]["rust"]["zipSha256"] = "0" * 64
        self.write_report()
        with self.assertRaisesRegex(ValueError, "SHA-256"):
            self.package()
        self.assertFalse(self.output.exists())

    def test_appimage_stages_the_same_verified_binaries_and_committed_plugins(self):
        self.write_source("plugins/telegram/uv.lock", b"uncommitted edit")
        self.package()
        appdir, version = package_appimage.stage_bundle(self.source, self.report, self.rust_zip, self.root)
        metadata = json.loads((appdir / "BUILD.json").read_text())
        with tarfile.open(self.output) as archive:
            root = "contact-hub-1.2.3-linux-x86_64/"
            for path in bundle.BINARIES.values():
                self.assertEqual((appdir / path).read_bytes(), archive.extractfile(root + path).read())
        self.assertEqual((appdir / "plugins/telegram/uv.lock").read_bytes(), b"committed fixture\n")
        self.assertEqual(metadata["commit"], self.sha)
        self.assertEqual(version, "1.2.3")
        self.assertEqual(metadata["ciRun"], 42)
        self.assertEqual(metadata["rustArtifactSha256"], self.evidence["artifacts"]["rust"]["zipSha256"])
        self.assertEqual(metadata["appImageManifest"], 1)
        self.assertTrue(package_appimage.TARBALL_ONLY.isdisjoint(metadata["files"]))
        self.assertTrue(all(not (appdir / name).exists() for name in package_appimage.TARBALL_ONLY))

    def test_setup_and_launcher_use_bundle_paths_from_another_cwd(self):
        self.package()
        prefix = self.root / "extracted"
        with tarfile.open(self.output) as archive:
            archive.extractall(prefix, filter="data")
        prefix = next(prefix.iterdir())
        # Substitute inert shell programs for uv and the synthetic ELF fixture.
        stub_dir = self.root / "stub-bin"
        stub_dir.mkdir()
        uv = stub_dir / "uv"
        uv.write_text('#!/bin/sh\nset -eu\nprintf "%s\\n" "$PWD" "$*" >> "$CH_BUNDLE_TEST_LOG"\n'
                      'mkdir -p "$UV_PROJECT_ENVIRONMENT/bin"\n'
                      'touch "$UV_PROJECT_ENVIRONMENT/bin/python"\n'
                      'chmod 700 "$UV_PROJECT_ENVIRONMENT/bin/python"\n', encoding="utf-8")
        uv.chmod(0o700)
        log = self.root / "uv.log"
        env = dict(os.environ, PATH=f"{stub_dir}:{os.environ['PATH']}", CH_BUNDLE_TEST_LOG=str(log))
        subprocess.run([prefix / "setup-plugins", "/test/python"], cwd=self.root, env=env, check=True)
        lines = log.read_text().splitlines()
        for index, plugin in enumerate(("telegram", "max")):
            self.assertEqual(lines[2 * index], str(prefix / "plugins" / plugin))
            self.assertEqual(lines[2 * index + 1], "sync --locked --no-dev --python /test/python "
                                                    "--no-python-downloads --no-cache --no-config")
        result = subprocess.run([prefix / "setup-plugins"], cwd=self.root, env=env, capture_output=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(log.read_text().splitlines(), lines)

        binary = prefix / "libexec/contact-hub"
        binary.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n', encoding="utf-8")
        result = subprocess.check_output([prefix / "bin/contact-hub", "--start-minimized"],
                                         cwd=self.root, text=True)
        self.assertEqual(result.splitlines(), ["--plugins-dir", str(prefix / "plugins"),
                                               "--start-minimized"])


if __name__ == "__main__":
    unittest.main()
