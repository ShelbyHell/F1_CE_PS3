mod common;

use common::*;
use ps3elf::{FunctionDescriptor, ParseError, Ps3Elf, nid_of};

#[test]
fn parses_stripped_ps3_metadata_and_resolves_nids() {
    let data = fixture();
    let elf = Ps3Elf::parse(&data).unwrap();
    assert_eq!(elf.data(), data);
    assert_eq!(elf.entry(), BASE);
    assert_eq!(
        elf.entry_descriptor(),
        FunctionDescriptor {
            entry: 0x1_0200,
            toc: 0x1_8000
        }
    );
    assert_eq!(elf.toc(), 0x1_8000);
    assert_eq!(elf.segments().len(), 1);
    let segment = &elf.segments()[0];
    assert_eq!(
        (
            segment.vaddr,
            segment.offset,
            segment.filesz,
            segment.memsz,
            segment.flags
        ),
        (
            BASE,
            PAYLOAD as u64,
            FILE_SIZE as u64,
            FILE_SIZE as u64 + 0x100,
            5
        )
    );
    assert_eq!(elf.sections().len(), 21);
    assert!(elf.section(21).is_none());
    assert_eq!(
        elf.opd_entries(),
        [
            FunctionDescriptor {
                entry: 0x1_0200,
                toc: 0x1_8000
            },
            FunctionDescriptor {
                entry: 0x1_0220,
                toc: 0x1_8000
            },
        ]
    );
    let imports = elf.imports();
    assert_eq!(imports.len(), 3);
    assert!(imports.iter().all(|import| import.library == "sys_fs"));
    assert_eq!(imports[0].nid, 0x718b_f5f8);
    assert_eq!(imports[0].name, Some("cellFsOpen"));
    assert_eq!(imports[1].name, None);
    assert_eq!(imports[2].name, Some("cellAudioInit"));
    assert_eq!(
        imports
            .iter()
            .map(|import| import.stub_slot)
            .collect::<Vec<_>>(),
        [va(SLOTS) as u32, va(SLOTS + 4) as u32, va(SLOTS + 8) as u32]
    );
}

#[test]
fn nid_hash_matches_the_python_reference() {
    assert_eq!(nid_of("cellFsOpen"), 0x718b_f5f8);
    assert_eq!(nid_of("cellAudioInit"), 0x0b16_8f92);
}

#[test]
fn memory_access_excludes_bss_and_checks_the_entire_read() {
    let data = fixture();
    let elf = Ps3Elf::parse(&data).unwrap();
    let end = BASE + FILE_SIZE as u64;
    assert_eq!(elf.v2o(BASE), Some(PAYLOAD as u64));
    assert_eq!(elf.v2o(end - 1), Some((PAYLOAD + FILE_SIZE - 1) as u64));
    for address in [0, BASE - 1, end, end + 0x80, u64::MAX] {
        assert_eq!(elf.v2o(address), None);
        assert!(!elf.is_code(address));
        assert!(elf.u32(address).is_err());
    }
    assert!(elf.is_code(BASE));
    assert!(elf.is_code(end - 1));
    assert_eq!(elf.u32(BASE).unwrap(), 0x1_0200);
    assert_eq!(elf.u32(end - 4).unwrap(), 0);
    assert!(elf.u32(end - 3).is_err());
}

#[test]
fn nonexecutable_segment_is_not_code() {
    let mut data = fixture();
    put32(&mut data, 68, 6);
    let elf = Ps3Elf::parse(&data).unwrap();
    assert_eq!(elf.v2o(BASE), Some(PAYLOAD as u64));
    assert!(!elf.is_code(BASE));
}

#[test]
fn reads_unaligned_words_in_big_endian_order() {
    let mut data = fixture();
    put32(&mut data, PAYLOAD + 0x301, 0x1234_abcd);
    let elf = Ps3Elf::parse(&data).unwrap();
    assert_eq!(elf.u32(BASE + 0x301).unwrap(), 0x1234_abcd);
    assert_eq!(elf.cstr(BASE + 0x300).unwrap(), "");
}

#[test]
fn retains_fileless_segments_but_skips_zero_memory_segments() {
    let mut data = fixture();
    // A third program header fits before the payload.
    put16(&mut data, 56, 3);
    put32(&mut data, 176, 1);
    put32(&mut data, 180, 6);
    put64(&mut data, 184, u64::MAX);
    put64(&mut data, 192, 0x2_0000);
    put64(&mut data, 216, 0x1000);
    let elf = Ps3Elf::parse(&data).unwrap();
    assert_eq!(elf.segments().len(), 2);
    assert_eq!(elf.v2o(0x2_0000), None);
    assert!(elf.u32(0x2_0000).is_err());
    put64(&mut data, 216, 0);
    assert_eq!(Ps3Elf::parse(&data).unwrap().segments().len(), 1);
}

#[test]
fn latin1_names_are_not_mistaken_for_utf8() {
    let mut data = fixture();
    data[LIBRARY..LIBRARY + 7].copy_from_slice(b"lib_\xe9\0\0");
    let elf = Ps3Elf::parse(&data).unwrap();
    assert_eq!(elf.cstr(va(LIBRARY)).unwrap(), "lib_é");
    assert_eq!(elf.imports()[0].library, "lib_é");
}

#[test]
fn strings_cannot_escape_the_file_backed_segment() {
    let mut data = fixture();
    data[PAYLOAD + FILE_SIZE - 1] = b'x';
    let elf = Ps3Elf::parse(&data).unwrap();
    assert_eq!(
        elf.cstr(BASE + FILE_SIZE as u64 - 1),
        Err(ParseError::UnterminatedString {
            address: BASE + FILE_SIZE as u64 - 1
        })
    );
    assert!(elf.cstr(u64::MAX).is_err());
}

