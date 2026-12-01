//! Function and import-thunk discovery matching `tools/functions.py`.

use crate::{ParseError, Ps3Elf, Section, be32, file_range};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
};

pub const CODE_SECTIONS: [usize; 3] = [1, 2, 3];
pub const STUB_SECTION: usize = 4;
pub const STUB_SIZE: u64 = 32;
const ADDRESS_SPACE_END: u64 = 1 << 32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum FunctionKind {
    Opd,
    Call,
    Entry,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Function {
    pub start: u64,
    /// Exclusive upper bound, clipped to the containing code section.
    pub end: u64,
    pub kind: FunctionKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct ImportStub {
    pub address: u64,
    /// Index into `Ps3Elf::imports()`, or None for an unmatched thunk.
    pub import_index: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Discovery {
    pub functions: Vec<Function>,
    pub stubs: Vec<ImportStub>,
}

/// Discover starts from OPD descriptors, direct linked branches and the entry.
///
/// Results preserve Python's precedence (`opd`, then `call`, then `entry`) and
/// are sorted by guest address. Only the few opcode fields needed here are
/// decoded; this is not a replacement for the full PowerPC instruction decoder.
pub fn discover(elf: &Ps3Elf<'_>) -> Result<Discovery, ParseError> {
    let sections = CODE_SECTIONS
        .into_iter()
        .map(|index| checked_section(elf, index, 4))
        .collect::<Result<Vec<_>, _>>()?;
    let in_code = |address| sections.iter().any(|(_, range)| range.contains(&address));
    let mut starts = BTreeMap::new();
    for descriptor in elf.opd_entries() {
        let entry = u64::from(descriptor.entry);
        if in_code(entry) {
            starts.insert(entry, FunctionKind::Opd);
        }
    }
    for (section, _) in &sections {
        if section.size == 0 {
            continue;
        }
        let words = file_range(elf.data(), section.offset, section.size, "code section")?;
        for (index, bytes) in words.chunks_exact(4).enumerate() {
            let word = be32(bytes, 0);
            if word >> 26 == 18 && word & 1 != 0 {
                let address = section.addr + index as u64 * 4;
                // LI is a signed 26-bit byte displacement; both forms wrap to u32.
                let displacement = ((word & 0x03ff_fffc) as i32) << 6 >> 6;
                let target = if word & 2 != 0 {
                    displacement as u32
                } else {
                    (address as u32).wrapping_add_signed(displacement)
                };
                let target = u64::from(target);
                if in_code(target) && target != address + 4 {
                    // `bl $+4` is the PIC get-PC idiom, not a function call.
                    starts.entry(target).or_insert(FunctionKind::Call);
                }
            }
        }
    }
    let entry = u64::from(elf.entry_descriptor().entry);
    if !in_code(entry) {
        return Err(ParseError::Invalid(
            "entry function is outside F1CE code sections",
        ));
    }
    starts.entry(entry).or_insert(FunctionKind::Entry);

    let (_, stub_range) = checked_section(elf, STUB_SECTION, STUB_SIZE)?;
    // Collecting in import order deliberately keeps the last duplicate slot,
    // matching Python's slot_to_imp dictionary.
    let slots: HashMap<_, _> = elf
        .imports()
        .iter()
        .enumerate()
        .map(|(index, import)| (import.stub_slot, index))
        .collect();
    let mut stubs = Vec::new();
    for address in (stub_range.start..stub_range.end).step_by(STUB_SIZE as usize) {
        let mut high = None;
        let mut low = None;
        for offset in (0..STUB_SIZE).step_by(4) {
            let word = elf.u32(address + offset)?;
            match word >> 26 {
                15 | 25 => high = Some(word & 0xffff), // addis / oris
                32 if high.is_some() && low.is_none() => low = Some(word as u16 as i16),
                _ => {}
            }
        }
        // Keep the last high half and first lwz after a high half, just as Python
        // does; register tracking and instruction rewriting belong to later work.
        let slot = high
            .zip(low)
            .map(|(hi, lo)| (hi << 16).wrapping_add_signed(i32::from(lo)));
        stubs.push(ImportStub {
            address,
            import_index: slot.and_then(|slot| slots.get(&slot).copied()),
        });
    }
    let starts: Vec<_> = starts.into_iter().collect();
    let mut functions = Vec::with_capacity(starts.len());
    for (index, &(start, kind)) in starts.iter().enumerate() {
        let section_end = sections
            .iter()
            .find(|(_, range)| range.contains(&start))
            .map(|(_, range)| range.end)
            .ok_or(ParseError::Invalid(
                "function is outside F1CE code sections",
            ))?;
        let next = starts
            .get(index + 1)
            .map_or(section_end, |&(address, _)| address);
        functions.push(Function {
            start,
            end: next.min(section_end),
            kind,
        });
    }
    Ok(Discovery { functions, stubs })
}

fn checked_section(
    elf: &Ps3Elf<'_>,
    index: usize,
    stride: u64,
) -> Result<(Section, Range<u64>), ParseError> {
    let section = *elf
        .section(index)
        .ok_or(ParseError::Invalid("missing F1CE discovery section"))?;
    let end = section
        .addr
        .checked_add(section.size)
        .filter(|&end| end <= ADDRESS_SPACE_END)
        .ok_or(ParseError::Invalid(
            "discovery section exceeds the 32-bit address space",
        ))?;
    if section.addr >= ADDRESS_SPACE_END || section.size % stride != 0 {
        return Err(ParseError::Invalid(
            "invalid discovery section address or size",
        ));
    }
    if section.size != 0 {
        if section.kind != 1 {
            return Err(ParseError::Invalid(
                "discovery instructions must be PROGBITS",
            ));
        }
        file_range(
            elf.data(),
            section.offset,
            section.size,
            "discovery section",
        )?;
    }
    Ok((section, section.addr..end))
}
