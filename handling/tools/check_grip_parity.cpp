// The C++ implementation stays active here; Rust is called through its C ABI.
#ifdef F1CE_RUST_GRIP
#error "Compile this reference test without F1CE_RUST_GRIP"
#endif
#include "slick_tuning.h"
#include "grip_ffi.h"
#include <bit>
#include <cstddef>
#include <iomanip>
#include <immintrin.h>
#include <iostream>
#include <limits>

static_assert(sizeof(float) == 4 && sizeof(F1ceGripAxle) == 8);
static_assert(alignof(F1ceGripAxle) == alignof(float) && offsetof(F1ceGripAxle, rear) == 4);

namespace {
constexpr double absolute_tolerance = 1.0e-6; // Fixed before measuring, not widened on failures.
uint64_t comparisons = 0;
uint64_t nan_comparisons = 0;
double max_error = 0.0;

__attribute__((noinline)) __int128 native_divide(__int128 left, __int128 right) {
    return left / right;
}

bool compare(const char* name, float input, float reference, float rust) {
    ++comparisons;
    if (std::isnan(reference) && std::isnan(rust)) {
        ++nan_comparisons;
        return true; // NaN payload and sign are not a cross-language contract.
    }
    if (reference == rust) {
        if (reference != 0.0f || std::signbit(reference) == std::signbit(rust)) return true;
    } else if (std::isfinite(reference) && std::isfinite(rust)) {
        const double error = std::fabs(double(reference) - double(rust));
        max_error = std::max(max_error, error);
        if (error <= absolute_tolerance) return true;
    }
    std::cerr << name << " mismatch: input=" << std::setprecision(10) << input
              << " C++=" << reference << " Rust=" << rust << " bits=0x" << std::hex
              << std::bit_cast<uint32_t>(reference) << "/0x" << std::bit_cast<uint32_t>(rust)
              << std::dec << '\n';
    return false;
}

bool sample(float value) {
    const auto modern = slick::modern_grip(value);
    const auto modern_rs = f1ce_grip_modern(value);
    const auto w11 = slick::w11_grip(value);
    const auto w11_rs = f1ce_grip_w11(value);
    if (!compare("modern.front", value, modern.front, modern_rs.front) ||
        !compare("modern.rear", value, modern.rear, modern_rs.rear) ||
        !compare("w11.front", value, w11.front, w11_rs.front) ||
        !compare("w11.rear", value, w11.rear, w11_rs.rear)) return false;
    for (uint32_t compound = 0; compound != 3; ++compound) {
        const auto c = static_cast<slick::Compound>(compound);
        if (!compare("compound", value, slick::compound_grip(c, value), f1ce_grip_compound(compound, value)) ||
            !compare("thermal", value, slick::thermal_grip_factor(c, value), f1ce_grip_thermal(compound, value))) return false;
    }
    return true;
}

uint32_t random_word(uint32_t& state) {
    state = state * 1664525u + 1013904223u;
    return state;
}

float unit(uint32_t& state) {
    return float(random_word(state) >> 8) * (1.0f / 16777216.0f);
}

bool run_samples() {
    // Clamp ends, smoothstep transitions, compound windows and thermal saturation.
    for (float pivot : {-100.0f, -0.0f, 0.0f, 0.65f, 20.0f, 25.0f, 65.0f, 80.0f,
                        85.0f, 95.0f, 102.0f, 105.0f, 115.0f, 137.0f, 140.0f, 150.0f,
                        172.0f, 175.0f, 185.0f, 200.0f, 215.0f, 240.0f, 280.0f}) {
        if (!sample(pivot)) return false;
        float low = pivot, high = pivot;
        for (int i = 0; i != 32; ++i) {
            low = std::nextafter(low, -std::numeric_limits<float>::infinity());
            high = std::nextafter(high, std::numeric_limits<float>::infinity());
            if (!sample(low) || !sample(high)) return false;
        }
    }
    for (uint32_t bits : {0u, 0x80000000u, 1u, 0x80000001u, 0x007fffffu, 0x00800000u,
                          0x7f7fffffu, 0xff7fffffu, 0x7f800000u, 0xff800000u,
                          0x7fc00000u, 0xffc00000u, 0x7fa00001u, 0xffa00001u}) {
        if (!sample(std::bit_cast<float>(bits))) return false;
    }
    uint32_t state = 0x4f1ce923u;
    for (int i = 0; i != 100000; ++i) {
        if (!sample(1000.0f * unit(state) - 200.0f) ||
            !sample(800.0f * unit(state) - 200.0f) ||
            !sample(4.0f * unit(state) - 1.0f) ||
            !sample(std::bit_cast<float>(random_word(state)))) return false;
    }
    // Raw ABI callers cannot inject invalid Rust enum discriminants.
    for (uint32_t compound : {3u, 0xffffffffu}) {
        for (float value : {-100.0f, 0.0f, 0.65f, 80.0f, 102.0f, 200.0f}) {
            if (!compare("fallback compound", value, slick::compound_grip(slick::Compound::baseline, value),
                         f1ce_grip_compound(compound, value)) ||
                !compare("fallback thermal", value, slick::thermal_grip_factor(slick::Compound::baseline, value),
                         f1ce_grip_thermal(compound, value))) return false;
        }
    }
    return true;
}
}

int main() {
    // A real game link also needs 128-bit compiler helpers. Exercise them here
    // so Rust's bundled compiler_builtins cannot silently replace the C++
    // toolchain's helpers and introduce an unresolved unwind personality.
    volatile int64_t high = 3, divisor = 5;
    const __int128 numerator = (static_cast<__int128>(high) << 64) + 7;
    const __int128 denominator = divisor;
    __int128 (*volatile divide)(__int128, __int128) = native_divide;
    if (divide(numerator, denominator) * denominator != numerator) {
        std::cerr << "native compiler-helper link check failed\n";
        return 1;
    }
    struct RestoreMxcsr {
        unsigned saved = _mm_getcsr();
        ~RestoreMxcsr() { _mm_setcsr(saved); }
    } restore;
    // Check both IEEE denormals and the flush-to-zero/denormals-are-zero mode.
    for (unsigned mode : {0u, 0x8040u}) {
        _mm_setcsr((restore.saved & ~0x8040u) | mode);
        if (!run_samples()) return 1;
    }
    std::cout << "PASS grip C++/Rust parity: " << comparisons << " comparisons, " << nan_comparisons
              << " NaN pairs, max_abs_error=" << std::scientific << max_error
              << ", tolerance=" << absolute_tolerance << ", IEEE and FTZ/DAZ\n";
}
