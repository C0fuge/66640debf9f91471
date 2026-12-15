"""Fast stdlib-only report checks; no application imports, builds or real data."""
import io
import contextlib
from pathlib import Path
import tarfile
import tempfile
import sys
import subprocess
import unittest
from unittest.mock import patch
import zipfile

import cloud_report as report
import run as runner


def elf(machine=62):
    header = bytearray(1024)
    header[:6] = b"\x7fELF\x02\x01"
    header[16:18] = (3).to_bytes(2, "little")
    header[18:20] = machine.to_bytes(2, "little")
    return bytes(header)


def archive(names=("ch", "contact-hub"), *, machine=62, link=False):
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w:gz") as tar:
        for name in names:
            item = tarfile.TarInfo(name)
            item.mode = 0o755
            item.size = 1024
            if link:
                item.type = tarfile.SYMTYPE
                item.linkname = "/outside"
                item.size = 0
            tar.addfile(item, None if link else io.BytesIO(elf(machine)))
    data.seek(0)
    return data


class ReportTests(unittest.TestCase):
    def test_wait_recovers_from_consecutive_transport_errors(self):
        failed = RuntimeError("GitHub read failed: run view")
        run = {"status": "in_progress", "headSha": "a" * 40, "url": "https://example.test/1"}
        with tempfile.TemporaryDirectory() as temp, \
                patch.object(report, "gh", side_effect=[failed, subprocess.TimeoutExpired("gh", 120), run]) as read, \
                patch.object(report.time, "monotonic", side_effect=[0, 1, 2, 60]), \
                patch.object(report.time, "sleep") as pause:
            data = report.collect("example/repo", 1, Path(temp), True, 60)
        self.assertEqual(data["status"], "pending")
        self.assertEqual(read.call_count, 3)
        self.assertEqual([call.args for call in pause.call_args_list], [(5,), (5,)])

    def test_three_failed_reads_and_unrequested_wait_still_refuse(self):
        for wait, attempts in ((False, 1), (True, 3)):
            with self.subTest(wait=wait), tempfile.TemporaryDirectory() as temp, \
                    patch.object(report, "gh", side_effect=RuntimeError("GitHub read failed: run view")) as read, \
                    patch.object(report.time, "sleep"):
                with self.assertRaises(RuntimeError):
                    report.collect("example/repo", 1, Path(temp), wait, 60)
                self.assertEqual(read.call_count, attempts)

    def test_runner_keeps_full_success_log_out_of_stdout(self):
        with tempfile.TemporaryDirectory() as temp, contextlib.redirect_stdout(io.StringIO()) as out:
            log = Path(temp) / "check.log"
            runner.run_logged("synthetic", [sys.executable, "-c", "print('fixture-only-line\\n'*200)"], log)
            self.assertNotIn("fixture-only-line", out.getvalue())
            self.assertEqual(log.read_text().count("fixture-only-line"), 201)
            self.assertIn("PASSED", out.getvalue())

    def test_runner_retains_failure_exit_and_only_bounded_tail(self):
        with tempfile.TemporaryDirectory() as temp, contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()) as out:
            log = Path(temp) / "check.log"
            with self.assertRaises(subprocess.CalledProcessError):
                runner.run_logged("synthetic", [sys.executable, "-c", "print('x\\n'*200);raise SystemExit(3)"], log)
            self.assertLessEqual(len(out.getvalue().splitlines()), 26)
            self.assertGreater(len(log.read_text().splitlines()), 200)

    def test_success_requires_both_jobs_and_complete_artifacts(self):
        run = {"status": "completed", "conclusion": "success", "jobs": [
            {"name": name, "conclusion": "success"} for name in ("quick", "rust")]}
        self.assertEqual(report.verdict(run, {}), "incomplete")
        artifacts = {name: {"errors": []} for name in ("quick", "rust")}
        self.assertEqual(report.verdict(run, artifacts), "passed")
        artifacts["rust"]["errors"] = ["missing archive"]
        self.assertEqual(report.verdict(run, artifacts), "incomplete")
        run["conclusion"] = "failure"
        self.assertEqual(report.verdict(run, artifacts), "failed")

    def test_running_and_skipped_are_never_passed(self):
        run = {"status": "in_progress", "conclusion": "", "jobs": []}
        self.assertEqual(report.verdict(run, {}), "pending")
        run.update(status="completed", conclusion="skipped")
        self.assertEqual(report.verdict(run, {}), "failed")

    def test_excerpts_are_bounded_and_keep_actual_error_context(self):
        text = "normal output\n" * 2000 + "\x1b[31merror[E0507]: cannot move\x1b[0m\n  --> file.rs:4\n"
        text += "FAILED test_case\n" * 300
        data = report.evidence(text)
        self.assertIn("file.rs:4", data["errorExcerpt"])
        self.assertNotIn("\x1b", data["errorExcerpt"])
        self.assertLessEqual(len(data["errorExcerpt"]), 3000)
        self.assertLessEqual(len(data["errorExcerpt"].splitlines()), 24)

    def test_typescript_root_error_is_retained_before_later_wrapper_failure(self):
        data = report.evidence("src/panel.tsx(51,2): error TS2322: expected boolean\n"
                               "  Type undefined is not boolean\nerror: proc macro panicked\n")
        self.assertIn("error TS2322", data["errorExcerpt"])

    def test_pytest_failure_names_take_priority_over_repetitive_tracebacks(self):
        data = report.evidence("E   generic awaited future\n" * 2000
                               + "FAILED tests/test_example.py::actual_case - TimeoutError\n")
        self.assertIn("tests/test_example.py::actual_case", data["errorExcerpt"])
        self.assertLess(len(data["errorExcerpt"]), 300)

    def test_node_assertion_keeps_callsite_before_large_object_dump(self):
        data = report.evidence("setup output\n" * 1000
            + "AssertionError [ERR_ASSERTION]: Expected values to be strictly deep-equal:\n"
            + "+ actual - expected\n+ appended intent\n" + "unchanged draft\n" * 100
            + "    at checkPacks (file:///fixture/packs.mjs:69:299)\n"
            + "  actual: {\n" + "      error: null,\n" * 1000)
        self.assertIn("AssertionError", data["errorExcerpt"])
        self.assertIn("packs.mjs:69:299", data["errorExcerpt"])
        self.assertIn("appended intent", data["errorExcerpt"])
        self.assertNotIn("error: null", data["errorExcerpt"])
        self.assertLessEqual(len(data["errorExcerpt"].splitlines()), 24)

    def test_playwright_timeout_reports_selector_and_callsite(self):
        data = report.evidence("package install output\n" * 1000
            + "locator.selectOption: Timeout 30000ms exceeded.\nCall log:\n"
            + "  - waiting for getByLabel('Mute duration unit')\n\n"
            + "    at file:///fixture/chatFlags.mjs:79:66 {\n  name: 'TimeoutError'\n}\n")
        self.assertIn("locator.selectOption", data["errorExcerpt"])
        self.assertIn("Mute duration unit", data["errorExcerpt"])
        self.assertIn("chatFlags.mjs:79:66", data["errorExcerpt"])
        self.assertLess(len(data["errorExcerpt"]), 1000)

    def test_real_archive_headers_are_checked_without_extraction(self):
        self.assertEqual(len(report.binaries(archive())), 2)
        for data in (archive(("ch",)), archive(machine=183), archive(link=True),
                     archive(("../ch", "contact-hub")), archive(("ch", "ch"))):
            with self.subTest(), self.assertRaises(ValueError):
                report.binaries(data)

    def test_green_job_cannot_hide_missing_or_failed_evidence(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "result.zip"
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("quick.txt", "UI and Python verification: success\n")
            self.assertEqual(len(report.inspect_artifact(path, "quick")["errors"]), 2)
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("quick.txt", "UI and Python verification: failure\n")
                z.writestr("quick.log", "127 passed in 1s\n")
                z.writestr("browser.log", "Chromium passed\n")
            self.assertTrue(report.inspect_artifact(path, "quick")["errors"])

    def test_duplicate_zip_member_basename_is_ambiguous(self):
        with tempfile.TemporaryDirectory() as temp:
            path = Path(temp) / "result.zip"
            with zipfile.ZipFile(path, "w") as z:
                z.writestr("one/quick.txt", "success")
                z.writestr("two/quick.txt", "success")
            with self.assertRaises(ValueError):
                report.inspect_artifact(path, "quick")

    def test_rust_requires_one_actual_native_host_boundary_marker(self):
        # A green Cargo zero-match summary or ordinary workspace summary is not
        # evidence that the dependency-heavy ignored integration ran.
        marker = report.NATIVE_HOST_BOUNDARY_MARKER
        for log, valid in (("test result: ok. 0 passed; 0 failed; 0 ignored;\n", False),
                           ("test result: ok. 20 passed; 0 failed; 1 ignored;\n", False),
                           (marker.replace("passed=1", "passed=0") + "\n", False),
                           (marker + "\n" + marker + "\n", False),
                           (marker + "\n", True),
                           ("test result: ok. 1 passed; 0 failed; 0 ignored;\n" * 120
                            + marker + "\n", True)):
            with self.subTest(log=log), tempfile.TemporaryDirectory() as temp:
                path = Path(temp) / "result.zip"
                with zipfile.ZipFile(path, "w") as z:
                    z.writestr("rust.txt", "Rust and fake conformance verification: success\n")
                    z.writestr("rust.log", log)
                    z.writestr("native-media.log", report.PROFILE_PHOTO_SMOKE_MARKER + "\n")
                    z.writestr("contact-hub-linux-x86_64.tar.gz", archive().getvalue())
                data = report.inspect_artifact(path, "rust")
                self.assertEqual(not data["errors"], valid)
                if valid:
                    self.assertIn(marker, data["logs"]["rust.log"]["summaries"])

    def test_native_media_requires_exactly_one_genuine_profile_photo_marker(self):
        marker = report.PROFILE_PHOTO_SMOKE_MARKER
        for log, valid in (("Native media passed\n", False),
                           (marker.replace("PASS", "FAIL") + "\n", False),
                           (marker + "\n" + marker + "\n", False),
                           (marker + " suffix\n", False),
                           (marker + "\n", True),
                           ("test result: ok. 1 passed;\n" * 120 + marker + "\n", True)):
            with self.subTest(log=log), tempfile.TemporaryDirectory() as temp:
                path = Path(temp) / "result.zip"
                with zipfile.ZipFile(path, "w") as z:
                    z.writestr("rust.txt", "Rust and fake conformance verification: success\n")
                    z.writestr("rust.log", report.NATIVE_HOST_BOUNDARY_MARKER + "\n")
                    z.writestr("native-media.log", log)
                    z.writestr("contact-hub-linux-x86_64.tar.gz", archive().getvalue())
                data = report.inspect_artifact(path, "rust")
                self.assertEqual(not data["errors"], valid)
                if valid:
                    self.assertIn(marker, data["logs"]["native-media.log"]["summaries"])


if __name__ == "__main__":
    unittest.main()
