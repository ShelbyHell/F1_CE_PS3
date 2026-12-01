"""Compare Rust ELF metadata/discovery with Python; no game bytes are written out."""

import argparse
from dataclasses import asdict
import json
from pathlib import Path
import struct
import subprocess
import tempfile

import functions as function_discovery
import ps3elf


SECTION_FIELDS = (
    "name_offset", "kind", "flags", "addr", "offset", "size",
    "link", "info", "align", "entsize",
)


def reference_report(path: Path, *, discover: bool = False) -> dict:
    elf = ps3elf.load(path)
    report = {
        "entry": elf.entry,
        "entry_descriptor": {"entry": elf.u32(elf.entry), "toc": elf.toc},
        "segments": [asdict(segment) for segment in elf.segments],
        "sections": [dict(zip(SECTION_FIELDS, section)) for section in elf.sections],
        "opd_entries": [{"entry": entry, "toc": toc} for entry, toc in elf.opd_entries()],
        "imports": [asdict(imp) for imp in elf.imports],
    }
    if discover:
        bounds, stubs = function_discovery.discover(elf)
        indices = {id(imp): index for index, imp in enumerate(elf.imports)}
        report["discovery"] = {
            "functions": [{"start": start, "end": end, "kind": kind} for start, end, kind in bounds],
            "stubs": [{"address": address, "import_index": None if imp is None else indices[id(imp)]}
                      for address, imp in stubs.items()],
        }
    return report


def synthetic_elf(*, empty_imports: bool = False, latin1: bool = False) -> bytes:
    """Invent a minimal stripped ELF in memory, independently of the Rust tests."""
    base, payload, file_size, shoff = 0x10000, 0x100, 0x400, 0x500
    data = bytearray(shoff + 21 * 64)

    def write(fmt, offset, *values):
        struct.pack_into(">" + fmt, data, offset, *values)

    def va(offset):
        return base + offset - payload

    data[:8] = b"\x7fELF\x02\x02\x01\x66"
    write("HHIQQQIHHHHHH", 16, 2, 21, 1, base, 64, shoff, 0, 64, 56, 2, 64, 21, 0)
    write("IIQQQQQQ", 64, 1, 5, payload, base, base, file_size, file_size + 0x100, 0x100)
    write("IIQQQQQQ", 120, 0x60000002, 0, 0x140, va(0x140), va(0x140), 40, 40, 4)
    write("II", 0x100, 0x10200, 0x18000)
    write("IIII", 0x120, 0x10200, 0x18000, 0x10220, 0x18000)
    start, end = (0, 0) if empty_imports else (va(0x180), va(0x180 + 0x58))
    write("10I", 0x140, 40, 0x1b434cec, 2, 0, 0, 0, start, end, 0, 0)
    for offset, count, nids, slots in [(0x180, 2, 0x220, 0x240), (0x1ac, 1, 0x228, 0x248)]:
        data[offset] = 0x2c
        write("H", offset + 6, count)
        write("III", offset + 0x10, va(0x1e0), va(nids), va(slots))
    data[0x1e0:0x1e7] = b"lib_\xe9\0\0" if latin1 else b"sys_fs\0"
    write("III", 0x220, ps3elf.nid_of("cellFsOpen"), 0xdeadbeef, ps3elf.nid_of("cellAudioInit"))
    write("IIQQQQIIQQ", shoff + 19 * 64, 0, 8, 3, base + file_size, 0xffffffffffffffff, 0x100, 0, 0, 4, 0)
    write("IIQQQQIIQQ", shoff + 20 * 64, 0, 1, 3, va(0x120), 0x120, 16, 0, 0, 4, 0)
    return bytes(data)


