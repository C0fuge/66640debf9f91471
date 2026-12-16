"""Verify binary identity and exercise both real plugin handshakes offline."""

import hashlib
import json
from pathlib import Path
import sys
import tarfile
import tempfile
import zipfile


appdir, report_path, rust_artifact = map(Path, sys.argv[1:])
report = json.loads(report_path.read_text(encoding="utf-8"))
build = json.loads((appdir / "BUILD.json").read_text(encoding="utf-8"))
assert build["commit"] == report["sha"] and build["ciRun"] == report["runId"]
with rust_artifact.open("rb") as stream:
    assert hashlib.file_digest(stream, "sha256").hexdigest() == build["rustArtifactSha256"]
with zipfile.ZipFile(rust_artifact) as payload:
    (member,) = [item for item in payload.infolist()
                 if Path(item.filename).name == "contact-hub-linux-x86_64.tar.gz"]
    with payload.open(member) as stream, tarfile.open(fileobj=stream, mode="r:gz") as archive:
        for name, path in {"contact-hub": "libexec/contact-hub", "ch": "bin/ch"}.items():
            with archive.extractfile(name) as original, (appdir / path).open("rb") as packaged:
                assert hashlib.file_digest(original, "sha256").digest() == hashlib.file_digest(packaged, "sha256").digest()

sys.path.append(str(appdir / "sdk/python/src"))
from contact_hub_sdk.testing import FakeCore

for plugin in ("telegram", "max"):
    directory = appdir / "plugins" / plugin
    manifest = json.loads((directory / "plugin.json").read_text(encoding="utf-8"))
    with tempfile.TemporaryDirectory(prefix=f"ch-{plugin}-appimage-") as data:
        with FakeCore(manifest["entry"], plugin_dir=directory, tmp=data) as core:
            assert core.initialize()["plugin_version"] == manifest["version"]
            assert core.shutdown() == 0
