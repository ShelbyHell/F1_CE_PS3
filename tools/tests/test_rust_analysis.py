import copy
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

from backend_fixtures import write_inputs
import functions
import ps3elf
import rust_analysis


class RustAnalysisTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="rust-analysis-test-")
        self.addCleanup(folder.cleanup)
        self.source, self.binary, self.report = write_inputs(Path(folder.name))

    def invoke(self, report=None):
        payload = json.dumps(self.report if report is None else report).encode()
        with mock.patch.object(rust_analysis.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, payload, b"")):
            return rust_analysis.load(self.source, self.binary)

    def test_reconstructs_the_original_object_contract(self):
        expected = ps3elf.load(self.source)
        actual = self.invoke()
        self.assertEqual(actual.elf, expected)
        bounds, stubs = functions.discover(expected)
        self.assertEqual(actual.functions, bounds)
        for address, imp in actual.stubs.items():
            self.assertEqual(imp, stubs[address])
            self.assertTrue(any(imp is original for original in actual.elf.imports))
        self.assertIsNone(actual.elf.imports[1].name)

    def test_never_calls_the_python_loader_or_discovery(self):
        with mock.patch.object(ps3elf, "load", side_effect=AssertionError("Python parser called")), \
                mock.patch.object(functions, "discover", side_effect=AssertionError("Python discovery called")):
            self.assertEqual(len(self.invoke().functions), 5)

    def test_executes_an_argument_list_with_explicit_discovery_and_no_shell(self):
        result = subprocess.CompletedProcess([], 0, json.dumps(self.report).encode(), b"")
        with mock.patch.object(rust_analysis.subprocess, "run", return_value=result) as run:
            rust_analysis.load(self.source, self.binary)
        run.assert_called_once_with([str(self.binary.resolve()), "--discover", "--", str(self.source.resolve())],
                                    capture_output=True, timeout=60, check=False)

    def test_missing_binary_is_actionable(self):
        with self.assertRaisesRegex(rust_analysis.RustAnalysisError, "build tools/ps3elf-rs first"):
            rust_analysis.load(self.source, self.binary.with_name("missing.exe"))

    def test_process_errors_do_not_fall_back(self):
        for error in [OSError("cannot launch"), subprocess.TimeoutExpired("ps3elf", 60)]:
            with self.subTest(error=type(error).__name__), \
                    mock.patch.object(rust_analysis.subprocess, "run", side_effect=error), \
                    self.assertRaisesRegex(rust_analysis.RustAnalysisError, "cannot run Rust analyzer"):
                rust_analysis.load(self.source, self.binary)

    def test_nonzero_exit_preserves_diagnostic(self):
        result = subprocess.CompletedProcess([], 2, b"", b"unsupported input")
        with mock.patch.object(rust_analysis.subprocess, "run", return_value=result), \
                self.assertRaisesRegex(rust_analysis.RustAnalysisError, "failed \\(2\\): unsupported input"):
            rust_analysis.load(self.source, self.binary)

    def test_invalid_json_is_rejected(self):
        for payload in [b"not json", b"\xff"]:
            with self.subTest(payload=payload), \
                    mock.patch.object(rust_analysis.subprocess, "run", return_value=subprocess.CompletedProcess([], 0, payload, b"")), \
                    self.assertRaisesRegex(rust_analysis.RustAnalysisError, "valid JSON"):
                rust_analysis.load(self.source, self.binary)

    def test_missing_discovery_is_rejected(self):
        report = copy.deepcopy(self.report)
        del report["discovery"]
        with self.assertRaisesRegex(rust_analysis.RustAnalysisError, "rebuild the analyzer"):
            self.invoke(report)

    def test_invalid_import_indices_are_rejected(self):
        for value in [-1, True, "0", 3, 1 << 64]:
            report = copy.deepcopy(self.report)
            report["discovery"]["stubs"][0]["import_index"] = value
            with self.subTest(value=value), self.assertRaises(rust_analysis.RustAnalysisError):
                self.invoke(report)

    def test_incomplete_or_reordered_stubs_are_rejected(self):
        for change in ("remove", "reorder", "missing-index"):
            report = copy.deepcopy(self.report)
            stubs = report["discovery"]["stubs"]
            if change == "remove":
                stubs.pop()
            elif change == "reorder":
                stubs.reverse()
            else:
                del stubs[0]["import_index"]
            with self.subTest(change=change), self.assertRaises(rust_analysis.RustAnalysisError):
                self.invoke(report)

    def test_unmatched_stub_is_preserved_as_none(self):
        report = copy.deepcopy(self.report)
        report["discovery"]["stubs"][0]["import_index"] = None
        analysis = self.invoke(report)
        self.assertIsNone(next(iter(analysis.stubs.values())))

    def test_bad_function_order_kinds_and_bounds_are_rejected(self):
        for key, value in [("start", True), ("start", 0), ("end", 0), ("end", 0x10300), ("kind", "guess")]:
            report = copy.deepcopy(self.report)
            report["discovery"]["functions"][0][key] = value
            with self.subTest(key=key, value=value), self.assertRaises(rust_analysis.RustAnalysisError):
                self.invoke(report)
        report = copy.deepcopy(self.report)
        report["discovery"]["functions"].reverse()
        with self.assertRaises(rust_analysis.RustAnalysisError):
            self.invoke(report)

    def test_missing_entry_and_inconsistent_bounds_are_rejected(self):
        for change in ("entry", "bound"):
            report = copy.deepcopy(self.report)
            if change == "entry":
                report["discovery"]["functions"].pop(0)
            else:
                report["discovery"]["functions"][0]["end"] -= 4
            with self.subTest(change=change), self.assertRaises(rust_analysis.RustAnalysisError):
                self.invoke(report)

    def test_invalid_metadata_and_entry_descriptor_are_rejected(self):
        for change in ("segments", "sections", "descriptor", "file-range", "library"):
            report = copy.deepcopy(self.report)
            if change == "segments":
                report["segments"] = None
            elif change == "sections":
                report["sections"] = []
            elif change == "descriptor":
                report["entry_descriptor"]["toc"] += 4
            elif change == "file-range":
                report["segments"][0]["offset"] = 1 << 63
            else:
                report["imports"][0]["library"] = 0
            with self.subTest(change=change), self.assertRaises(rust_analysis.RustAnalysisError):
                self.invoke(report)


if __name__ == "__main__":
    unittest.main()
