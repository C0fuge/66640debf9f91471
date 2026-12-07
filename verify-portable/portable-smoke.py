#!/usr/bin/env python3
"""Smoke a genuine packaged Linux archive with fresh local state and no accounts."""

import argparse
import asyncio
from contextlib import closing, contextmanager
import json
import os
from pathlib import Path
import platform
import re
import shutil
import signal
import sqlite3
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from urllib.parse import quote

CORE_API_VERSION = "1.16.0"
SUPPORTED = {"telegram": "profile", "max": "auth.interactive"}
SECRET_SERVICE = "org.freedesktop.secrets"
ISOLATED_DIRECTORIES = ("HOME", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME",
                        "XDG_STATE_HOME", "XDG_RUNTIME_DIR", "CH_DATA_DIR", "TMPDIR")


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def install_archive(archive, report_file, run_id, parent):
    report = json.loads(report_file.read_text())
    require(
        report["schema"] == 1 and report["status"] == "passed"
        and report["runId"] == run_id and not report["failures"]
        and not report["artifacts"]["quick"]["errors"]
        and not report["artifacts"]["rust"]["errors"],
        "Expected passing quick and Rust evidence for the requested Verify run",
    )
    with tarfile.open(archive, mode="r:gz") as payload:
        members = payload.getmembers()
        paths = {Path(member.name) for member in members}
        roots = {path.parts[0] for path in paths if len(path.parts) >= 2}
        require(
            len(members) == len(paths) and len(roots) == 1
            and all(member.isfile() for member in members)
            and all(not path.is_absolute() and ".." not in path.parts
                    and len(path.parts) >= 2 for path in paths),
            "Expected a unique bundle root containing only regular files",
        )
        payload.extractall(parent, members, filter="data")
    bundle = parent / roots.pop()
    build = json.loads((bundle / "BUILD.json").read_text())
    require(
        build["commit"] == report["sha"] and build["ciRun"] == run_id
        and build["rustArtifactSha256"] == report["artifacts"]["rust"]["zipSha256"],
        "Archive BUILD.json does not match the passing Verify report",
    )
    print(f"Verified bundle metadata: run {run_id}, commit {build['commit']}", flush=True)
    return bundle, build["version"]


def fresh_environment(parent, uv):
    environment = {
        "PATH": os.pathsep.join((str(uv.parent), os.defpath)),
        "LANG": "C.UTF-8",
        "GDK_BACKEND": "x11",
        "GSETTINGS_BACKEND": "memory",
        "PYTHONNOUSERSITE": "1",
        "UV_LINK_MODE": "copy",
    }
    for key in ISOLATED_DIRECTORIES:
        directory = parent / key.lower()
        directory.mkdir(mode=0o700)
        environment[key] = str(directory)
    environment["DBUS_SYSTEM_BUS_ADDRESS"] = f"unix:path={parent}/no-system-bus"
    return environment


async def plugin_smoke(bundle, plugin_name, core_version, environment, logs):
    directory = bundle / "plugins" / plugin_name
    manifest = json.loads((directory / "plugin.json").read_text())
    require(manifest["id"] == plugin_name, f"{plugin_name}: wrong manifest id")
    entry = manifest["entry"]
    expected = ["./.venv/bin/python", "-m", f"{plugin_name}_plugin"]
    require(entry == expected, f"{plugin_name}: packaged manifest entry changed")
    environment = {
        **environment,
        "CH_PLUGIN_ID": plugin_name,
        "CH_API_VERSION": CORE_API_VERSION,
        "CH_LOG_LEVEL": "warn",
    }
    with (logs / f"{plugin_name}.log").open("wb") as errors:
        process = await asyncio.create_subprocess_exec(
            str(directory / entry[0]), *entry[1:], cwd=directory, env=environment,
            stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE, stderr=errors,
        )
        try:
            async def call(number, method, params):
                request = {"jsonrpc": "2.0", "id": number, "method": method, "params": params}
                process.stdin.write(json.dumps(request).encode() + b"\n")
                await asyncio.wait_for(process.stdin.drain(), 15)
                response = await asyncio.wait_for(process.stdout.readline(), 15)
                require(response, f"{plugin_name}: {method} returned no response")
                frame = json.loads(response)
                require(
                    frame.get("jsonrpc") == "2.0" and frame.get("id") == number
                    and "result" in frame and "error" not in frame,
                    f"{plugin_name}: invalid {method} response",
                )
                return frame["result"]

            result = await call(1, "initialize", {
                "api_version": CORE_API_VERSION, "core_version": core_version,
                "plugin_dir": str(directory), "locale": "en-US", "log_level": "warn",
            })
            require(
                result["api_version"] == CORE_API_VERSION
                and manifest["api_version"].split(".", 1)[0] == CORE_API_VERSION.split(".", 1)[0]
                and result["plugin_version"] == manifest["version"]
                and result["capabilities"].get(SUPPORTED[plugin_name]) is True,
                f"{plugin_name}: unexpected API {result.get('api_version')!r} or original capabilities",
            )
            require(await call(2, "ping", {}) == {}, f"{plugin_name}: unexpected ping")
            require(await call(3, "shutdown", {}) == {}, f"{plugin_name}: unexpected shutdown")
            process.stdin.close()
            require(await asyncio.wait_for(process.wait(), 10) == 0,
                    f"{plugin_name}: process exit failed")
            require(not await process.stdout.read(1), f"{plugin_name}: unexpected extra frames")
        finally:
            if process.returncode is None:
                process.kill()
                await process.wait()
    print(f"Original {plugin_name} SDK stdout initialize/ping/shutdown passed", flush=True)


