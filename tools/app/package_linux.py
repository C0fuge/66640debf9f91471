#!/usr/bin/env python3
"""Assemble the portable Linux archive from a passed CI snapshot."""

import argparse
import gzip
import hashlib
import io
import json
import os
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile


MAX_ARCHIVE = 256 * 1024 * 1024
BINARY_ARCHIVE = "contact-hub-linux-x86_64.tar.gz"
BINARIES = {"contact-hub": "libexec/contact-hub", "ch": "bin/ch"}
RUNTIME_FILES = (
    "plugins/telegram/plugin.json", "plugins/telegram/pyproject.toml",
    "plugins/telegram/uv.lock", "plugins/telegram/TELETHON-LICENSE",
    "plugins/max/plugin.json", "plugins/max/pyproject.toml", "plugins/max/uv.lock",
    "plugins/max/LICENSE", "plugins/max/THIRD_PARTY_LICENSES.txt",
    "sdk/python/README.md", "sdk/python/pyproject.toml", "sdk/python/uv.lock",
)
PYTHON_SOURCES = (
    "plugins/telegram/telegram_plugin/", "plugins/max/max_plugin/",
    "sdk/python/src/contact_hub_sdk/",
)
RELEASE_FILES = {
    "tools/app/linux/README.md": ("README.md", 0o644),
    "tools/app/linux/install": ("install", 0o755),
    "tools/app/linux/contact-hub": ("bin/contact-hub", 0o755),
    "tools/app/linux/setup-plugins": ("setup-plugins", 0o755),
    "app/src-tauri/icons/icon.png": ("share/contact-hub.png", 0o644),
}


def git(source, *arguments):
    return subprocess.check_output(["git", "-C", source, *arguments])


def release_sources(source, sha):
    """Use Git objects, never the source worktree or its virtual environments."""
    required = {*RUNTIME_FILES, *RELEASE_FILES, "app/src-tauri/Cargo.toml"}
    required.update(prefix + "__init__.py" for prefix in PYTHON_SOURCES)
    paths = sorted(required | set(PYTHON_SOURCES))
    tree = git(source, "ls-tree", "-r", "-z", sha, "--", *paths)
    entries = {}
    for record in tree.split(b"\0"):
        if not record:
            continue
        meta, name = record.split(b"\t", 1)
        path = name.decode("utf-8")
        if path not in required and not (path.startswith(PYTHON_SOURCES) and path.endswith(".py")):
            continue
        mode, kind, oid = meta.split()
        if kind != b"blob" or mode not in {b"100644", b"100755"}:
            raise ValueError(f"Not a regular committed source: {path}")
        entries[path] = oid.decode("ascii")
    if not required <= entries.keys():
        raise ValueError("Verified commit is missing required Linux bundle sources")

    manifest = git(source, "cat-file", "blob", entries.pop("app/src-tauri/Cargo.toml"))
    version = tomllib.loads(manifest.decode("utf-8"))["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[A-Za-z0-9.-]+)?", version, re.ASCII):
        raise ValueError("Expected a concrete Linux release version in the desktop manifest")
    return version, entries


class HashingReader:
    def __init__(self, stream):
        self.stream = stream
        self.digest = hashlib.sha256()

    def read(self, size):
        value = self.stream.read(size)
        self.digest.update(value)
        return value


def add_member(archive, name, size, mode, stream):
    member = tarfile.TarInfo(name)
    member.size = size
    member.mode = mode
    content = HashingReader(stream)
    archive.addfile(member, content)
    return {"size": size, "mode": mode, "sha256": content.digest.hexdigest()}


def add_bytes(archive, name, contents, mode=0o644):
    return add_member(archive, name, len(contents), mode, io.BytesIO(contents))


