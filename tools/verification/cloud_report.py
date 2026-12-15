#!/usr/bin/env python3
"""Read-only CI collection. Full logs stay in files; stdout is a bounded summary."""
from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import re
import subprocess
import tarfile
import tempfile
import time
import zipfile

ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
ERROR = re.compile(r"(?:^|\s)(?:error(?: TS\d+|\[E\d+\])?:|FAILED\s|E\s{3}|thread .* panicked|##\[error\]|Traceback \()")
SUMMARY = re.compile(r"(?:test result:|^# (?:tests|pass|fail) |\d+ passed(?:,| in )|passed Chromium|passed$)")
MAX_LOG = 16 * 1024 * 1024
MAX_ARCHIVE = 256 * 1024 * 1024
NATIVE_HOST_BOUNDARY_MARKER = (
    "CH_NATIVE_HOST_BOUNDARY_V1: PASS test="
    "native_sdk_unmarked_send_errors_feed_real_host_reader_and_block_core_until_owned_drain"
    " passed=1 failed=0 ignored=0")
PROFILE_PHOTO_SMOKE_MARKER = (
    "native-profile-photo-smoke: PASS genuine ProfilePhoto purpose "
    "descriptor/route/Close/old-token refusal")


def gh(*args: str, output=None):
    result = subprocess.run(["gh", *args], stdout=output or subprocess.PIPE,
                            stderr=subprocess.PIPE, check=False, timeout=120)
    if result.returncode:
        raise RuntimeError("GitHub read failed: " + " ".join(args[:2]))
    return json.loads(result.stdout) if output is None else None


def clean(text: str) -> str:
    return "".join(c for c in ANSI.sub("", text) if c in "\n\t" or ord(c) >= 32)


def evidence(text: str) -> dict:
    lines = clean(text).splitlines()
    summaries = [line.strip()[:220] for line in lines if SUMMARY.search(line)]
    if NATIVE_HOST_BOUNDARY_MARKER in lines:
        summaries.insert(0, NATIVE_HOST_BOUNDARY_MARKER)
    if PROFILE_PHOTO_SMOKE_MARKER in lines:
        summaries.insert(0, PROFILE_PHOTO_SMOKE_MARKER)
    # Node's object dumps contain ordinary `error: null` fields. Preserve the
    # assertion and callsite before those fields can consume the excerpt budget.
    assertions = [i for i, line in enumerate(lines) if line.startswith("AssertionError")]
    if assertions:
        start = assertions[0]
        stack = next((i for i in range(start + 1, len(lines))
                      if re.match(r"^\s+at .+\.(?:mjs|[cm]?js|tsx?):\d+", lines[i])), None)
        excerpt_lines = lines[start:start + 18]
        if stack is not None:
            excerpt_lines += [line for line in lines[stack:stack + 3]
                              if re.match(r"^\s+at ", line)]
        return {"summaries": summaries[:100],
                "errorExcerpt": "\n".join(line[:240] for line in excerpt_lines)[:3000]}
    selected = set()
    anchors = [i for i, line in enumerate(lines) if re.search(
        r"^\s*(?:FAILED |error(?: TS\d+|\[E\d+\])?:|thread .* panicked|##\[error\])|\berror TS\d+:|^[A-Za-z_$][\w$]*(?:\.[\w$]+)+: (?:Timeout|Error)|^\s+at .+\.(?:mjs|[cm]?js|tsx?):\d+", line)]
    if not anchors:
        anchors = [i for i, line in enumerate(lines) if ERROR.search(line)]
    for index in anchors:
        selected.update(range(max(0, index - 1), min(len(lines), index + 6)))
    excerpt = "\n".join(lines[i][:240] for i in sorted(selected)[:24])[:3000]
    return {"summaries": summaries[:100], "errorExcerpt": excerpt}


