#!/usr/bin/env python3
"""Build an x86-64 AppImage from verified Linux binaries and locked plugins."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tarfile
import tempfile
from urllib.request import urlopen
import zipfile

import package_linux


RECIPE = Path(__file__).resolve().with_name("appimage")
PYTHON = "python/bin/python3.13"
PLUGINS = {"telegram": "telegram_plugin", "max": "max_plugin"}
# Digests are from the respective versioned upstream release assets.
ASSETS = {
    "python.tar.gz": (
        "astral-sh/python-build-standalone/releases/download/20261211/"
        "cpython-3.13.18%2B20261211-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz",
        "611aa9224aa2888f72cb561e68938a16fd6fdfef92a2bbdaee439adf54b61dca", 31647880,
    ),
    "uv.tar.gz": (
        "astral-sh/uv/releases/download/0.13.9/uv-x86_64-unknown-linux-gnu.tar.gz",
        "a7fbaff2b9a271d85c1bdb540941090fd1ce011797b4abeb48e4dcd39c2471d5", 17068176,
    ),
    "appimagetool.AppImage": (
        "AppImage/appimagetool/releases/download/1.9.1/appimagetool-x86_64.AppImage",
        "ed4ce84f0d9caff66f50bcca6ff6f35aae54ce8135408b3fa33abfc3cb384eb0", 15092216,
    ),
    "runtime-x86_64": (
        "AppImage/type2-runtime/releases/download/20251108/runtime-x86_64",
        "2fca8b443c92510f1483a883f60061ad09b46b978b2631c807cd873a47ec260d", 944632,
    ),
}
TARBALL_ONLY = {"README.md", "install", "setup-plugins", "bin/contact-hub"}


def fetch(directory, name):
    url, expected_digest, expected_size = ASSETS[name]
    target = directory / name
    digest = hashlib.sha256()
    remaining = expected_size
    with urlopen(f"https://github.com/{url}", timeout=40) as response, target.open("xb") as output:
        while remaining and (chunk := response.read(min(remaining, 1024 * 1024))):
            output.write(chunk)
            digest.update(chunk)
            remaining -= len(chunk)
        if remaining or response.read(1) or digest.hexdigest() != expected_digest:
            raise ValueError(f"Pinned release asset failed its size or SHA-256 check: {name}")
    return target


def stage_bundle(source, report, rust_artifact, work):
    bundle = work / "release.tar.gz"
    package_linux.build(source, report, rust_artifact, bundle)
    extracted = work / "bundle"
    with tarfile.open(bundle) as archive:
        archive.extractall(extracted, filter="data")
    (appdir,) = extracted.iterdir()
    appdir = appdir.rename(work / "ContactHub.AppDir")

    build_path = appdir / "BUILD.json"
    build = json.loads(build_path.read_text(encoding="utf-8"))
    del build["installManifest"]
    build["appImageManifest"] = 1
    build["upstreamSha256"] = {name: asset[1] for name, asset in ASSETS.items()}
    for name in TARBALL_ONLY:
        (appdir / name).unlink()
        del build["files"][name]
    build_path.write_text(json.dumps(build, indent=2) + "\n", encoding="utf-8")
    return appdir, build["version"]


def stage_launchers(appdir):
    for name, mode in (("AppRun", 0o755), ("launch.py", 0o644), ("run_plugin.py", 0o644),
                       ("org.contacthub.Desktop.desktop", 0o644)):
        path = appdir / name
        shutil.copyfile(RECIPE / name, path)
        path.chmod(mode)
    (appdir / "contact-hub.png").symlink_to("share/contact-hub.png")
    for plugin, module in PLUGINS.items():
        directory = appdir / "plugins" / plugin
        manifest = json.loads((directory / "plugin.json").read_text(encoding="utf-8"))
        if manifest["id"] != plugin or manifest["entry"] != ["./.venv/bin/python", "-m", module]:
            raise ValueError(f"The verified {plugin} manifest does not match the AppImage entry point")
        entry = directory / ".venv/bin/python"
        entry.parent.mkdir(parents=True)
        shutil.copyfile(RECIPE / "plugin-python", entry)
        entry.chmod(0o755)


def stage_python(appdir, work, env):
    for name, directory in (("python.tar.gz", appdir), ("uv.tar.gz", work)):
        with tarfile.open(fetch(work, name)) as archive:
            archive.extractall(directory, filter="data")
    uv = work / "uv-x86_64-unknown-linux-gnu/uv"
    python = appdir / PYTHON
    options = ["--no-config", "--no-cache", "--no-python-downloads", "--python", python]
    for plugin in PLUGINS:
        directory = appdir / "plugins" / plugin
        requirements = work / f"{plugin}-requirements.txt"
        subprocess.run([uv, "export", "--locked", "--no-dev", "--no-emit-local", "--offline",
                        "--output-file", requirements, "--quiet", *options],
                       cwd=directory, env=env, check=True)
        subprocess.run([uv, "pip", "sync", "--require-hashes", "--require-build-hashes",
                        "--build-constraint", RECIPE / "build-requirements.txt",
                        "--link-mode", "copy", "--target", directory / "site-packages",
                        *options, requirements], cwd=directory, env=env, check=True)


def build(source, report, rust_artifact, output):
    if platform.system() != "Linux" or platform.machine() != "x86_64":
        raise ValueError("Build the x86-64 AppImage on x86-64 Linux")
    if os.path.lexists(output):
        raise FileExistsError(output)
    with tempfile.TemporaryDirectory(dir=output.parent, prefix=".contact-hub-appimage-") as temp:
        work = Path(temp).absolute()
        home, cache, tmp = (work / name for name in ("home", "cache", "tmp"))
        for directory in (home, cache, tmp):
            directory.mkdir()
        env = {"PATH": "/usr/bin:/bin", "HOME": str(home), "XDG_CACHE_HOME": str(cache),
               "TMPDIR": str(tmp), "LANG": "C.UTF-8"}
        appdir, version = stage_bundle(source, report, rust_artifact, work)
        # uv probes an existing project .venv before exporting the lock. The
        # packaged entry point accepts only the plugin's runtime invocation.
        stage_python(appdir, work, env)
        stage_launchers(appdir)
        appimagetool = fetch(work, "appimagetool.AppImage")
        runtime = fetch(work, "runtime-x86_64")
        appimagetool.chmod(0o755)
        pending = work / "ContactHub.AppImage"
        subprocess.run([appimagetool, "--no-appstream", "--runtime-file", runtime, appdir, pending],
                       cwd=work, env=dict(env, APPIMAGE_EXTRACT_AND_RUN="1", ARCH="x86_64",
                                          VERSION=version), check=True)
        pending.chmod(0o755)
        os.link(pending, output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for flag in ("source", "report", "rust-artifact", "output"):
        parser.add_argument("--" + flag, type=Path, required=True)
    args = parser.parse_args()
    try:
        build(args.source, args.report, args.rust_artifact, args.output)
    except (OSError, ValueError, TypeError, KeyError, tarfile.TarError, zipfile.BadZipFile,
            subprocess.CalledProcessError) as error:
        parser.exit(1, f"Could not assemble Contact Hub AppImage: {error}\n")


if __name__ == "__main__":
    main()
