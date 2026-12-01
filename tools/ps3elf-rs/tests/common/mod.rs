#![allow(dead_code)]

pub const BASE: u64 = 0x1_0000;
pub const PAYLOAD: usize = 0x100;
pub const FILE_SIZE: usize = 0x400;
pub const SECTION_TABLE: usize = 0x500;
pub const ENTRY: usize = PAYLOAD;
pub const OPD: usize = PAYLOAD + 0x20;
pub const PARAMS: usize = PAYLOAD + 0x40;
pub const STUBS: usize = PAYLOAD + 0x80;
pub const SECOND_STUB: usize = STUBS + 0x2c;
pub const LIBRARY: usize = PAYLOAD + 0xe0;
pub const NIDS: usize = PAYLOAD + 0x120;
pub const SLOTS: usize = PAYLOAD + 0x140;
pub const NOBITS: usize = SECTION_TABLE + 19 * 64;
pub const OPD_SECTION: usize = SECTION_TABLE + 20 * 64;
pub const INIT_CODE: usize = 0x300;
pub const TEXT_CODE: usize = 0x340;
pub const FINI_CODE: usize = 0x3e0;
pub const IMPORT_CODE: usize = 0x400;

pub fn va(offset: usize) -> u64 {
    BASE + (offset - PAYLOAD) as u64
}

