"""Synthetic, game-independent inputs shared by Python backend tests."""

from pathlib import Path
import struct
import sys

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))

from compare_ps3elf import reference_report, synthetic_discovery_elf  # noqa: E402


def matched_elf() -> bytes:
    data = bytearray(synthetic_discovery_elf("normal"))
    # Match the third thunk to the third import so it can actually be generated.
    struct.pack_into(">I", data, 0x448, (32 << 26) | (12 << 21) | (12 << 16) | 0x148)
    return bytes(data)


def write_inputs(folder: Path):
    source = folder / "synthetic с пробелами.elf"
    source.write_bytes(matched_elf())
    binary = folder / "rust analyzer with spaces.exe"
    binary.write_bytes(b"")  # subprocess is mocked in unit tests
    return source, binary, reference_report(source, discover=True)
