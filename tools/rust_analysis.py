"""Adapt the Rust analyzer's JSON to the existing recompiler's Python objects."""

from dataclasses import dataclass
import json
from pathlib import Path
import struct
import subprocess

import ps3elf
from functions import CODE_SECTIONS, STUB_SECTION, STUB_SIZE


SECTION_FIELDS = (
    "name_offset", "kind", "flags", "addr", "offset", "size",
    "link", "info", "align", "entsize",
)
U32_END = 1 << 32


class RustAnalysisError(ValueError):
    """The explicitly selected Rust backend could not provide usable analysis."""


@dataclass
class Analysis:
    elf: ps3elf.PS3Elf
    functions: list[tuple[int, int, str]]
    stubs: dict[int, ps3elf.Import | None]


def _object(value, label):
    if not isinstance(value, dict):
        raise RustAnalysisError(f"invalid Rust report: {label} must be an object")
    return value


def _array(value, label):
    if not isinstance(value, list):
        raise RustAnalysisError(f"invalid Rust report: {label} must be an array")
    return value


def _uint(value, bits, label):
    if type(value) is not int or not 0 <= value < (1 << bits):
        raise RustAnalysisError(f"invalid Rust report: {label} must be a u{bits}")
    return value


def _field(record, key, bits):
    return _uint(record.get(key), bits, key)


def _string(value, label):
    if not isinstance(value, str):
        raise RustAnalysisError(f"invalid Rust report: {label} must be a string")
    return value


def _file_range(data, offset, size, label):
    if size and offset + size > len(data):
        raise RustAnalysisError(f"invalid Rust report: {label} exceeds the ELF file")


def _section_range(elf, index, stride):
    address, _, size = elf.section(index)
    if address >= U32_END or address + size > U32_END or size % stride:
        raise RustAnalysisError("invalid Rust report: discovery section range")
    if size and elf.sections[index][1] != 1:
        raise RustAnalysisError("invalid Rust report: fileless discovery section")
    return address, address + size


def _entry_word(elf, address):
    for segment in elf.segments:
        if segment.vaddr <= address and address + 4 <= segment.vaddr + segment.filesz:
            return struct.unpack_from(">I", elf.data, segment.offset + address - segment.vaddr)[0]
    raise RustAnalysisError("invalid Rust report: entry descriptor is not file-backed")


def _decode_report(data: bytes, report) -> Analysis:
    report = _object(report, "report")
    entry = _field(report, "entry", 64)
    descriptor = _object(report.get("entry_descriptor"), "entry_descriptor")
    entry_code, toc = _field(descriptor, "entry", 32), _field(descriptor, "toc", 32)
    segments = []
    for record in _array(report.get("segments"), "segments"):
        record = _object(record, "segment")
        segment = ps3elf.Segment(*(_field(record, key, 32 if key == "flags" else 64)
                                  for key in ("vaddr", "offset", "filesz", "memsz", "flags")))
        if segment.filesz > segment.memsz or segment.vaddr + segment.memsz >= (1 << 64):
            raise RustAnalysisError("invalid Rust report: segment memory range")
        _file_range(data, segment.offset, segment.filesz, "segment")
        segments.append(segment)
    sections = []
    for record in _array(report.get("sections"), "sections"):
        record = _object(record, "section")
        section = tuple(_field(record, key, 32 if key in ("name_offset", "kind", "link", "info") else 64)
                        for key in SECTION_FIELDS)
        if section[1] not in (0, 8):
            _file_range(data, section[4], section[5], "section")
        sections.append(section)
    if len(sections) <= ps3elf.OPD_SECTION:
        raise RustAnalysisError("invalid Rust report: missing F1CE sections")
    imports = []
    for record in _array(report.get("imports"), "imports"):
        record = _object(record, "import")
        name = record.get("name")
        if name is not None:
            _string(name, "import name")
        imports.append(ps3elf.Import(_string(record.get("library"), "library"),
                                    _field(record, "nid", 32), _field(record, "stub_slot", 32), name))
    elf = ps3elf.PS3Elf(data, entry, segments, sections, imports, toc)
    if _entry_word(elf, entry) != entry_code or _entry_word(elf, entry + 4) != toc:
        raise RustAnalysisError("invalid Rust report: entry descriptor differs from the ELF")

    discovery = _object(report.get("discovery"), "discovery (rebuild the analyzer with --discover support)")
    ranges = [_section_range(elf, index, 4) for index in CODE_SECTIONS]
    functions = []
    previous = -1
    for record in _array(discovery.get("functions"), "functions"):
        record = _object(record, "function")
        start, end, kind = _field(record, "start", 32), _field(record, "end", 64), record.get("kind")
        if (kind not in ("opd", "call", "entry") or start <= previous or end <= start
                or not any(lo <= start < end <= hi for lo, hi in ranges)):
            raise RustAnalysisError("invalid Rust report: function kind, order or bounds")
        functions.append((start, end, kind))
        previous = start
    starts = {start for start, _, _ in functions}
    if entry_code not in starts:
        raise RustAnalysisError("invalid Rust report: entry function is missing")
    for index, (start, end, _) in enumerate(functions):
        section_end = next(hi for lo, hi in ranges if lo <= start < hi)
        next_start = functions[index + 1][0] if index + 1 < len(functions) else section_end
        if end != min(next_start, section_end):
            raise RustAnalysisError("invalid Rust report: inconsistent function bounds")

    stub_start, stub_end = _section_range(elf, STUB_SECTION, STUB_SIZE)
    records = _array(discovery.get("stubs"), "stubs")
    if len(records) != (stub_end - stub_start) // STUB_SIZE:
        raise RustAnalysisError("invalid Rust report: incomplete import-stub table")
    stubs = {}
    for index, record in enumerate(records):
        record = _object(record, "stub")
        address = _field(record, "address", 32)
        if address != stub_start + index * STUB_SIZE or "import_index" not in record:
            raise RustAnalysisError("invalid Rust report: import-stub address or index is missing")
        import_index = record["import_index"]
        if import_index is not None:
            import_index = _uint(import_index, 64, "import_index")
            if import_index >= len(imports):
                raise RustAnalysisError("invalid Rust report: import_index is out of range")
        # Reuse these exact instances: recomp.py associates imports through id().
        stubs[address] = None if import_index is None else imports[import_index]
    return Analysis(elf, functions, stubs)


def load(path: Path, rust_bin: Path) -> Analysis:
    """Run the selected analyzer; never invoke Cargo or fall back to Python."""
    path, rust_bin = Path(path).resolve(), Path(rust_bin).resolve()
    if not rust_bin.is_file():
        raise RustAnalysisError(f"Rust analyzer not found: {rust_bin}; build tools/ps3elf-rs first")
    data = path.read_bytes()
    try:
        result = subprocess.run([str(rust_bin), "--discover", "--", str(path)],
                                capture_output=True, timeout=60, check=False)
    except (OSError, subprocess.TimeoutExpired) as error:
        raise RustAnalysisError(f"cannot run Rust analyzer: {error}") from error
    if result.returncode:
        diagnostic = result.stderr.decode("utf-8", errors="replace").strip()
        raise RustAnalysisError(f"Rust analyzer failed ({result.returncode}): {diagnostic}")
    try:
        report = json.loads(result.stdout)
    except (ValueError, UnicodeError) as error:
        raise RustAnalysisError("Rust analyzer did not return valid JSON") from error
    return _decode_report(data, report)
