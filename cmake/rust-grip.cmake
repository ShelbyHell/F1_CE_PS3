# Included only when F1CE_RUST_GRIP=ON. Default builds never look for Rust.
if(NOT CMAKE_SIZEOF_VOID_P EQUAL 8 OR NOT CMAKE_SYSTEM_PROCESSOR MATCHES "^(x86_64|AMD64|amd64)$")
  message(FATAL_ERROR "F1CE_RUST_GRIP currently supports x86-64 Windows/MinGW and Linux only")
endif()
if(WIN32 AND NOT MSVC)
  set(_grip_default_target x86_64-pc-windows-gnu)
elseif(CMAKE_SYSTEM_NAME STREQUAL "Linux")
  set(_grip_default_target x86_64-unknown-linux-gnu)
else()
  message(FATAL_ERROR "F1CE_RUST_GRIP requires the project's MinGW or Linux toolchain")
endif()
set(F1CE_RUST_TARGET "${_grip_default_target}" CACHE STRING "Rust target triple for the optional grip library")
set(F1CE_RUST_TOOLCHAIN "" CACHE STRING "Optional installed rustup toolchain; empty uses the current Cargo toolchain")
if(NOT F1CE_RUST_TARGET STREQUAL _grip_default_target)
  message(FATAL_ERROR "F1CE_RUST_TARGET must match this C++ target: ${_grip_default_target}")
endif()
if(F1CE_RUST_TOOLCHAIN)
  find_program(F1CE_RUSTUP_EXECUTABLE NAMES rustup REQUIRED)
  set(_grip_cargo "${F1CE_RUSTUP_EXECUTABLE}" run "${F1CE_RUST_TOOLCHAIN}" cargo)
else()
  find_program(F1CE_CARGO_EXECUTABLE NAMES cargo REQUIRED)
  set(_grip_cargo "${F1CE_CARGO_EXECUTABLE}")
endif()
execute_process(COMMAND ${_grip_cargo} --version RESULT_VARIABLE _grip_cargo_status
  OUTPUT_QUIET ERROR_VARIABLE _grip_cargo_error TIMEOUT 15)
if(NOT _grip_cargo_status EQUAL 0)
  message(FATAL_ERROR "Cannot run Cargo for F1CE_RUST_GRIP. Select an installed F1CE_RUST_TOOLCHAIN.\n${_grip_cargo_error}")
endif()

set(_grip_source "${CMAKE_CURRENT_SOURCE_DIR}/runtime/grip-rs")
set(_grip_target_dir "${CMAKE_CURRENT_BINARY_DIR}/rust-grip")
set(_grip_archive "${_grip_target_dir}/${F1CE_RUST_TARGET}/release/libf1ce_grip.a")
add_custom_command(OUTPUT "${_grip_archive}"
  COMMAND ${_grip_cargo} build --manifest-path "${_grip_source}/Cargo.toml"
          --locked --offline --release --target "${F1CE_RUST_TARGET}" --target-dir "${_grip_target_dir}"
  DEPENDS "${_grip_source}/Cargo.toml" "${_grip_source}/Cargo.lock" "${_grip_source}/src/lib.rs"
  WORKING_DIRECTORY "${_grip_source}"
  COMMENT "Build stateless Rust grip library (${F1CE_RUST_TARGET})"
  VERBATIM)
add_custom_target(f1ce_rust_grip_build DEPENDS "${_grip_archive}")
add_library(f1ce_rust_grip_archive STATIC IMPORTED GLOBAL)
set_target_properties(f1ce_rust_grip_archive PROPERTIES IMPORTED_LOCATION "${_grip_archive}")
add_dependencies(f1ce_rust_grip_archive f1ce_rust_grip_build)
add_library(f1ce_rust_grip INTERFACE)
if(WIN32)
  # A Rust staticlib bundles compiler_builtins too. Without this ordering, LLD
  # can select its prebuilt i128 helpers for C++ code, pulling Rust unwind-table
  # dependencies into an otherwise panic-abort/no_std library. Let the existing
  # LLVM-MinGW compiler supply its own helpers; do not fake rust_eh_personality.
  execute_process(COMMAND "${CMAKE_CXX_COMPILER}" -print-libgcc-file-name
    OUTPUT_VARIABLE _grip_host_builtins OUTPUT_STRIP_TRAILING_WHITESPACE
    RESULT_VARIABLE _grip_builtins_status ERROR_VARIABLE _grip_builtins_error)
  if(NOT _grip_builtins_status EQUAL 0 OR NOT EXISTS "${_grip_host_builtins}")
    message(FATAL_ERROR "Cannot find the C++ compiler's native builtins for Rust grip: ${_grip_builtins_error}")
  endif()
  target_link_libraries(f1ce_rust_grip INTERFACE "${_grip_host_builtins}")
endif()
target_link_libraries(f1ce_rust_grip INTERFACE f1ce_rust_grip_archive)
