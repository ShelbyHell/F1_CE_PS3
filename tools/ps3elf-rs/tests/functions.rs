mod common;

use common::*;
use ps3elf::{
    Ps3Elf,
    functions::{Discovery, Function, FunctionKind, discover},
};

fn inspect(data: &[u8]) -> Discovery {
    discover(&Ps3Elf::parse(data).unwrap()).unwrap()
}

#[test]
fn discovers_exact_sorted_bounds_and_clips_section_gaps() {
    let data = discovery_fixture();
    let result = inspect(&data);
    assert_eq!(
        result.functions,
        [
            Function {
                start: va(INIT_CODE),
                end: va(INIT_CODE + 0x10),
                kind: FunctionKind::Opd
            },
            Function {
                start: va(TEXT_CODE),
                end: va(TEXT_CODE + 0x10),
                kind: FunctionKind::Opd
            },
            Function {
                start: va(TEXT_CODE + 0x10),
                end: va(TEXT_CODE + 0x20),
                kind: FunctionKind::Call
            },
            Function {
                start: va(TEXT_CODE + 0x20),
                end: va(TEXT_CODE + 0x80),
                kind: FunctionKind::Call
            },
            Function {
                start: va(FINI_CODE),
                end: va(FINI_CODE + 0x10),
                kind: FunctionKind::Call
            },
        ]
    );
    assert_eq!(
        result
            .stubs
            .iter()
            .map(|stub| (stub.address, stub.import_index))
            .collect::<Vec<_>>(),
        [
            (va(IMPORT_CODE), Some(0)),
            (va(IMPORT_CODE + 32), Some(1)),
            (va(IMPORT_CODE + 64), None)
        ]
    );
}

#[test]
fn ignores_pic_plain_branches_conditional_calls_and_noncode_targets() {
    let result = inspect(&discovery_fixture());
    for target in [
        va(INIT_CODE + 8),
        va(TEXT_CODE + 0x24),
        va(TEXT_CODE + 0x28),
        va(0x4f0),
    ] {
        assert!(
            result
                .functions
                .iter()
                .all(|function| function.start != target)
        );
    }
}

#[test]
fn removes_duplicate_opd_entries_and_ignores_outside_descriptors() {
    let mut data = discovery_fixture();
    let expected = inspect(&data);
    put64(&mut data, OPD_SECTION + 32, 32);
    put32(&mut data, OPD + 16, va(INIT_CODE) as u32);
    put32(&mut data, OPD + 24, 0x50000);
    assert_eq!(inspect(&data), expected);
}

#[test]
fn entry_is_only_added_when_neither_opd_nor_calls_found_it() {
    let mut data = discovery_fixture();
    put32(&mut data, ENTRY, va(INIT_CODE + 0xc) as u32);
    let entry = inspect(&data)
        .functions
        .into_iter()
        .find(|f| f.start == va(INIT_CODE + 0xc))
        .unwrap();
    assert_eq!(
        (entry.kind, entry.end),
        (FunctionKind::Entry, va(INIT_CODE + 0x10))
    );
    put32(&mut data, ENTRY, va(TEXT_CODE + 0x10) as u32);
    assert_eq!(
        inspect(&data)
            .functions
            .into_iter()
            .find(|f| f.start == va(TEXT_CODE + 0x10))
            .unwrap()
            .kind,
        FunctionKind::Call
    );
}

#[test]
fn signed_lwz_immediate_is_added_instead_of_ored() {
    let mut data = discovery_fixture();
    put32(&mut data, STUBS + 0x18, 0x1_8140);
    put32(&mut data, IMPORT_CODE + 4, dform(15, 2));
    put32(&mut data, IMPORT_CODE + 8, dform(32, 0x8140));
    assert_eq!(inspect(&data).stubs[0].import_index, Some(0));
}

#[test]
fn slot_calculation_wraps_to_32_bits_and_zero_high_is_valid() {
    let mut data = discovery_fixture();
    put32(&mut data, STUBS + 0x18, 0xffff_fff0);
    put32(&mut data, IMPORT_CODE + 4, dform(25, 0));
    put32(&mut data, IMPORT_CODE + 8, dform(32, 0xfff0));
    assert_eq!(inspect(&data).stubs[0].import_index, Some(0));
}

#[test]
fn stub_uses_first_low_after_high_and_last_high_even_after_low() {
    let mut data = discovery_fixture();
    put32(&mut data, IMPORT_CODE, dform(32, 0x9999)); // ignored before high
    put32(&mut data, IMPORT_CODE + 8, dform(32, va(SLOTS) as u16));
    put32(&mut data, IMPORT_CODE + 12, dform(32, va(SLOTS + 4) as u16));
    assert_eq!(inspect(&data).stubs[0].import_index, Some(0));
    put32(&mut data, STUBS + 0x18, 0x2_0140);
    put32(&mut data, IMPORT_CODE + 16, dform(25, 2));
    assert_eq!(inspect(&data).stubs[0].import_index, Some(0));
}