pub fn put16(data: &mut [u8], offset: usize, value: u16) {
    data[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
}

pub fn put32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

pub fn put64(data: &mut [u8], offset: usize, value: u64) {
    data[offset..offset + 8].copy_from_slice(&value.to_be_bytes());
}

/// Construct a tiny, stripped ELF entirely from invented data, not game bytes.
pub fn fixture() -> Vec<u8> {
    let mut data = vec![0; SECTION_TABLE + 21 * 64];
    data[..7].copy_from_slice(b"\x7fELF\x02\x02\x01");
    data[7] = 0x66; // CellOS ABI
    put16(&mut data, 16, 2);
    put16(&mut data, 18, 21);
    put32(&mut data, 20, 1);
    put64(&mut data, 24, va(ENTRY));
    put64(&mut data, 32, 64);
    put64(&mut data, 40, SECTION_TABLE as u64);
    for (offset, value) in [(52, 64), (54, 56), (56, 2), (58, 64), (60, 21)] {
        put16(&mut data, offset, value);
    }
    // A single executable PT_LOAD with zero-fill after the file-backed bytes.
    put32(&mut data, 64, 1);
    put32(&mut data, 68, 5);
    put64(&mut data, 72, PAYLOAD as u64);
    put64(&mut data, 80, BASE);
    put64(&mut data, 96, FILE_SIZE as u64);
    put64(&mut data, 104, FILE_SIZE as u64 + 0x100);
    put64(&mut data, 112, 0x100);
    // PT_PS3_PRX_PARAM, mapped inside that load segment.
    put32(&mut data, 120, 0x6000_0002);
    put64(&mut data, 128, PARAMS as u64);
    put64(&mut data, 136, va(PARAMS));
    put64(&mut data, 152, 40);
    put64(&mut data, 160, 40);
    put64(&mut data, 168, 4);
    put32(&mut data, ENTRY, 0x1_0200);
    put32(&mut data, ENTRY + 4, 0x1_8000);
    for (index, (entry, toc)) in [(0x1_0200, 0x1_8000), (0x1_0220, 0x1_8000)]
        .into_iter()
        .enumerate()
    {
        put32(&mut data, OPD + index * 8, entry);
        put32(&mut data, OPD + index * 8 + 4, toc);
    }
    put32(&mut data, PARAMS, 40);
    put32(&mut data, PARAMS + 4, 0x1b43_4cec);
    put32(&mut data, PARAMS + 24, va(STUBS) as u32);
    put32(&mut data, PARAMS + 28, va(SECOND_STUB + 0x2c) as u32);
    for (offset, count, nid_offset, slot_offset) in [
        (STUBS, 2, NIDS, SLOTS),
        (SECOND_STUB, 1, NIDS + 8, SLOTS + 8),
    ] {
        data[offset] = 0x2c;
        put16(&mut data, offset + 6, count);
        put32(&mut data, offset + 0x10, va(LIBRARY) as u32);
        put32(&mut data, offset + 0x14, va(nid_offset) as u32);
        put32(&mut data, offset + 0x18, va(slot_offset) as u32);
    }
    data[LIBRARY..LIBRARY + 7].copy_from_slice(b"sys_fs\0");
    put32(&mut data, NIDS, 0x718b_f5f8); // cellFsOpen
    put32(&mut data, NIDS + 4, 0xdead_beef); // deliberately unknown
    put32(&mut data, NIDS + 8, 0x0b16_8f92); // cellAudioInit
    // NOBITS must not be treated as file data, even with a huge file offset.
    put32(&mut data, NOBITS + 4, 8);
    put64(&mut data, NOBITS + 16, BASE + FILE_SIZE as u64);
    put64(&mut data, NOBITS + 24, u64::MAX);
    put64(&mut data, NOBITS + 32, 0x100);
    put32(&mut data, OPD_SECTION + 4, 1);
    put64(&mut data, OPD_SECTION + 16, va(OPD));
    put64(&mut data, OPD_SECTION + 24, OPD as u64);
    put64(&mut data, OPD_SECTION + 32, 16);
    put64(&mut data, OPD_SECTION + 48, 4);
    data
}

pub fn branch(from: u64, target: u64, absolute: bool, linked: bool) -> u32 {
    let displacement = if absolute {
        target as u32
    } else {
        (target as u32).wrapping_sub(from as u32)
    };
    (18 << 26) | (displacement & 0x03ff_fffc) | (u32::from(absolute) << 1) | u32::from(linked)
}

pub fn dform(opcode: u32, immediate: u16) -> u32 {
    (opcode << 26) | (12 << 21) | (12 << 16) | u32::from(immediate)
}

pub fn code_section(data: &mut [u8], index: usize, offset: usize, size: u64) {
    let header = SECTION_TABLE + index * 64;
    put32(data, header + 4, 1);
    put64(data, header + 8, 6);
    put64(data, header + 16, va(offset));
    put64(data, header + 24, offset as u64);
    put64(data, header + 32, size);
    put64(data, header + 48, 4);
    for offset in (offset..offset + size as usize).step_by(4) {
        put32(data, offset, 0x6000_0000); // nop
    }
}

pub fn discovery_fixture() -> Vec<u8> {
    let mut data = fixture();
    for (index, offset, size) in [
        (1, INIT_CODE, 0x10),
        (2, TEXT_CODE, 0x80),
        (3, FINI_CODE, 0x10),
        (4, IMPORT_CODE, 0x60),
    ] {
        code_section(&mut data, index, offset, size);
    }
    put32(&mut data, OPD + 8, va(TEXT_CODE) as u32);
    for (from, to, absolute, linked) in [
        (INIT_CODE, TEXT_CODE + 0x10, false, true),
        (INIT_CODE + 4, INIT_CODE + 8, false, true), // PIC, not a call
        (INIT_CODE + 8, TEXT_CODE + 0x28, false, false), // plain b, not a call
        (TEXT_CODE, TEXT_CODE + 0x20, false, true),
        (TEXT_CODE + 4, TEXT_CODE + 0x20, false, true), // duplicate
        (TEXT_CODE + 8, INIT_CODE, false, true),        // preserve OPD reason
        (TEXT_CODE + 0xc, FINI_CODE, true, true),
        (TEXT_CODE + 0x10, 0x4f0, false, true), // outside code sections
        (TEXT_CODE + 0x14, TEXT_CODE + 0x10, false, true), // negative LI
        (FINI_CODE + 4, TEXT_CODE, false, true),
    ] {
        put32(&mut data, from, branch(va(from), va(to), absolute, linked));
    }
    // A linked conditional branch is intentionally not part of the Python pass.
    put32(&mut data, INIT_CODE + 0xc, (16 << 26) | 0x59);
    for (index, opcode, slot) in [(0, 25, SLOTS), (1, 15, SLOTS + 4), (2, 25, SLOTS + 12)] {
        let offset = IMPORT_CODE + index * 32;
        let slot = va(slot) as u32;
        put32(&mut data, offset, 0x3980_0000); // li r12, 0
        put32(&mut data, offset + 4, dform(opcode, (slot >> 16) as u16));
        put32(&mut data, offset + 8, dform(32, slot as u16));
        put32(&mut data, offset + 28, 0x4e80_0420); // bctr
    }
    data
}
