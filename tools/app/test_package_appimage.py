"""Lightweight AppDir relocation and provenance tests with synthetic payloads."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import package_appimage


class AppImageRecipe(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory(prefix="ch-appimage-test-")
        self.addCleanup(temp.cleanup)
        self.scratch = Path(temp.name)
        self.appdir = self.scratch / "Contact Hub AppDir"
        self.appdir.mkdir()
        self.test_home = self.scratch / "home"
        self.test_home.mkdir()

    def write_manifests(self):
        for plugin, module in package_appimage.PLUGINS.items():
            path = self.appdir / "plugins" / plugin
            path.mkdir(parents=True)
            manifest = {"id": plugin, "entry": ["./.venv/bin/python", "-m", module]}
            (path / "plugin.json").write_text(json.dumps(manifest), encoding="utf-8")

    def run_image(self, cwd, command, **variables):
        env = {"PATH": "", "HOME": str(self.test_home), "CH_DATA_DIR": str(self.scratch / "data"),
               **variables}
        return subprocess.run(command, cwd=cwd, env=env, text=True, capture_output=True, timeout=5)

    def test_relocated_read_only_launch_uses_only_packaged_paths(self):
        self.write_manifests()
        package_appimage.stage_launchers(self.appdir)
        python = self.appdir / package_appimage.PYTHON
        python.parent.mkdir(parents=True)
        python.symlink_to(sys.executable)
        desktop = self.appdir / "libexec/contact-hub"
        desktop.parent.mkdir()
        desktop.write_text('#!/bin/sh\nprintf "%s\\n" "$PWD" "$@"\n', encoding="utf-8")
        desktop.chmod(0o755)
        sdk = self.appdir / "sdk/python/src"
        sdk.mkdir(parents=True)
        (sdk / "contact_hub_sdk.py").write_text('MARK = "bundled sdk"\n', encoding="utf-8")
        for plugin, module in package_appimage.PLUGINS.items():
            directory = self.appdir / "plugins" / plugin
            deps = directory / "site-packages"
            deps.mkdir()
            (deps / "same_name.py").write_text(f"MARK = {plugin!r}\n", encoding="utf-8")
            (directory / f"{module}.py").write_text(
                "import sys, contact_hub_sdk, same_name\n"
                "print(sys.flags.isolated, sys.flags.dont_write_bytecode, sys.flags.no_site)\n"
                "print(contact_hub_sdk.MARK, same_name.MARK)\n", encoding="utf-8")
        (self.test_home / "same_name.py").write_text('raise RuntimeError("host Python path")\n',
                                                      encoding="utf-8")
        self.appdir = self.appdir.rename(self.scratch / "moved AppDir")
        try:
            for path in [*self.appdir.rglob("*"), self.appdir]:
                if not path.is_symlink():
                    path.chmod(path.stat().st_mode & ~0o222)
            result = self.run_image(self.appdir, [self.appdir / "AppRun", "--start-minimized"],
                                    APPDIR="/wrong-path", PYTHONHOME="/wrong-python")
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(result.stdout.splitlines(), [str(self.test_home), "--plugins-dir",
                             str(self.appdir / "plugins"), "--start-minimized"])

            link = self.scratch / "image-path"
            link.symlink_to(self.appdir)
            result = self.run_image(self.scratch, [self.appdir / "AppRun"], CH_DATA_DIR=str(link / "data"))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("CH_DATA_DIR must be an absolute path outside the AppImage", result.stderr)

            (self.scratch / "contact-hub-ng").symlink_to(self.appdir)
            result = self.run_image(self.scratch, [self.appdir / "AppRun"], CH_DATA_DIR="",
                                    XDG_DATA_HOME=str(self.scratch))
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("CH_DATA_DIR must be an absolute path outside the AppImage", result.stderr)

            for plugin, module in package_appimage.PLUGINS.items():
                directory = self.appdir / "plugins" / plugin
                result = self.run_image(directory, [directory / ".venv/bin/python", "-m", module],
                                        PYTHONPATH=str(self.test_home), PYTHONHOME="/wrong-python")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual(result.stdout.splitlines(), ["1 1 1", f"bundled sdk {plugin}"])
            self.assertEqual(list(self.appdir.rglob("__pycache__")), [])
        finally:
            for path in (self.appdir, *self.appdir.rglob("*")):
                if not path.is_symlink():
                    path.chmod(path.stat().st_mode | 0o200)

    def test_dependency_commands_pin_the_interpreter_locks_and_build_hashes(self):
        for plugin in package_appimage.PLUGINS:
            (self.appdir / "plugins" / plugin).mkdir(parents=True)
        empty_archive = self.scratch / "empty.tar"
        with tarfile.open(empty_archive, "w"):
            pass
        with patch.object(package_appimage, "fetch", return_value=empty_archive), \
             patch.object(package_appimage.subprocess, "run") as run:
            package_appimage.stage_python(self.appdir, self.scratch, {})
        self.assertEqual(run.call_count, 4)
        for index, plugin in enumerate(package_appimage.PLUGINS):
            for call, flags in zip(run.call_args_list[index * 2:index * 2 + 2],
                                   [("export", "--locked", "--no-dev", "--no-emit-local"),
                                    ("pip", "sync", "--require-hashes", "--require-build-hashes")]):
                command = call.args[0]
                self.assertEqual(tuple(command[1:1 + len(flags)]), flags)
                self.assertIn(self.appdir / package_appimage.PYTHON, command)
                self.assertIn("--no-python-downloads", command)
                self.assertEqual(call.kwargs["cwd"], self.appdir / "plugins" / plugin)

    def test_manifest_changes_cannot_silently_change_the_packaged_entry(self):
        self.write_manifests()
        manifest = self.appdir / "plugins/telegram/plugin.json"
        manifest.write_text('{"id": "telegram", "entry": ["/usr/bin/python3"]}', encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "verified telegram manifest"):
            package_appimage.stage_launchers(self.appdir)

    def test_build_exports_locked_dependencies_before_creating_plugin_entrypoints(self):
        self.write_manifests()
        output = self.scratch / "ContactHub.AppImage"

        def dependency_stage(appdir, _work, _env):
            for plugin in package_appimage.PLUGINS:
                self.assertFalse((appdir / "plugins" / plugin / ".venv").exists())

        def assemble(command, **_kwargs):
            for plugin in package_appimage.PLUGINS:
                entry = self.appdir / "plugins" / plugin / ".venv/bin/python"
                self.assertTrue(os.access(entry, os.X_OK))
            command[-1].write_bytes(b"synthetic AppImage")

        def bundled_asset(work, name):
            path = work / name
            path.touch()
            return path

        with patch.object(package_appimage.platform, "system", return_value="Linux"), \
             patch.object(package_appimage.platform, "machine", return_value="x86_64"), \
             patch.object(package_appimage, "stage_bundle", return_value=(self.appdir, "1.0")), \
             patch.object(package_appimage, "stage_python", side_effect=dependency_stage) as python, \
             patch.object(package_appimage, "fetch", side_effect=bundled_asset), \
             patch.object(package_appimage.subprocess, "run", side_effect=assemble):
            package_appimage.build(None, None, None, output)
        python.assert_called_once()
        self.assertEqual(output.read_bytes(), b"synthetic AppImage")


if __name__ == "__main__":
    unittest.main()
