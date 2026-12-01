# PS3 ELF reader and function discovery (Rust migration)

An independent Rust library and `ps3elf` command-line tool matching the metadata
read by `../ps3elf.py` and function discovery in `../functions.py`.
The analyzer is available as an opt-in backend of `../recomp.py`. This is not a
Rust game executable: instruction translation and C++ generation remain Python,
the default analysis backend is Python, and the CMake game build is unchanged.

## Scope

- Big-endian ELF64/PPC64 headers, load segments and section records.
- File-backed guest address translation, big-endian u32 reads and Latin-1 strings.
- The ELF entry function descriptor and its TOC.
- F1CE's `.opd` function descriptors (section index 20, including stripped ELFs).
- PS3 PRX function imports, guest patch slots and SHA-1-derived NID name lookup
  using the existing `../nid_names.txt`, embedded at compile time.
- Optional function discovery from OPD descriptors, direct `bl`/`bla` targets and
  the entry descriptor; sorted bounds are clipped to their containing sections.
- Import-thunk matching with `oris`/`addis` and signed `lwz` immediates. Matches
  reference the existing imports by index, including imports with unknown names.

The reader deliberately targets F1CE's executable layout, not arbitrary PS3 ELFs.
It requires section headers, `.opd` at index 20 and a PS3 PRX parameter segment.
Function discovery also uses the same fixed code-section indices (1, 2, 3) and
32-byte import-thunk section (4) as Python. It preserves the `opd` > `call` >
`entry` reason precedence, skips get-PC calls and non-code targets, wraps branch
and slot arithmetic to 32 bits, and retains unmatched stubs with a null index.
Conditional and indirect calls are not additional sources of function starts in
this pass. Only the opcode fields needed for discovery are decoded, not the full
instruction set. Extended ELF table numbering and SELF decryption are not implemented.
`ParseError` reports malformed or unsupported files instead of following unchecked
file/guest pointers. BSS is never treated as file-backed memory. Import descriptor
sizes must advance within the declared table; strings and reads cannot cross a
load segment's file-backed extent. These checks are intentionally stricter than
the Python reference on malformed input.

## Build and test

Requires a working Rust 1.85+ toolchain and its platform linker. Run from the
repository root; no game data is needed for the tests:

```sh
cargo test --manifest-path tools/ps3elf-rs/Cargo.toml --locked
cargo fmt --manifest-path tools/ps3elf-rs/Cargo.toml --all -- --check
cargo clippy --manifest-path tools/ps3elf-rs/Cargo.toml --all-targets --locked -- -D warnings
```

On Windows, the MSVC toolchain needs the Visual C++ build tools and Windows SDK;
alternatively use a complete `x86_64-pc-windows-gnu` Rust toolchain and MinGW
linker. Use `cargo +<installed-toolchain>` when no default toolchain is selected.
Neither a repository override nor a change to the user's Rust default is needed.

For the tested GNU 1.98.1 installation, this pure-Rust crate also builds with
Rust's bundled linker and self-contained libraries, without an external C linker.
In a fresh PowerShell session (these variables affect only that session):

```powershell
$toolchain = '1.98.1-x86_64-pc-windows-gnu'
$sysroot = rustup run $toolchain rustc --print sysroot
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER = Join-Path $sysroot 'lib\rustlib\x86_64-pc-windows-gnu\bin\rust-lld.exe'
$env:RUSTFLAGS = '-Clinker-flavor=ld.lld -Clink-self-contained=yes'
rustup run $toolchain cargo test --manifest-path tools/ps3elf-rs/Cargo.toml --locked
rustup run $toolchain cargo clippy --manifest-path tools/ps3elf-rs/Cargo.toml --all-targets --locked -- -D warnings
rustup run $toolchain cargo fmt --manifest-path tools/ps3elf-rs/Cargo.toml --all -- --check
```

The Rust integration tests build tiny synthetic ELF files in memory, test normal
metadata and guest reads, reject corrupt/truncated files, exercise deterministic
mutations, verify discovery bounds and stub matching, and check the command-line
tool. Discovery rejects partial instruction words/thunks, fileless instruction
sections and invalid address ranges rather than reading beyond them. Fixtures contain no game bytes and
are not checked in as binary ELF files.

## Inspect and compare

```sh
cargo build --manifest-path tools/ps3elf-rs/Cargo.toml --locked
tools/ps3elf-rs/target/debug/ps3elf input/EBOOT.elf
tools/ps3elf-rs/target/debug/ps3elf --discover input/EBOOT.elf
python tools/compare_ps3elf.py --rust-bin tools/ps3elf-rs/target/debug/ps3elf
python tools/compare_ps3elf.py --rust-bin tools/ps3elf-rs/target/debug/ps3elf input/EBOOT.elf
python tools/compare_ps3elf.py --discover --rust-bin tools/ps3elf-rs/target/debug/ps3elf input/EBOOT.elf
```

