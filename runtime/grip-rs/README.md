# Optional Rust grip runtime

The first Rust library linked into the game runtime. It replaces only four
stateless functions in `../slick_tuning.h` when CMake's `F1CE_RUST_GRIP` is ON:

- `modern_grip` -> `f1ce_grip_modern`
- `w11_grip` -> `f1ce_grip_w11`
- `compound_grip` -> `f1ce_grip_compound`
- `thermal_grip_factor` -> `f1ce_grip_thermal`

**The default is OFF.** Normal game builds retain the original inline C++
formulas and do not search for Cargo or rustup. The handling presets, constants,
call sites and eligibility checks have not changed. This is not a new handling
model: `F1CE_HANDLING` and compound selection continue to work as before.

The rest of the physics, wheel/brake thermal integration, guest memory,
PPU/SPU execution, synchronization and rendering remain C++.

## ABI and numerical contract

`../grip_ffi.h` declares the by-value C ABI. Axle grip is a C-layout pair of
32-bit floats; scalar results are floats. Compound IDs are u32 values:
baseline 0, soft 1, hard 2. Other raw ABI values fall back to baseline, rather
than being converted to a Rust enum with an invalid discriminant.

The crate has no dependencies and builds as a `no_std` static library with
panic-abort. There are no allocations, guest/host pointers in the exported
interface, mutable globals, threads or operating-system calls in the formulas.
An unexpected panic calls the application's C `abort`; it never unwinds through
C++ or loops indefinitely. No Rust standard library or extra runtime DLL is
needed by the four formulas.

Operations and constants mirror C++. Comparison helpers deliberately retain
C++ `std::min`/`std::max` ordering: substituting Rust's NaN-ignoring float min/max
would change the existing NaN behavior. The test contract is:

- finite outputs: absolute difference at most **1e-6**, fixed before testing;
- NaN results: the same classification, not a particular payload or sign;
- infinities and signed zeros: matching values/signs where returned.

Bitwise identity is not required: the game's C++ compiler enables FMA
contraction, while this Rust library uses ordinary float operations. Do not
change physics constants or widen the tolerance to hide a regression.

## Build

Use the project's normal compiler/toolchain arguments with a separate build
directory. For the Windows MinGW build, for example:

```sh
cmake -S . -B build-grip-rust -G Ninja -DCMAKE_TOOLCHAIN_FILE=cmake/windows-llvm-mingw.cmake -DF1CE_RUST_GRIP=ON
cmake --build build-grip-rust --target f1ce check_tuning check_grip_parity -j 4
ctest --test-dir build-grip-rust --output-on-failure
```

If the compiler is not at the toolchain file's default location, also pass the
usual `-DLLVM_MINGW=<directory>`. When no default Rust toolchain is selected, add
an explicit installed toolchain, quoting the whole argument in PowerShell:

```sh
cmake -S . -B build-grip-rust -DF1CE_RUST_GRIP=ON "-DF1CE_RUST_TOOLCHAIN=1.98.1-x86_64-pc-windows-gnu"
```

This does not select or install a global default toolchain. CMake builds Cargo's
release archive under `<build>/rust-grip/` using `--locked --offline`. Install the
required Rust compiler/target separately; the project never downloads one.
The library needs Rust 1.85+ and uses `x86_64-pc-windows-gnu` for MinGW or
`x86_64-unknown-linux-gnu` for Linux. `F1CE_RUST_TARGET` must match the C++ target.
The Windows library does not pull in Rust's GCC/MSVCRT standard-library runtime;
the existing LLVM-MinGW/UCRT C++ application remains the final linker owner.
Rust is compiled separately from the existing C++ PGO/ThinLTO flags.

On MinGW, the CMake interface puts the host compiler's builtins archive before
the Rust staticlib. This prevents the latter's bundled prebuilt i128 helpers
from introducing Rust unwind-personality dependencies into a C++ application.
No dummy exception handler is provided; the original compiler owns those helpers.

For the unchanged C++ path, use a separate build with `-DF1CE_RUST_GRIP=OFF`,
build `check_tuning`, and run CTest there. No Rust tools are needed for that build.
Cross-built test executables must be run on their target OS or with a suitable
emulator; CTest on Windows cannot directly execute a Linux binary.

## Tests

```sh
cargo test --manifest-path runtime/grip-rs/Cargo.toml --locked --offline --lib
cargo fmt --manifest-path runtime/grip-rs/Cargo.toml --all -- --check
cargo clippy --manifest-path runtime/grip-rs/Cargo.toml --all-targets --locked --offline -- -D warnings
```

Use `rustup run <installed-toolchain> cargo ...` if no default is selected. The
Cargo unit-test executable needs that toolchain's usual host linker (the
self-contained GNU linker setup in `tools/ps3elf-rs/README.md` also works).
Building the `no_std` archive itself does not invoke a C linker.

With `F1CE_RUST_GRIP=ON`, `check_tuning` exercises the actual C++ wrappers calling
Rust. `check_grip_parity` deliberately does **not** define that macro: it calls
the untouched C++ formulas and Rust exports side by side. It tests boundaries
and their adjacent float values, physical ranges, deterministic random bit
patterns, infinities, NaNs, subnormals and both IEEE and FTZ/DAZ modes. It also
checks the C aggregate ABI, native i128-helper linkage and unknown compound fallback. No game files are
required by these tests.

## Validation

Windows x86-64, Rust 1.98.1 GNU and LLVM-MinGW Clang 23.1.3:

- Eight Rust unit tests passed; formatting and Clippy with warnings denied passed.
- The existing `check_tuning` test passed with both CMake options OFF and ON.
- C++/Rust parity passed **8,030,228** comparisons, including 5,782 NaN pairs.
  Maximum observed finite absolute error: **2.384186e-7**, below 1e-6.
- The native Rust-enabled tuning test links without an extra Rust/GCC DLL.
- Full game executables built successfully with the option OFF and ON from the
  same source/toolchain configuration. The Rust game retains all four grip
  symbols and uses the C++ compiler's native i128 helpers.
- Three isolated Vulkan/Silverstone smoke runs passed: C++ Modern, Rust Modern
  and Rust W11, all with soft tyres and realistic fuel/wear. Each reached the
  race, executed grip physics, wrote over 200 telemetry rows and exited normally
  25 seconds after the first race scene. Saves and shader caches were copied;
  the original `build-win/f1ce.exe` was unchanged.

The short Modern runs reached roughly 30 fps in their later samples with both
backends. That is a smoke comparison, not a statistically controlled benchmark.
Linux execution, long races and long-run performance validation remain untested.
No FPS improvement is claimed by this migration.