def binaries(stream) -> list[dict]:
    found = []
    with tarfile.open(fileobj=stream, mode="r|gz") as archive:
        for item in archive:
            if (item.name not in {"ch", "contact-hub"} or not item.isfile()
                    or item.mode != 0o755 or not 1024 <= item.size <= MAX_ARCHIVE
                    or any(row["name"] == item.name for row in found)):
                raise ValueError("Unexpected executable archive member")
            header = archive.extractfile(item).read(64)
            if (len(header) != 64 or header[:6] != b"\x7fELF\x02\x01"
                    or int.from_bytes(header[16:18], "little") not in (2, 3)
                    or int.from_bytes(header[18:20], "little") != 62):
                raise ValueError("Expected an ELF64 x86-64 executable")
            found.append({"name": item.name, "bytes": item.size, "mode": "755"})
    if {row["name"] for row in found} != {"ch", "contact-hub"}:
        raise ValueError("Missing executable")
    return found


def inspect_artifact(path: Path, kind: str) -> dict:
    expected = {"quick": ("quick.log", "browser.log", "quick.txt"),
                "rust": ("rust.log", "native-media.log", "rust.txt")}[kind]
    result = {"logs": {}, "errors": [], "binaries": []}
    with zipfile.ZipFile(path) as archive:
        by_name = {}
        for item in archive.infolist():
            name = Path(item.filename).name
            if name not in (*expected, "contact-hub-linux-x86_64.tar.gz"):
                continue
            if name in by_name:
                raise ValueError("Ambiguous artifact member")
            by_name[name] = item
        for name in expected:
            item = by_name.get(name)
            if item is None or not 0 < item.file_size <= MAX_LOG:
                result["errors"].append("Missing or oversized " + name)
                continue
            text = archive.read(item).decode("utf-8", errors="replace")
            result["logs"][name] = evidence(text)
            if name == "rust.log" and clean(text).splitlines().count(NATIVE_HOST_BOUNDARY_MARKER) != 1:
                result["errors"].append("Missing or ambiguous actual Native SDK -> Host boundary evidence")
            if name == "native-media.log" and clean(text).splitlines().count(PROFILE_PHOTO_SMOKE_MARKER) != 1:
                result["errors"].append("Missing or ambiguous genuine ProfilePhoto native smoke evidence")
            if name.endswith(".txt") and not text.strip().endswith(": success"):
                result["errors"].append("Unsuccessful " + name)
        if kind == "rust":
            item = by_name.get("contact-hub-linux-x86_64.tar.gz")
            if item is None or not 0 < item.file_size <= MAX_ARCHIVE:
                result["errors"].append("Missing or oversized executable archive")
            else:
                with archive.open(item) as stream:
                    result["binaries"] = binaries(stream)
    return result


def verdict(run: dict, artifacts: dict) -> str:
    if run["status"] != "completed":
        return "pending"
    if run["conclusion"] != "success":
        return "failed"
    for name in ("quick", "rust"):
        jobs = [job for job in run["jobs"] if job["name"] == name]
        if len(jobs) != 1 or jobs[0]["conclusion"] != "success":
            return "incomplete"
        if name not in artifacts or artifacts[name]["errors"]:
            return "incomplete"
    return "passed"


