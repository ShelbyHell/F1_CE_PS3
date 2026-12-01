import contextlib
import io
import json
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest import mock

from backend_fixtures import write_inputs
import ps3elf
import recomp
import rust_analysis


class RecompilerBackendTests(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory(prefix="recomp-backend-test-")
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.source, self.binary, self.report = write_inputs(self.root)

    def invoke(self, args):
        with contextlib.redirect_stdout(io.StringIO()):
            recomp.main(args)

    def rust_process(self):
        return mock.patch.object(rust_analysis.subprocess, "run", return_value=subprocess.CompletedProcess(
            [], 0, json.dumps(self.report).encode(), b""))

    def test_default_cli_keeps_the_python_backend_and_original_paths(self):
        with mock.patch.object(recomp.ps3elf, "load") as load, mock.patch.object(recomp, "Recompiler") as rc, \
                mock.patch.object(rust_analysis, "load", side_effect=AssertionError("Rust backend called")):
            self.invoke([])
        load.assert_called_once_with(recomp.ROOT / "input" / "EBOOT.elf")
        rc.assert_called_once_with(load.return_value, output_dir=recomp.ROOT / "generated", online=False)
        rc.return_value.run.assert_called_once_with()

    def test_online_shorthand_preserves_online_paths_and_disables_offline_hooks(self):
        with mock.patch.multiple(recomp, HOOKS=dict(recomp.HOOKS), PROBES=dict(recomp.PROBES), SPIN_LOOPS=set(recomp.SPIN_LOOPS)), \
                mock.patch.object(recomp.ps3elf, "load") as load, mock.patch.object(recomp, "Recompiler") as rc:
            self.invoke(["online"])
            self.assertEqual((recomp.HOOKS, recomp.PROBES, recomp.SPIN_LOOPS), ({}, {}, set()))
        load.assert_called_once_with(recomp.ROOT / "input" / "ONLINE.elf")
        rc.assert_called_once_with(load.return_value, output_dir=recomp.ROOT / "generated_online", online=True)

    def test_invalid_backend_options_fail_before_loading_or_writing(self):
        for args in [["--backend", "rust"], ["--rust-bin", str(self.binary)], ["--backend", "other"], ["typo"]]:
            output = self.root / "untouched"
            with self.subTest(args=args), contextlib.redirect_stderr(io.StringIO()), \
                    mock.patch.object(ps3elf, "load") as load, self.assertRaises(SystemExit) as error:
                self.invoke(args + ["--output-dir", str(output)])
            self.assertEqual(error.exception.code, 2)
            self.assertFalse(output.exists())
            load.assert_not_called()

    def test_missing_analyzer_fails_without_output_or_python_fallback(self):
        output = self.root / "untouched"
        with contextlib.redirect_stderr(io.StringIO()), mock.patch.object(ps3elf, "load") as load, \
                self.assertRaises(SystemExit) as error:
            self.invoke(["--backend", "rust", "--rust-bin", str(self.root / "missing.exe"),
                         "--input", str(self.source), "--output-dir", str(output)])
        self.assertEqual(error.exception.code, 1)
        self.assertFalse(output.exists())
        load.assert_not_called()

    def test_analyzer_failure_does_not_touch_existing_output(self):
        output = self.root / "existing"
        output.mkdir()
        sentinel = output / "ppu_keep.cpp"
        sentinel.write_text("preserve me")
        with mock.patch.object(rust_analysis, "load", side_effect=rust_analysis.RustAnalysisError("bad analyzer")), \
                contextlib.redirect_stderr(io.StringIO()), self.assertRaises(SystemExit) as error:
            self.invoke(["--backend", "rust", "--rust-bin", str(self.binary),
                         "--input", str(self.source), "--output-dir", str(output)])
        self.assertEqual(error.exception.code, 1)
        self.assertEqual(sentinel.read_text(), "preserve me")
        self.assertEqual(list(output.iterdir()), [sentinel])

    def test_backends_generate_identical_cpp_and_preserve_import_identity(self):
        python_output, rust_output = self.root / "python", self.root / "rust"
        self.invoke(["--input", str(self.source), "--output-dir", str(python_output)])
        with self.rust_process(), mock.patch.object(ps3elf, "load", side_effect=AssertionError("Python parser called")), \
                mock.patch.object(recomp, "discover", side_effect=AssertionError("Python discovery called")):
            self.invoke(["--backend", "rust", "--rust-bin", str(self.binary),
                         "--input", str(self.source), "--output-dir", str(rust_output)])
        expected = {path.name: path.read_bytes() for path in python_output.iterdir()}
        actual = {path.name: path.read_bytes() for path in rust_output.iterdir()}
        self.assertEqual(actual, expected)
        self.assertIn(b"hle_call(c, 2)", actual["ppu_imports.cpp"])

    def test_unmatched_imports_fail_before_creating_output(self):
        self.report["discovery"]["stubs"][0]["import_index"] = None
        output = self.root / "untouched"
        with self.rust_process(), contextlib.redirect_stderr(io.StringIO()) as diagnostic, self.assertRaises(SystemExit) as error:
            self.invoke(["--backend", "rust", "--rust-bin", str(self.binary),
                         "--input", str(self.source), "--output-dir", str(output)])
        self.assertEqual(error.exception.code, 1)
        self.assertIn("unmatched import stubs", diagnostic.getvalue())
        self.assertFalse(output.exists())

    def test_image_kind_is_independent_of_custom_output_directory_name(self):
        elf = ps3elf.load(self.source)
        for online, name in [(True, "custom"), (False, "generated_online")]:
            output = self.root / name
            with contextlib.redirect_stdout(io.StringIO()):
                recomp.Recompiler(elf, output_dir=output, online=online).run()
            expected = f"const bool g_online_image = {'true' if online else 'false'};"
            self.assertIn(expected, (output / "ppu_imports.cpp").read_text())

    def test_unchanged_generated_cpp_keeps_its_timestamp(self):
        output = self.root / "nested" / "output"
        args = ["--input", str(self.source), "--output-dir", str(output)]
        self.invoke(args)
        before = {path.name: path.stat().st_mtime_ns for path in output.glob("ppu_*")}
        self.invoke(args)
        self.assertEqual({path.name: path.stat().st_mtime_ns for path in output.glob("ppu_*")}, before)


if __name__ == "__main__":
    unittest.main()