#[test]
fn matches_python_last_import_wins_for_duplicate_slots() {
    let mut data = discovery_fixture();
    put32(&mut data, SECOND_STUB + 0x18, va(SLOTS) as u32);
    assert_eq!(inspect(&data).stubs[0].import_index, Some(2));
}

#[test]
fn stubs_without_high_or_low_remain_unmatched() {
    for offset in [4, 8] {
        let mut data = discovery_fixture();
        put32(&mut data, IMPORT_CODE + offset, 0x6000_0000);
        assert_eq!(inspect(&data).stubs[0].import_index, None);
    }
}

#[test]
fn empty_imports_and_empty_stub_sections_are_supported() {
    let mut data = discovery_fixture();
    put32(&mut data, PARAMS + 24, 0);
    put32(&mut data, PARAMS + 28, 0);
    assert!(
        inspect(&data)
            .stubs
            .iter()
            .all(|stub| stub.import_index.is_none())
    );
    put64(&mut data, SECTION_TABLE + 4 * 64 + 32, 0);
    assert!(inspect(&data).stubs.is_empty());
}

#[test]
fn absolute_negative_calls_and_relative_wrap_support_top_of_address_space() {
    let mut data = discovery_fixture();
    put64(&mut data, SECTION_TABLE + 3 * 64 + 16, 0xffff_fff0);
    // Match a real load segment to the relocated fini section.
    put16(&mut data, 56, 3);
    put32(&mut data, 176, 1);
    put32(&mut data, 180, 5);
    put64(&mut data, 184, FINI_CODE as u64);
    put64(&mut data, 192, 0xffff_fff0);
    put64(&mut data, 208, 16);
    put64(&mut data, 216, 16);
    put32(
        &mut data,
        INIT_CODE,
        branch(va(INIT_CODE), 0xffff_fff0, true, true),
    );
    put32(
        &mut data,
        FINI_CODE,
        branch(0xffff_fff0, va(INIT_CODE + 4), false, true),
    );
    let result = inspect(&data);
    assert_eq!(
        result.functions.last().unwrap(),
        &Function {
            start: 0xffff_fff0,
            end: 1 << 32,
            kind: FunctionKind::Call
        }
    );
    assert!(
        result
            .functions
            .iter()
            .any(|f| f.start == va(INIT_CODE + 4) && f.kind == FunctionKind::Call)
    );
}

#[test]
fn empty_opd_and_empty_code_sections_do_not_hide_the_entry() {
    let mut data = discovery_fixture();
    put64(&mut data, OPD_SECTION + 32, 0);
    put64(&mut data, SECTION_TABLE + 2 * 64 + 32, 0);
    put64(&mut data, SECTION_TABLE + 2 * 64 + 24, u64::MAX);
    put64(&mut data, SECTION_TABLE + 3 * 64 + 32, 0);
    assert_eq!(
        inspect(&data).functions,
        [Function {
            start: va(INIT_CODE),
            end: va(INIT_CODE + 16),
            kind: FunctionKind::Entry
        }]
    );
}

#[test]
fn rejects_entry_outside_code_sections() {
    let mut data = discovery_fixture();
    put32(&mut data, ENTRY, va(0x4f0) as u32);
    assert!(discover(&Ps3Elf::parse(&data).unwrap()).is_err());
}

#[test]
fn rejects_partial_code_words_and_partial_stub_records() {
    for (index, size) in [(1, 15), (2, 0x7f), (3, 1), (4, 0x5f)] {
        let mut data = discovery_fixture();
        put64(&mut data, SECTION_TABLE + index * 64 + 32, size);
        assert!(discover(&Ps3Elf::parse(&data).unwrap()).is_err());
    }
}

#[test]
fn rejects_fileless_instructions_and_out_of_range_section_addresses() {
    for (field, value) in [(4, 8_u64), (16, u64::MAX), (16, 1 << 32), (16, 0xffff_fff8)] {
        let mut data = discovery_fixture();
        if field == 4 {
            put32(&mut data, SECTION_TABLE + 4 * 64 + field, value as u32);
        } else {
            put64(&mut data, SECTION_TABLE + 4 * 64 + field, value);
        }
        assert!(discover(&Ps3Elf::parse(&data).unwrap()).is_err());
    }
}

#[test]
fn rejects_stub_reads_crossing_the_file_backed_load_extent() {
    let mut data = discovery_fixture();
    // The table is still in the ELF file but its last bytes are now guest BSS.
    put64(&mut data, 96, (IMPORT_CODE + 0x5f - PAYLOAD) as u64);
    assert!(discover(&Ps3Elf::parse(&data).unwrap()).is_err());
}

#[test]
fn deterministic_discovery_mutations_never_panic() {
    let original = discovery_fixture();
    let mut seed = 0x2493_842a_u32;
    for _ in 0..2000 {
        let mut data = original.clone();
        for _ in 0..4 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let offset = seed as usize % data.len();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            data[offset] = (seed >> 24) as u8;
        }
        if let Ok(elf) = Ps3Elf::parse(&data) {
            let _ = discover(&elf);
        }
    }
}