def collect(repo: str, run_id: int, out: Path, wait: bool, timeout: int) -> dict:
    deadline = time.monotonic() + timeout
    failed_reads = 0
    while True:
        try:
            run = gh("run", "view", str(run_id), "--repo", repo, "--json",
                     "status,conclusion,headSha,jobs,url,headBranch")
        except (RuntimeError, subprocess.TimeoutExpired):
            failed_reads += 1
            remaining = deadline - time.monotonic()
            if not wait or failed_reads >= 3 or remaining <= 0:
                raise
            time.sleep(min(5, remaining))
            continue
        failed_reads = 0
        remaining = deadline - time.monotonic()
        if run["status"] == "completed" or not wait or remaining <= 0:
            break
        time.sleep(min(30, remaining))
    report = {"schema": 1, "runId": run_id, "sha": run["headSha"],
              "url": run["url"], "status": "pending", "artifacts": {}, "failures": []}
    if run["status"] == "completed":
        listing = gh("api", f"repos/{repo}/actions/runs/{run_id}/artifacts?per_page=100")
        for kind in ("quick", "rust"):
            name = f"ci-{kind}-{run['headSha']}"
            matches = [a for a in listing["artifacts"] if a["name"] == name and not a["expired"]]
            if len(matches) != 1:
                report["failures"].append("Missing or ambiguous artifact: " + kind)
                continue
            artifact = matches[0]
            if artifact["size_in_bytes"] > MAX_ARCHIVE:
                report["failures"].append("Oversized artifact: " + kind)
                continue
            try:
                with tempfile.TemporaryDirectory(prefix="ch-ci-report-") as temp:
                    path = Path(temp) / "artifact.zip"
                    with path.open("wb") as stream:
                        gh("api", f"repos/{repo}/actions/artifacts/{artifact['id']}/zip", output=stream)
                    if path.stat().st_size > MAX_ARCHIVE:
                        raise ValueError("Oversized artifact download")
                    data = inspect_artifact(path, kind)
                    with path.open("rb") as stream:
                        data["zipSha256"] = hashlib.file_digest(stream, "sha256").hexdigest()
                    report["artifacts"][kind] = data
            except (ValueError, OSError, tarfile.TarError, zipfile.BadZipFile, RuntimeError) as error:
                report["failures"].append(f"{kind}: {error}")
        for job in run["jobs"]:
            if job["conclusion"] not in ("success", "skipped"):
                failed = [step["name"] for step in job["steps"] if step["conclusion"] == "failure"]
                report["failures"].append(job["name"] + ": " + ", ".join(failed or [job["conclusion"]]))
    report["status"] = verdict(run, report["artifacts"])
    if report["failures"] and report["status"] == "passed":
        report["status"] = "incomplete"
    out.mkdir(parents=True, exist_ok=True)
    (out / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    lines = [f"# CI {report['status'].upper()}", f"Run: {run_id}; commit: {run['headSha']}", run["url"]]
    for kind, data in report["artifacts"].items():
        lines.append(f"\n## {kind}")
        for name, log in data["logs"].items():
            lines.append(f"{name}: {len(log['summaries'])} summary lines (see report.json)")
            if report["status"] != "passed" and log["errorExcerpt"]:
                lines.extend("    " + line for line in log["errorExcerpt"].splitlines())
        lines.extend(f"{b['name']}: {b['bytes']} bytes, ELF64 x86-64, mode755" for b in data["binaries"])
        lines.extend(data["errors"])
    lines.extend(report["failures"])
    lines.append("\nCounts/skips and green CI are not whole-app readiness or visual approval.")
    (out / "report.md").write_text("\n".join(lines) + "\n")
    return report


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--repo", required=True)
    parser.add_argument("--run", type=int, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--wait", action="store_true", help="poll internally; emit no intermediate logs")
    parser.add_argument("--timeout", type=int, default=3600)
    args = parser.parse_args()
    if not re.fullmatch(r"[\w.-]+/[\w.-]+", args.repo) or args.run < 1 or args.timeout < 1:
        parser.error("Invalid repository/run/timeout")
    try:
        report = collect(args.repo, args.run, args.out, args.wait, args.timeout)
    except (RuntimeError, OSError, KeyError, ValueError, subprocess.TimeoutExpired) as error:
        print(f"CI REPORT INCOMPLETE: {error}")
        return 2
    print(f"CI {report['status'].upper()} | {report['runId']} | {report['sha'][:12]}")
    for kind, data in report["artifacts"].items():
        quick = data["logs"].get("quick.log", {}).get("summaries", [])
        ui = next((line for line in quick if line.startswith("# tests ")), None)
        python = [line for line in quick if re.search(r"\d+ passed in ", line)]
        print(f"{kind}: evidence {'not passed' if data['errors'] else 'checked'}; "
              f"{len(data['binaries'])} executables")
        if ui:
            print("UI: " + ui.removeprefix("# tests ") + " tests; Python: "
                  + ", ".join(re.findall(r"(\d+) passed", " ".join(python))))
        if report["status"] != "passed":
            for log in data["logs"].values():
                if log["errorExcerpt"]:
                    print(log["errorExcerpt"][:1000])
                    break
    for failure in report["failures"][:3]:
        print(failure[:240])
    print(f"Details: {args.out / 'report.md'}")
    return {"passed": 0, "failed": 1, "incomplete": 2, "pending": 75}[report["status"]]


if __name__ == "__main__":
    raise SystemExit(main())