def copy_binaries(archive, root, rust_zip, expected_sizes):
    files = {}
    with zipfile.ZipFile(rust_zip) as payload:
        archives = [item for item in payload.infolist() if Path(item.filename).name == BINARY_ARCHIVE]
        if len(archives) != 1 or not 0 < archives[0].file_size <= MAX_ARCHIVE:
            raise ValueError("Expected one bounded executable archive in the Rust artifact")
        with payload.open(archives[0]) as stream, tarfile.open(fileobj=stream, mode="r:gz") as binary_tar:
            seen = set()
            for item in binary_tar:
                if (item.name not in BINARIES or item.name in seen or not item.isfile()
                        or item.mode != 0o755 or not 1024 <= item.size <= MAX_ARCHIVE
                        or item.size != expected_sizes.get(item.name)):
                    raise ValueError("Executable archive does not match the verified inventory")
                with binary_tar.extractfile(item) as executable:
                    header = executable.read(64)
                    if (len(header) != 64 or header[:6] != b"\x7fELF\x02\x01"
                            or int.from_bytes(header[16:18], "little") not in (2, 3)
                            or int.from_bytes(header[18:20], "little") != 62):
                        raise ValueError("Expected a Linux x86-64 ELF executable")
                    executable.seek(0)
                    name = BINARIES[item.name]
                    files[name] = add_member(archive, f"{root}/{name}", item.size, 0o755, executable)
                seen.add(item.name)
            if seen != BINARIES.keys():
                raise ValueError("Verified artifact does not contain both executables")
    return files


def build(source, report_path, rust_artifact, output):
    report = json.loads(report_path.read_text(encoding="utf-8"))
    if report.get("schema") != 1 or report.get("status") != "passed":
        raise ValueError("A passing compact CI report is required")
    sha = report["sha"]
    if not re.fullmatch(r"[0-9a-f]{40}", sha) or git(source, "rev-parse", f"{sha}^{{commit}}").strip() != sha.encode():
        raise ValueError("The CI commit must be present in the selected source repository")
    if not report.get("runId") or report.get("failures") or report["artifacts"]["rust"]["errors"]:
        raise ValueError("The report has incomplete CI evidence")
    rust = report["artifacts"]["rust"]
    sizes = {item["name"]: item["bytes"] for item in rust["binaries"] if item["mode"] == "755"}
    if len(rust["binaries"]) != 2 or sizes.keys() != BINARIES.keys():
        raise ValueError("The report must verify both executable files")
    version, sources = release_sources(source, sha)
    root = f"contact-hub-{version}-linux-x86_64"

    with rust_artifact.open("rb") as artifact:
        if (os.fstat(artifact.fileno()).st_size > MAX_ARCHIVE
                or hashlib.file_digest(artifact, "sha256").hexdigest() != rust["zipSha256"]):
            raise ValueError("Rust artifact SHA-256 does not match the CI report")
        artifact.seek(0)
        # Publish only complete output, and never replace an existing filename.
        with tempfile.NamedTemporaryFile(dir=output.parent, prefix=".contact-hub-bundle-") as stage:
            with gzip.GzipFile(filename="", mode="wb", fileobj=stage, mtime=0) as compressed:
                with tarfile.open(fileobj=compressed, mode="w|") as archive:
                    files = copy_binaries(archive, root, artifact, sizes)
                    for path, oid in sorted(sources.items()):
                        name, mode = RELEASE_FILES.get(path, (path, 0o644))
                        files[name] = add_bytes(archive, f"{root}/{name}", git(source, "cat-file", "blob", oid), mode)
                    if sum(item["size"] for item in files.values()) > MAX_ARCHIVE:
                        raise ValueError("Bundle files exceed the installation size limit")
                    metadata = {"version": version, "commit": sha, "ciRun": report["runId"],
                                "rustArtifactSha256": rust["zipSha256"], "installManifest": 1,
                                "files": files}
                    add_bytes(archive, f"{root}/BUILD.json", (json.dumps(metadata, indent=2) + "\n").encode())
            stage.flush()
            os.fsync(stage.fileno())
            os.link(stage.name, output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("source", "report", "rust-artifact", "output"):
        parser.add_argument("--" + flag, type=Path, required=True)
    args = parser.parse_args()
    try:
        build(args.source, args.report, args.rust_artifact, args.output)
    except (OSError, ValueError, TypeError, KeyError, tarfile.TarError, zipfile.BadZipFile,
            subprocess.CalledProcessError) as error:
        parser.exit(1, f"Could not assemble Contact Hub: {error}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