#[test]
fn accepts_empty_import_tables() {
    let mut data = fixture();
    put32(&mut data, PARAMS + 24, 0);
    put32(&mut data, PARAMS + 28, 0);
    assert!(Ps3Elf::parse(&data).unwrap().imports().is_empty());
}

#[test]
fn accepts_zero_function_descriptor_and_variable_record_sizes() {
    let mut data = fixture();
    let second = data[SECOND_STUB..SECOND_STUB + 0x2c].to_vec();
    data[SECOND_STUB + 4..SECOND_STUB + 4 + 0x2c].copy_from_slice(&second);
    data[STUBS] = 0x30;
    put16(&mut data, STUBS + 6, 0);
    put32(&mut data, PARAMS + 28, va(SECOND_STUB + 4 + 0x2c) as u32);
    let elf = Ps3Elf::parse(&data).unwrap();
    assert_eq!(elf.imports().len(), 1);
    assert_eq!(elf.imports()[0].name, Some("cellAudioInit"));
}

#[test]
fn accepts_empty_opd() {
    let mut data = fixture();
    put64(&mut data, OPD_SECTION + 32, 0);
    assert!(Ps3Elf::parse(&data).unwrap().opd_entries().is_empty());
}

#[test]
fn every_truncation_fails_without_panicking() {
    let data = fixture();
    for end in 0..data.len() {
        assert!(
            Ps3Elf::parse(&data[..end]).is_err(),
            "accepted truncation at {end:#x}"
        );
    }
}

#[test]
fn rejects_wrong_magic_class_endian_machine_and_versions() {
    for (offset, value) in [(0, 0), (4, 1), (5, 1), (6, 0), (19, 20), (23, 2)] {
        let mut data = fixture();
        data[offset] = value;
        assert!(
            Ps3Elf::parse(&data).is_err(),
            "accepted corrupt header byte {offset}"
        );
    }
}

#[test]
fn rejects_unsupported_header_sizes_and_table_counts() {
    for (offset, value) in [
        (52, 63),
        (54, 55),
        (58, 63),
        (56, 0),
        (56, 0xffff),
        (60, 0),
        (60, 20),
    ] {
        let mut data = fixture();
        put16(&mut data, offset, value);
        assert!(
            Ps3Elf::parse(&data).is_err(),
            "accepted invalid table field {offset}"
        );
    }
}

#[test]
fn rejects_overflowing_and_unmapped_offsets() {
    for (offset, value) in [
        (24, u64::MAX),
        (32, 0),
        (32, u64::MAX),
        (40, 0),
        (40, u64::MAX),
        (72, u64::MAX),
        (80, u64::MAX - 1),
        (96, 0x501),
        (136, u64::MAX),
        (OPD_SECTION + 16, u64::MAX),
        (OPD_SECTION + 24, u64::MAX),
        (OPD_SECTION + 32, u64::MAX),
    ] {
        let mut data = fixture();
        put64(&mut data, offset, value);
        assert!(
            Ps3Elf::parse(&data).is_err(),
            "accepted invalid field {offset:#x}"
        );
    }
}

#[test]
fn rejects_incomplete_or_wrong_type_opd() {
    let mut data = fixture();
    put64(&mut data, OPD_SECTION + 32, 15);
    assert!(Ps3Elf::parse(&data).is_err());
    put64(&mut data, OPD_SECTION + 32, 16);
    put32(&mut data, OPD_SECTION + 4, 8);
    assert!(Ps3Elf::parse(&data).is_err());
}

#[test]
fn rejects_missing_prx_parameter_header() {
    let mut data = fixture();
    put32(&mut data, 120, 0);
    assert!(Ps3Elf::parse(&data).is_err());
}

#[test]
fn rejects_reversed_and_non_file_backed_import_tables() {
    for (start, end) in [(va(STUBS) as u32 + 1, va(STUBS) as u32), (1, 33)] {
        let mut data = fixture();
        put32(&mut data, PARAMS + 24, start);
        put32(&mut data, PARAMS + 28, end);
        assert!(Ps3Elf::parse(&data).is_err());
    }
}

#[test]
fn rejects_nonprogressing_short_oversized_and_partial_import_records() {
    for size in [0, 1, 0x1b, 0x59, 0xff] {
        let mut data = fixture();
        data[STUBS] = size;
        assert!(
            Ps3Elf::parse(&data).is_err(),
            "accepted descriptor size {size}"
        );
    }
    let mut data = fixture();
    put32(&mut data, PARAMS + 28, va(SECOND_STUB + 0x2b) as u32);
    assert!(Ps3Elf::parse(&data).is_err());
}

#[test]
fn rejects_import_arrays_outside_memory_and_32_bit_slot_overflow() {
    for (offset, value) in [
        (STUBS + 0x10, 1),
        (STUBS + 0x14, (BASE + FILE_SIZE as u64 - 4) as u32),
        (STUBS + 0x14, 0xffff_fffc),
        (STUBS + 0x18, 0xffff_fffc),
    ] {
        let mut data = fixture();
        put32(&mut data, offset, value);
        assert!(Ps3Elf::parse(&data).is_err());
    }
    let mut data = fixture();
    put16(&mut data, STUBS + 6, u16::MAX);
    assert!(Ps3Elf::parse(&data).is_err());
}

#[test]
fn deterministic_mutations_never_panic() {
    let original = fixture();
    let mut seed = 0x9438_4ad2_u32;
    for _ in 0..4000 {
        let mut data = original.clone();
        for _ in 0..4 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let offset = seed as usize % data.len();
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            data[offset] = (seed >> 24) as u8;
        }
        let _ = Ps3Elf::parse(&data);
    }
}