def synthetic_discovery_elf(case: str) -> bytes:
    """Invent calls and import thunks independently of the Rust test fixtures."""
    data = bytearray(synthetic_elf(empty_imports=case == "empty-imports", latin1=case == "latin1"))
    shoff = 0x500

    def write(fmt, offset, *values):
        struct.pack_into(">" + fmt, data, offset, *values)

    def va(offset):
        return 0x10000 + offset - 0x100

    def branch(offset, target, *, absolute=False, linked=True, source=None):
        source = va(offset) if source is None else source
        displacement = target if absolute else target - source
        write("I", offset, (18 << 26) | (displacement & 0x3fffffc) | (int(absolute) << 1) | int(linked))

    def instruction(opcode, immediate):
        return (opcode << 26) | (12 << 21) | (12 << 16) | (immediate & 0xffff)

    for index, offset, size in [(1, 0x300, 0x10), (2, 0x340, 0x80), (3, 0x3e0, 0x10), (4, 0x400, 0x60)]:
        write("IIQQQQIIQQ", shoff + index * 64, 0, 1, 6, va(offset), offset, size, 0, 0, 4, 0)
        data[offset:offset + size] = bytes.fromhex("60000000") * (size // 4)
    write("I", 0x128, va(0x340))
    for offset, target, absolute, linked in [
        (0x300, 0x350, False, True),
        (0x304, 0x308, False, True),
        (0x308, 0x368, False, False),
        (0x340, 0x360, False, True),
        (0x344, 0x360, False, True),
        (0x348, 0x300, False, True),
        (0x34c, 0x3e0, True, True),
        (0x350, 0x4f0, False, True),
        (0x354, 0x350, False, True),
        (0x3e4, 0x340, False, True),
    ]:
        branch(offset, va(target), absolute=absolute, linked=linked)
    write("I", 0x30c, (16 << 26) | 0x59)
    for index, opcode, slot in [(0, 25, 0x240), (1, 15, 0x244), (2, 25, 0x24c)]:
        offset = 0x400 + index * 32
        write("III", offset, 0x39800000, instruction(opcode, va(slot) >> 16), instruction(32, va(slot)))
        write("I", offset + 28, 0x4e800420)

    if case == "entry-only":
        write("Q", shoff + 20 * 64 + 32, 0)
        write("I", 0x100, va(0x30c))
    elif case == "signed-low":
        write("I", 0x180 + 0x18, 0x18140)
        write("II", 0x404, instruction(15, 2), instruction(32, 0x8140))
    elif case == "stub-order":
        write("I", 0x400, instruction(32, 0x9999))
        write("II", 0x40c, instruction(32, va(0x244)), instruction(25, 2))
        write("I", 0x180 + 0x18, 0x20140)
    elif case == "duplicate-slots":
        write("I", 0x1ac + 0x18, va(0x240))
    elif case == "branch-wrap":
        write("Q", shoff + 3 * 64 + 16, 0xfffffff0)
        write("H", 56, 3)
        write("IIQQQQQQ", 176, 1, 5, 0x3e0, 0xfffffff0, 0xfffffff0, 16, 16, 4)
        branch(0x300, 0xfffffff0, absolute=True)
        branch(0x3e0, va(0x304), source=0xfffffff0)
    elif case == "empty-stubs":
        write("Q", shoff + 4 * 64 + 32, 0)
    return bytes(data)


def compare(binary: Path, path: Path, label: str, *, discover: bool = False) -> None:
    expected = reference_report(path, discover=discover)
    command = [str(binary)] + (["--discover"] if discover else []) + [str(path)]
    result = subprocess.run(command, capture_output=True, check=True)
    actual = json.loads(result.stdout)
    different = [key for key in expected if actual.get(key) != expected[key]]
    unexpected = actual.keys() - expected.keys()
    if different or unexpected:
        raise ValueError(f"{label}: metadata mismatch in {', '.join(different + sorted(unexpected))}")
    extra = ""
    if discover:
        discovery = expected["discovery"]
        unmatched = sum(stub["import_index"] is None for stub in discovery["stubs"])
        extra = f", {len(discovery['functions'])} functions, {len(discovery['stubs'])} stubs ({unmatched} unmatched)"
    print(f"PASS {label}: {len(expected['segments'])} segments, "
          f"{len(expected['sections'])} sections, {len(expected['opd_entries'])} OPD entries, "
          f"{len(expected['imports'])} imports{extra}")


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rust-bin", required=True, type=Path, help="path to the built ps3elf executable")
    parser.add_argument("--discover", action="store_true", help="also compare function bounds, kinds and import-stub indices")
    parser.add_argument("elf", nargs="*", type=Path, help="optional local ELF files (never copied or embedded)")
    args = parser.parse_args()
    binary = args.rust_bin.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="ps3elf-parity-") as folder:
        if args.discover:
            fixtures = [(f"discovery-{case}", synthetic_discovery_elf(case)) for case in (
                "normal", "empty-imports", "latin1", "entry-only", "signed-low",
                "stub-order", "duplicate-slots", "branch-wrap", "empty-stubs",
            )]
        else:
            fixtures = [(label, synthetic_elf(**options)) for label, options in [
                ("synthetic", {}),
                ("synthetic-empty-imports", {"empty_imports": True}),
                ("synthetic-latin1", {"latin1": True}),
            ]]
        for label, data in fixtures:
            path = Path(folder) / f"{label}.elf"
            path.write_bytes(data)
            compare(binary, path, label, discover=args.discover)
    for path in args.elf:
        compare(binary, path.resolve(strict=True), str(path), discover=args.discover)


if __name__ == "__main__":
    main()