On Windows, add `.exe` to the binary path. If building with an explicit
`--target <triple>`, the binary is under `target/<triple>/debug/` instead.

The CLI requires one explicit decrypted ELF path and emits JSON to stdout;
diagnostics go to stderr and failures return a nonzero exit code. JSON contains
the entry descriptor, all load segments and sections, all OPD descriptors and all
imports (unknown names are `null`). It contains metadata, not executable bytes;
do not commit dumps from the game.

`--discover` adds a `discovery` object, leaving the default metadata JSON unchanged.
`discovery.functions` contains `{start, end, kind}` records in ascending address
order. `discovery.stubs` contains `{address, import_index}` records; an unmatched
stub has a null index. Discovery errors fail before any JSON is written.

The comparison script checks independently generated synthetic fixtures against
the unmodified Python reference, then any local ELF paths supplied. Without flags
it checks three parser fixtures; `--discover` checks nine discovery fixtures and
compares the full metadata plus every function bound, kind and stub import index.
It preserves import/descriptor ordering. No game
files are copied, embedded or changed. Additional images such as `input/ONLINE.elf`
can be supplied explicitly if available.

## Validation

Verified on Windows x86-64 with Rust 1.98.1 GNU and the bundled linker:

- 44 integration tests passed (21 parser, 17 discovery and 6 command-line tests).
- `cargo fmt --check` and Clippy with warnings denied passed.
- Exact JSON metadata parity with Python passed for all three synthetic fixtures.
- Exact metadata parity passed for the local `input/EBOOT.elf`: 4 load segments,
  46 sections, 18,842 OPD descriptors and 139 imports, including names and slots.
- Exact discovery parity passed for all nine synthetic discovery fixtures and the
  local `input/EBOOT.elf`: 19,070 functions (18,842 OPD and 228 call starts), with
  identical bounds/kinds, and 139 matched import stubs with identical indices.
- The backend adapter and generator/comparison checks passed 28 Python unit tests
  using synthetic inputs and mocked analyzer reports; these do not require Rust
  or any game files.
- Full local EBOOT generation through both backends produced 52 files totaling
  95,599,259 bytes, all byte-for-byte identical. Existing `generated/` contents
  and timestamps were unchanged during that comparison.

No game-derived fixture or metadata dump is committed. Linux and `ONLINE.elf`
have not been validated in this stage.

## Use in the recompiler

From the repository root, after building the analyzer (add `.exe` to the binary
path on Windows):

```sh
python tools/recomp.py
python tools/recomp.py --backend python
python tools/recomp.py --backend rust --rust-bin tools/ps3elf-rs/target/debug/ps3elf
python tools/recomp.py online --backend rust --rust-bin tools/ps3elf-rs/target/debug/ps3elf
```

The first two commands preserve the original Python analysis path. Selecting Rust
requires an explicit `--rust-bin`: there is no automatic Cargo build, toolchain
change, binary search or fallback to Python. Rebuild the analyzer after changing
its source or `../nid_names.txt` (the name table is embedded at compile time).

`../rust_analysis.py` launches the analyzer once with `--discover`, validates the
returned JSON, and constructs the existing `PS3Elf`/`Import` objects around the
local ELF bytes. It does not call Python's ELF loader or function discovery.
Stub references reuse the exact import instances because C++ generation uses
their object identity to assign HLE indices. Malformed reports, analyzer failures
and unmatched stubs stop before generating output. Guest memory reads, the full
PPC decoder, jump-table resolution, external-branch splitting and C++ emission
still run in Python.

`--input <ELF>` overrides the selected image's input and `--output-dir <directory>`
overrides its output directory. The `online` positional argument still disables
offline-only hooks and sets `g_online_image`, even with a custom output directory.
Without overrides the paths stay `input/EBOOT.elf` -> `generated/` and
`input/ONLINE.elf` -> `generated_online/`.

Tests and a full generation comparison:

```sh
python -m unittest discover -s tools/tests -v
python tools/compare_recomp.py --rust-bin tools/ps3elf-rs/target/debug/ps3elf
python tools/compare_recomp.py online --rust-bin tools/ps3elf-rs/target/debug/ps3elf
```

The comparison tool runs both generators in separate temporary directories,
checks the complete generated file sets and every byte (including the header,
import/function tables and report), then removes those temporary outputs. It
does not modify either normal generated directory. Full comparison requires the
local game's ELF; the unit tests do not. A custom synthetic/local input can be
supplied with `--input <ELF>`.

## Next stage

Keep Python as the default/reference until parser/discovery and full-generation
parity is established for each input image/platform. Further migration can move
more analysis, such as PPC decoding or jump-table discovery, behind the same
comparison checks. This crate does not generate Rust PPU code or link Rust into
the game's runtime.