@contextmanager
def child(command, log, pipe_input=False):
    with log.open("wb") as output:
        process = subprocess.Popen(
            command, stdin=subprocess.PIPE if pipe_input else subprocess.DEVNULL,
            stdout=output, stderr=subprocess.STDOUT, start_new_session=True,
        )
        try:
            yield process
        finally:
            if process.poll() is None:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=4)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait(timeout=4)


def write_bus_config(parent):
    config = parent / "dbus.conf"
    socket = parent / "tmpdir" / "session-bus"
    config.write_text(f"""<busconfig>
  <type>session</type>
  <listen>unix:path={socket}</listen>
  <policy context="default">
    <allow send_destination="*"/>
    <allow receive_sender="*"/>
    <allow own="*"/>
  </policy>
</busconfig>
""")
    return config


def desktop_smoke(bundle, logs):
    parent = bundle.parent
    require(
        parent.resolve() == parent and parent.parent == Path("/tmp")
        and parent.name.startswith("ch-portable-") and parent.stat().st_uid == os.geteuid()
        and stat.S_IMODE(parent.stat().st_mode) == 0o700 and logs == parent / "logs",
        "The desktop smoke requires its private temporary bundle",
    )
    for key in ISOLATED_DIRECTORIES:
        expected = parent / key.lower()
        require(os.environ.get(key) == str(expected) and expected.resolve() == expected
                and expected.is_dir(), f"The desktop smoke requires private {key}")
    bus = os.environ.get("DBUS_SESSION_BUS_ADDRESS", "").split(",", 1)[0]
    xauth = Path(os.environ.get("XAUTHORITY", ""))
    require(bus == f"unix:path={parent}/tmpdir/session-bus"
            and os.environ.get("DBUS_SYSTEM_BUS_ADDRESS") == f"unix:path={parent}/no-system-bus"
            and re.fullmatch(r":[0-9]+", os.environ.get("DISPLAY", ""))
            and xauth.resolve().is_relative_to(parent / "tmpdir") and xauth.is_file(),
            "The desktop smoke requires its private D-Bus/Xvfb parent")
    with child(["gnome-keyring-daemon", "--foreground", "--components=secrets", "--unlock"],
               logs / "secret-service.log", pipe_input=True) as keyring:
        keyring.stdin.write(b"disposable-archive-smoke")
        keyring.stdin.close()
        subprocess.run(["gdbus", "wait", "--session", "--timeout", "15", SECRET_SERVICE],
                       check=True, timeout=16)
        require(keyring.poll() is None, "Private Secret Service exited")
        with child([str(bundle / "bin/contact-hub")], logs / "desktop.log") as app:
            deadline = time.monotonic() + 30
            database = Path(os.environ["CH_DATA_DIR"]) / "hub.db"
            uri = f"file:{quote(str(database), safe='/')}?mode=ro"
            expected = sorted((name, str(bundle / "plugins" / name)) for name in SUPPORTED)
            visible = False
            ready = False
            database_state = "not created"
            while True:
                require(app.poll() is None, "Packaged desktop exited before window publication")
                if not visible:
                    window = subprocess.run(
                        ["xdotool", "search", "--all", "--onlyvisible",
                         "--pid", str(app.pid), "--name", "^Contact Hub$"],
                        capture_output=True, timeout=4,
                    )
                    visible = window.returncode == 0 and bool(window.stdout.strip())
                if not ready and database.is_file():
                    try:
                        with closing(sqlite3.connect(uri, uri=True, timeout=0.1)) as db:
                            rows = db.execute(
                                "SELECT plugin_id, install_dir FROM plugin WHERE installed = 1 ORDER BY plugin_id"
                            ).fetchall()
                            accounts = db.execute("SELECT COUNT(*) FROM account").fetchone()
                    except sqlite3.OperationalError as error:
                        database_state = str(error)
                    else:
                        require(accounts == (0,), "The initially empty desktop created unexpected accounts")
                        require(all(row in expected for row in rows), "The desktop discovered unexpected plugin paths")
                        ready = rows == expected
                        database_state = f"{len(rows)} bundled plugin rows"
                # GTK can map the window before setup has opened or populated SQLite.
                if visible and ready:
                    break
                require(time.monotonic() < deadline,
                        f"Desktop startup incomplete (visible={visible}, database={database_state})")
                time.sleep(0.1)
            require(app.poll() is None, "Packaged desktop exited during the state check")
    print("Original desktop mapped its window and discovered both plugins with zero accounts", flush=True)


