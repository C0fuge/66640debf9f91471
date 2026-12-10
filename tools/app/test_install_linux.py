"""Exercise the bundle installer only in a synthetic home and XDG roots."""
import fcntl
import hashlib
import json
import os
from pathlib import Path
import runpy
import shutil
import signal
import subprocess
import tempfile
import time
import unittest


LINUX = Path(__file__).resolve().with_name("linux")
INSTALLER = runpy.run_path(str(LINUX / "install"))


class LinuxInstall(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory(prefix="ch-install-test-")
        self.addCleanup(scratch.cleanup)
        self.root = Path(scratch.name)
        self.home = self.root / "home"
        self.data = self.home / 'space % " \\ dir'
        self.config = self.home / "config"
        self.workspace = self.data / "contact-hub-desktop"
        self.menu = self.data / "applications/org.contacthub.Desktop.desktop"
        self.autostart = self.config / "autostart/org.contacthub.Desktop.desktop"
        self.log = self.root / "uv.log"
        self.bin = self.root / "fake-programs"
        self.bin.mkdir()
        self.put(self.bin / "uv", b"""#!/bin/sh
set -eu
printf '%s\n' "$UV_PROJECT_ENVIRONMENT" >> "$CH_INSTALL_TEST_LOG"
case "$PWD" in
    */plugins/max)
        test "${CH_INSTALL_TEST_FAIL:-}" != yes
        if [ -n "${CH_INSTALL_TEST_GATE:-}" ]; then
            printf '%s\n' "$PWD" > "$CH_INSTALL_TEST_GATE/held"
            while [ ! -f "$CH_INSTALL_TEST_GATE/release" ]; do sleep 0.02; done
        fi
        ;;
esac
mkdir -p "$UV_PROJECT_ENVIRONMENT/bin"
printf '%s\n' "$UV_PROJECT_ENVIRONMENT" > "$UV_PROJECT_ENVIRONMENT/bin/python"
chmod 700 "$UV_PROJECT_ENVIRONMENT/bin/python"
""", 0o755)
        self.env = dict(os.environ, HOME=str(self.home), XDG_DATA_HOME=str(self.data),
                        XDG_CONFIG_HOME=str(self.config), CH_INSTALL_TEST_LOG=str(self.log),
                        PATH=f"{self.bin}:{os.environ['PATH']}")
        self.first = self.bundle("1" * 40)

    @staticmethod
    def put(path, content, mode=0o644):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(content)
        path.chmod(mode)

    def bundle(self, commit):
        source = self.root / f"unpacked-{commit[:4]}"
        source.mkdir()
        files = {}
        for name in sorted(INSTALLER["REQUIRED"]):
            if name in ("bin/contact-hub", "setup-plugins", "install"):
                content = (LINUX / Path(name).name).read_bytes()
            elif name == "libexec/contact-hub":
                content = b'#!/bin/sh\nprintf "%s\\n" "$0" "$@"\n'
            else:
                content = b"standalone synthetic bundle\n"
            mode = 0o755 if name in INSTALLER["EXECUTABLES"] else 0o644
            self.put(source / name, content, mode)
            files[name] = {"size": len(content), "mode": mode,
                           "sha256": hashlib.sha256(content).hexdigest()}
        manifest = {"version": "1.0.0", "commit": commit, "ciRun": 42, "rustArtifactSha256": "e" * 64,
                    "installManifest": 1, "files": files}
        self.put(source / "BUILD.json", json.dumps(manifest).encode("utf-8"))
        return source

    def execute(self, source, *args, fail_setup=False, check=True):
        env = dict(self.env, CH_INSTALL_TEST_FAIL="yes" if fail_setup else "no")
        return subprocess.run([source / "install", *args], env=env, cwd=self.root, timeout=15,
                              check=check, capture_output=True, text=True)

    def test_install_update_and_uninstall_preserve_legacy_and_app_data(self):
        installed_launcher = self.workspace / "current/bin/contact-hub"
        old_menu = self.data / "applications/contact-hub.desktop"
        old_auto = self.config / "autostart/contact-hub.desktop"
        app_data = self.data / "contact-hub-ng/hub.db"
        for path in (old_menu, old_auto, app_data):
            self.put(path, b"sentinel")
        self.execute(self.first, "--python", "/test/python")
        self.assertTrue(self.menu.is_file())
        self.assertIn(r'space %% \\" \\\\ dir', self.menu.read_text())
        self.assertFalse(self.autostart.exists())
        self.assertTrue((self.workspace / "current/share/contact-hub.png").is_file())
        first = (self.workspace / "current").resolve()
        self.assertTrue(first.name.startswith("1" * 40 + "-"))
        self.assertEqual(installed_launcher.resolve().parent, first / "bin")
        self.assertEqual(self.log.read_text().splitlines(), [
            str(first / "plugins/telegram/.venv"), str(first / "plugins/max/.venv"),
        ])

        second = self.bundle("2" * 40)
        self.execute(second, "--autostart")
        new = (self.workspace / "current").resolve()
        self.assertTrue(new.name.startswith("2" * 40 + "-"))
        self.assertEqual(installed_launcher.resolve().parent, new / "bin")
        self.assertIn(" --start-minimized\n", self.autostart.read_text())
        self.assertTrue(first.is_dir())
        shutil.rmtree(second)
        result = subprocess.check_output([installed_launcher], cwd=self.root, text=True)
        self.assertEqual(result.splitlines(), [
            str(new / "libexec/contact-hub"), "--plugins-dir", str(new / "plugins"),
        ])
        self.assertEqual((new / "plugins/max/.venv/bin/python").read_text().strip(),
                         str(new / "plugins/max/.venv"))

        # Reusing a finished bundle doesn't run uv or silently turn off autostart.
        previous_provisioning = self.log.read_bytes()
        self.execute(new)
        self.assertEqual(self.log.read_bytes(), previous_provisioning)
        self.assertTrue(self.autostart.exists())
        self.execute(new, "--no-autostart")
        self.assertFalse(self.autostart.exists())
        self.execute(new, "--autostart")
        self.execute(self.workspace / "current", "--uninstall")
        self.assertFalse(self.menu.exists())
        self.assertFalse(self.autostart.exists())
        self.assertFalse(installed_launcher.exists())
        self.assertEqual(list((self.workspace / "releases").iterdir()), [])
        for path in (old_menu, old_auto, app_data):
            self.assertEqual(path.read_bytes(), b"sentinel")

    def test_failed_setup_preserves_working_release_and_autostart(self):
        self.execute(self.first, "--autostart")
        old_current = (self.workspace / "current").resolve()
        old_entry = self.menu.read_bytes()
        old_auto = self.autostart.read_bytes()
        second = self.bundle("2" * 40)
        result = self.execute(second, "--no-autostart", fail_setup=True, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual((self.workspace / "current").resolve(), old_current)
        self.assertEqual(self.menu.read_bytes(), old_entry)
        self.assertEqual(self.autostart.read_bytes(), old_auto)
        self.assertEqual(list((self.workspace / "releases").iterdir()), [old_current])
        self.assertTrue((old_current / "plugins/max/.venv/bin/python").is_file())

    def test_refuses_unmanaged_destination_and_foreign_menu_entry(self):
        self.workspace.mkdir(parents=True)
        unknown = self.workspace / "foreign"
        unknown.write_text("untouched")
        result = self.execute(self.first, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(unknown.read_text(), "untouched")
        self.assertFalse(self.log.exists())

        shutil.rmtree(self.workspace)
        self.put(self.menu, b"foreign desktop file")
        result = self.execute(self.first, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.menu.read_bytes(), b"foreign desktop file")
        self.assertFalse((self.workspace / "current").exists())
        self.assertFalse(self.log.exists())

    def test_refuses_missing_or_changed_bundle_member_before_setup(self):
        plugin = self.first / "plugins/telegram/uv.lock"
        plugin.write_bytes(b"f" * plugin.stat().st_size)
        result = self.execute(self.first, check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("checksum changed", result.stderr)
        self.assertFalse(self.log.exists())
        self.assertFalse(self.menu.exists())
        self.assertEqual(list((self.workspace / "releases").iterdir()), [])

    def test_uninstall_refuses_a_replaced_menu_entry(self):
        self.execute(self.first, "--autostart")
        previous = (self.workspace / "current").resolve()
        self.menu.write_bytes(b"foreign replacement")
        result = self.execute(self.first, "--uninstall", check=False)
        self.assertNotEqual(result.returncode, 0)
        self.assertEqual(self.menu.read_bytes(), b"foreign replacement")
        self.assertEqual((self.workspace / "current").resolve(), previous)
        self.assertTrue(self.autostart.is_file())

    def test_broken_old_plugin_python_allows_upgrade_and_uninstall(self):
        self.execute(self.first, "--autostart")
        previous = (self.workspace / "current").resolve()
        (previous / "plugins/max/.venv/bin/python").unlink()
        account_db = self.data / "contact-hub-ng/hub.db"
        self.put(account_db, b"synthetic data")

        second = self.bundle("2" * 40)
        self.execute(second)
        current = (self.workspace / "current").resolve()
        self.assertNotEqual(current, previous)
        self.assertTrue((current / "plugins/max/.venv/bin/python").is_file())
        self.assertTrue(self.autostart.is_file())
        (current / "plugins/telegram/.venv/bin/python").unlink()
        self.execute(current, "--uninstall")
        self.assertFalse(self.menu.exists())
        self.assertFalse(self.autostart.exists())
        self.assertEqual(list((self.workspace / "releases").iterdir()), [])
        self.assertEqual(account_db.read_bytes(), b"synthetic data")

    def test_completed_stamp_cannot_authorize_a_copied_foreign_directory(self):
        self.execute(self.first, "--autostart")
        installed = (self.workspace / "current").resolve()
        foreign = installed.with_name("1" * 40 + "-" + "c" * 32)
        shutil.copytree(installed, foreign, symlinks=True)
        (self.workspace / "current").unlink()
        (self.workspace / "current").symlink_to(foreign.relative_to(self.workspace))
        menu = self.menu.read_bytes()
        for options in [(), ("--uninstall",)]:
            result = self.execute(self.first, *options, check=False)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("foreign release", result.stderr)
            self.assertTrue(installed.is_dir())
            self.assertTrue(foreign.is_dir())
            self.assertEqual(self.menu.read_bytes(), menu)
            self.assertTrue(self.autostart.is_file())

    @staticmethod
    def wait_for_path(path):
        deadline = time.monotonic() + 5
        while not path.exists():
            if time.monotonic() >= deadline:
                raise TimeoutError(f"Fixture did not reach {path.name}")
            time.sleep(0.01)

    @staticmethod
    def finish_held_attempt(marker):
        deadline = time.monotonic() + 5
        with marker.open("rb") as file:
            while True:
                try:
                    fcntl.flock(file, fcntl.LOCK_EX | fcntl.LOCK_NB)
                    return
                except BlockingIOError:
                    if time.monotonic() >= deadline:
                        raise TimeoutError("Fixture setup did not release its original attempt")
                    time.sleep(0.01)

    @staticmethod
    def stop_group(pid):
        try:
            os.killpg(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass

    def test_killed_installer_allows_retry_and_uninstall_while_original_setup_is_held(self):
        self.execute(self.first, "--autostart")
        previous = (self.workspace / "current").resolve()
        old_menu = self.data / "applications/contact-hub.desktop"
        app_data = self.data / "contact-hub-ng/hub.db"
        for path in (old_menu, app_data):
            self.put(path, b"sentinel")
        second = self.bundle("2" * 40)
        gate = self.root / "held-setup"
        gate.mkdir()
        env = dict(self.env, CH_INSTALL_TEST_GATE=str(gate))
        process = subprocess.Popen([second / "install", "--no-autostart"], cwd=self.root, env=env,
                                   start_new_session=True, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.addCleanup(self.stop_group, process.pid)
        try:
            self.wait_for_path(gate / "held")
            stage = Path((gate / "held").read_text().strip()).parent.parent
            marker = stage / INSTALLER["STAGE"]
            process.kill()
            self.assertEqual(process.wait(timeout=5), -signal.SIGKILL)
            self.assertEqual((self.workspace / "current").resolve(), previous)
            self.assertTrue(self.autostart.is_file())

            self.execute(second, "--no-autostart")
            replacement = (self.workspace / "current").resolve()
            self.assertNotEqual(stage, replacement)
            self.assertTrue(marker.is_file())
            self.assertFalse(self.autostart.exists())
            self.assertEqual((replacement / "plugins/max/.venv/bin/python").read_text().strip(),
                             str(replacement / "plugins/max/.venv"))

            self.execute(second, "--uninstall")
            self.assertFalse(self.menu.exists())
            self.assertFalse((self.workspace / "current").is_symlink())
            self.assertEqual(list((self.workspace / "releases").iterdir()), [stage])
            (gate / "release").touch()
            self.finish_held_attempt(marker)
            self.execute(second, "--uninstall")
            self.assertFalse(stage.exists())
            for path in (old_menu, app_data):
                self.assertEqual(path.read_bytes(), b"sentinel")
        finally:
            if process.poll() is None:
                self.stop_group(process.pid)
                process.wait(timeout=5)

    @unittest.skipUnless(shutil.which("gio"), "GIO desktop launcher is unavailable")
    def test_desktop_entries_launch_with_the_literal_installed_path(self):
        self.execute(self.first, "--autostart")
        release = (self.workspace / "current").resolve()
        env = {name: value for name, value in self.env.items()
               if name not in ("DISPLAY", "WAYLAND_DISPLAY", "DBUS_SESSION_BUS_ADDRESS")}
        for entry, args in [(self.menu, []), (self.autostart, ["--start-minimized"])]:
            result = subprocess.check_output(["gio", "launch", entry], cwd=self.root, env=env,
                                             text=True, timeout=15)
            self.assertEqual(result.splitlines(), [
                str(release / "libexec/contact-hub"),
                "--plugins-dir", str(release / "plugins"), *args,
            ])


if __name__ == "__main__":
    unittest.main()
