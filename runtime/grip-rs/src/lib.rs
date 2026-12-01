//! Stateless grip formulas, kept equivalent to runtime/slick_tuning.h.
#![cfg_attr(not(test), no_std)]
#![deny(unsafe_op_in_unsafe_fn)]

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AxleGrip {
    pub front: f32,
    pub rear: f32,
}

// Match C++ comparison ordering, including NaNs and ties. Rust's f32::min/max
// deliberately ignore a single NaN, whereas std::min/max keep the first operand.
fn cpp_min(left: f32, right: f32) -> f32 {
    if right < left { right } else { left }
}

fn cpp_max(left: f32, right: f32) -> f32 {
    if left < right { right } else { left }
}

#[allow(clippy::manual_clamp)] // No assertions or changed comparison order at the C boundary.
fn cpp_clamp(value: f32, low: f32, high: f32) -> f32 {
    if value < low {
        low
    } else if high < value {
        high
    } else {
        value
    }
}

fn smoothstep(value: f32) -> f32 {
    let t = cpp_clamp(value, 0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

// SAFETY: All exported symbols have the unique f1ce_grip_ prefix and use only
// C-compatible by-value arguments/results. There are no guest pointers or enums
// with invalid discriminants, allocation, mutable globals or fallible operations.
#[unsafe(no_mangle)]
pub extern "C" fn f1ce_grip_modern(kmh: f32) -> AxleGrip {
    let speed = cpp_clamp(kmh, 0.0, 240.0);
    let aero = 0.06 * speed * speed / (240.0 * 240.0);
    let balance = smoothstep((speed - 20.0) / 180.0);
    let base = 1.10 + aero;
    AxleGrip {
        front: base * (1.0 + 0.015 * (1.0 - balance)),
        rear: base * (1.0 + 0.015 * balance),
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn f1ce_grip_w11(kmh: f32) -> AxleGrip {
    let speed = cpp_clamp(kmh, 0.0, 280.0);
    let aero = 0.12 * speed * speed / (240.0 * 240.0);
    let balance = smoothstep((speed - 65.0) / 150.0);
    let base = 1.07 + aero;
    AxleGrip {
        front: base * (1.0 + 0.012 * (1.0 - balance)),
        rear: base * (1.0 + 0.020 * balance),
    }
}

/// Compound values: baseline = 0, soft = 1, hard = 2; other values use baseline.
#[unsafe(no_mangle)]
pub extern "C" fn f1ce_grip_compound(compound: u32, wear: f32) -> f32 {
    let used = if wear > 0.0 {
        cpp_min(wear / 0.65, 1.0)
    } else {
        0.0
    };
    match compound {
        1 => 1.04 - 0.12 * used,
        2 => 0.98 - 0.015 * used,
        _ => 1.0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn f1ce_grip_thermal(compound: u32, temp: f32) -> f32 {
    let (opt_min, opt_max) = match compound {
        1 => (85.0, 105.0),
        2 => (95.0, 115.0),
        _ => (80.0, 102.0),
    };
    if temp >= opt_min && temp <= opt_max {
        return 1.0;
    }
    if temp < opt_min {
        let cold_range = cpp_max(opt_min - 25.0, 10.0);
        let ratio = cpp_clamp((opt_min - temp) / cold_range, 0.0, 1.0);
        return 1.0 - 0.16 * ratio * ratio;
    }
    let hot_range = 35.0;
    let ratio = cpp_clamp((temp - opt_max) / hot_range, 0.0, 2.0);
    cpp_max(1.0 - 0.18 * ratio * ratio, 0.70)
}

#[cfg(not(test))]
unsafe extern "C" {
    fn abort() -> !;
}

#[cfg(not(test))]
#[panic_handler]
fn panic(_info: &core::panic::PanicInfo<'_>) -> ! {
    // SAFETY: The enclosing C/C++ application supplies the standard C abort
    // function. Never unwind through the ABI or spin forever on an invariant bug.
    unsafe { abort() }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(left: f32, right: f32) {
        assert!((left - right).abs() <= 1.0e-6, "{left} != {right}");
    }

    #[test]
    fn c_aggregate_layout_is_two_floats() {
        assert_eq!(core::mem::size_of::<AxleGrip>(), 8);
        assert_eq!(core::mem::align_of::<AxleGrip>(), 4);
        assert_eq!(core::mem::offset_of!(AxleGrip, rear), 4);
    }

    #[test]
    fn modern_balance_and_speed_clamps_match_the_original() {
        let slow = f1ce_grip_modern(20.0);
        let medium = f1ce_grip_modern(100.0);
        let fast = f1ce_grip_modern(240.0);
        assert!(slow.front > slow.rear && medium.front > medium.rear);
        assert!(fast.rear > fast.front);
        assert_eq!(f1ce_grip_modern(-100.0), f1ce_grip_modern(0.0));
        assert_eq!(f1ce_grip_modern(400.0), fast);
        close(f1ce_grip_modern(0.0).rear, 1.10);
    }

    #[test]
    fn w11_curve_keeps_its_original_limits() {
        let slow = f1ce_grip_w11(40.0);
        let fast = f1ce_grip_w11(260.0);
        assert!(fast.front > slow.front && fast.rear > slow.rear);
        assert_eq!(f1ce_grip_w11(-1.0), f1ce_grip_w11(0.0));
        assert_eq!(f1ce_grip_w11(400.0), f1ce_grip_w11(280.0));
    }

    #[test]
    fn compounds_preserve_wear_endpoints_and_saturation() {
        close(f1ce_grip_compound(1, 0.0), 1.04);
        close(f1ce_grip_compound(1, 0.65), 0.92);
        close(f1ce_grip_compound(2, 0.0), 0.98);
        close(f1ce_grip_compound(2, 0.65), 0.965);
        for compound in 0..3 {
            assert_eq!(
                f1ce_grip_compound(compound, -1.0),
                f1ce_grip_compound(compound, 0.0)
            );
            assert_eq!(
                f1ce_grip_compound(compound, 100.0),
                f1ce_grip_compound(compound, 0.65)
            );
        }
    }

    #[test]
    fn thermal_windows_include_both_endpoints() {
        for (compound, low, high) in [(0, 80.0, 102.0), (1, 85.0, 105.0), (2, 95.0, 115.0)] {
            assert_eq!(f1ce_grip_thermal(compound, low), 1.0);
            assert_eq!(f1ce_grip_thermal(compound, high), 1.0);
            assert!(f1ce_grip_thermal(compound, low - 1.0) < 1.0);
            assert!(f1ce_grip_thermal(compound, high + 1.0) < 1.0);
            close(f1ce_grip_thermal(compound, -100.0), 0.84);
            assert_eq!(f1ce_grip_thermal(compound, 1000.0), 0.70);
        }
    }

    #[test]
    fn nan_behavior_follows_cpp_comparison_order() {
        assert!(f1ce_grip_modern(f32::NAN).front.is_nan());
        assert!(f1ce_grip_w11(f32::NAN).rear.is_nan());
        assert!(f1ce_grip_thermal(1, f32::NAN).is_nan());
        assert_eq!(f1ce_grip_compound(1, f32::NAN), f1ce_grip_compound(1, 0.0));
        assert!(cpp_min(f32::NAN, 1.0).is_nan());
        assert!(cpp_max(f32::NAN, 1.0).is_nan());
        assert_eq!(cpp_clamp(-0.0, 0.0, 1.0).to_bits(), (-0.0_f32).to_bits());
    }

    #[test]
    fn infinities_saturate_without_panicking() {
        assert_eq!(f1ce_grip_modern(f32::INFINITY), f1ce_grip_modern(240.0));
        assert_eq!(f1ce_grip_w11(f32::NEG_INFINITY), f1ce_grip_w11(0.0));
        assert_eq!(
            f1ce_grip_compound(1, f32::INFINITY),
            f1ce_grip_compound(1, 0.65)
        );
        assert_eq!(f1ce_grip_thermal(2, f32::INFINITY), 0.70);
        close(f1ce_grip_thermal(2, f32::NEG_INFINITY), 0.84);
    }

    #[test]
    fn unknown_abi_compounds_use_baseline() {
        for compound in [3, u32::MAX] {
            assert_eq!(f1ce_grip_compound(compound, 0.4), 1.0);
            for temp in [-100.0, 0.0, 90.0, 103.0, 200.0] {
                assert_eq!(
                    f1ce_grip_thermal(compound, temp),
                    f1ce_grip_thermal(0, temp)
                );
            }
        }
    }
}