def print_worker_logs(logs):
    for log in sorted(logs.glob("*.log")):
        if log.stat().st_size:
            with log.open("rb") as stream:
                stream.seek(max(log.stat().st_size - 4000, 0))
                tail = stream.read().decode(errors="replace").strip()
            if tail:
                print(f"--- {log.name} ---\n{tail}", file=sys.stderr)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--archive", required=True, type=Path)
    parser.add_argument("--report", required=True, type=Path)
    parser.add_argument("--run-id", required=True, type=int)
    parser.add_argument("--python", type=Path, default=Path(sys.executable))
    parser.add_argument("--plugins-only", action="store_true")
    args = parser.parse_args()
    require(sys.platform == "linux" and platform.machine() == "x86_64", "Linux x86_64 required")
    require(os.geteuid() != 0, "Use a regular unprivileged user on the isolated runner")
    uv = shutil.which("uv")
    require(uv, "uv must be available")
    if not args.plugins_only:
        for tool in ("dbus-run-session", "Xvfb", "xvfb-run", "xauth", "gnome-keyring-daemon", "gdbus", "xdotool"):
            require(shutil.which(tool), f"Missing desktop smoke tool: {tool}")

    with tempfile.TemporaryDirectory(prefix="ch-portable-", dir="/tmp") as temporary:
        parent = Path(temporary)
        bundle, core_version = install_archive(args.archive, args.report, args.run_id, parent)
        environment = fresh_environment(parent, Path(uv).absolute())
        logs = parent / "logs"
        logs.mkdir(mode=0o700)
        try:
            subprocess.run([bundle / "setup-plugins", args.python.resolve(strict=True)],
                           env=environment, cwd=parent, check=True, timeout=300)
            for name in SUPPORTED:
                asyncio.run(plugin_smoke(bundle, name, core_version, environment, logs))
            for executable, expected in (("ch", b"Commands:"), ("contact-hub", b"--start-minimized")):
                banner = subprocess.check_output([bundle / "bin" / executable, "--help"],
                                                 env=environment, cwd=parent, timeout=15)
                require(expected in banner, f"{executable}: missing expected help output")
            print("Packaged CLI and desktop launcher help passed", flush=True)
            if not args.plugins_only:
                subprocess.run(
                    ["dbus-run-session", f"--config-file={write_bus_config(parent)}", "--",
                     "xvfb-run", "-a", "-s", "-screen 0 1280x900x24",
                     sys.executable, "-B", str(Path(__file__).resolve()), "--_desktop", str(bundle), str(logs)],
                    env=environment, cwd=parent, check=True, timeout=70,
                )
        except (RuntimeError, ValueError, OSError, subprocess.SubprocessError, asyncio.TimeoutError):
            print_worker_logs(logs)
            raise
    print("Portable package smoke passed" + (" (desktop omitted)" if args.plugins_only else ""))


if __name__ == "__main__":
    os.umask(0o077)
    if len(sys.argv) == 4 and sys.argv[1] == "--_desktop":
        desktop_smoke(Path(sys.argv[2]), Path(sys.argv[3]))
    else:
        main()
