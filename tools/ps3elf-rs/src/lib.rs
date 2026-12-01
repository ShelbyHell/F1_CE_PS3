//! Reader for decrypted PS3 PPU executables with the layout used by F1CE.
#![forbid(unsafe_code)]

pub mod functions;

use serde::Serialize;
use sha1::{Digest, Sha1};
use std::{collections::HashMap, error::Error, fmt, sync::OnceLock};

const ELF_HEADER_SIZE: usize = 64;
const PROGRAM_HEADER_SIZE: usize = 56;
const SECTION_HEADER_SIZE: usize = 64;
const EM_PPC64: u16 = 21;
const PT_LOAD: u32 = 1;
const PT_PS3_PRX_PARAM: u32 = 0x6000_0002;
const SHT_NULL: u32 = 0;
const SHT_PROGBITS: u32 = 1;
const SHT_NOBITS: u32 = 8;
const PF_X: u32 = 1;

// Section names are stripped in F1CE's ELF. Match the layout used by ps3elf.py.
pub const OPD_SECTION: usize = 20;
const NID_SUFFIX: [u8; 16] = [
    0x67, 0x59, 0x65, 0x99, 0x04, 0x25, 0x04, 0x90, 0x56, 0x64, 0x27, 0x49, 0x94, 0x89, 0x74, 0x1a,
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParseError {
    Invalid(&'static str),
    FileRange {
        what: &'static str,
        offset: u64,
        size: u64,
    },
    GuestRange {
        address: u64,
        size: u64,
    },
    UnterminatedString {
        address: u64,
    },
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(reason) => f.write_str(reason),
            Self::FileRange { what, offset, size } => {
                write!(
                    f,
                    "{what}: {size:#x} bytes at file offset {offset:#x} are out of bounds"
                )
            }
            Self::GuestRange { address, size } => {
                write!(
                    f,
                    "{size:#x} bytes at guest address {address:#x} are not file-backed"
                )
            }
            Self::UnterminatedString { address } => {
                write!(f, "unterminated string at guest address {address:#x}")
            }
        }
    }
}

impl Error for ParseError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Segment {
    pub vaddr: u64,
    pub offset: u64,
    pub filesz: u64,
    pub memsz: u64,
    pub flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Section {
    pub name_offset: u32,
    pub kind: u32,
    pub flags: u64,
    pub addr: u64,
    pub offset: u64,
    pub size: u64,
    pub link: u32,
    pub info: u32,
    pub align: u64,
    pub entsize: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FunctionDescriptor {
    pub entry: u32,
    pub toc: u32,
}

impl FunctionDescriptor {
    fn read(record: &[u8]) -> Self {
        Self {
            entry: be32(record, 0),
            toc: be32(record, 4),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Import {
    pub library: String,
    pub nid: u32,
    /// Guest address of the u32 slot the loader patches.
    pub stub_slot: u32,
    pub name: Option<&'static str>,
}

pub struct Ps3Elf<'a> {
    data: &'a [u8],
    entry: u64,
    entry_descriptor: FunctionDescriptor,
    segments: Vec<Segment>,
    sections: Vec<Section>,
    opd_entries: Vec<FunctionDescriptor>,
    imports: Vec<Import>,
}

impl<'a> Ps3Elf<'a> {
    pub fn parse(data: &'a [u8]) -> Result<Self, ParseError> {
        let header = file_range(data, 0, ELF_HEADER_SIZE as u64, "ELF header")?;
        if &header[..4] != b"\x7fELF" || header[4..6] != [2, 2] || be16(header, 18) != EM_PPC64 {
            return Err(ParseError::Invalid(
                "expected a big-endian ELF64 PowerPC executable",
            ));
        }
        if header[6] != 1 || be32(header, 20) != 1 {
            return Err(ParseError::Invalid("unsupported ELF version"));
        }
        if usize::from(be16(header, 52)) != ELF_HEADER_SIZE
            || usize::from(be16(header, 54)) != PROGRAM_HEADER_SIZE
            || usize::from(be16(header, 58)) != SECTION_HEADER_SIZE
        {
            return Err(ParseError::Invalid(
                "unsupported ELF header or table entry size",
            ));
        }

        let entry = be64(header, 24);
        let phoff = be64(header, 32);
        let shoff = be64(header, 40);
        let phnum = u64::from(be16(header, 56));
        let shnum = u64::from(be16(header, 60));
        if phoff == 0 || shoff == 0 || phnum == 0 || phnum == 0xffff || shnum == 0 {
            return Err(ParseError::Invalid(
                "missing ELF tables or unsupported extended numbering",
            ));
        }
        let program_headers = file_range(
            data,
            phoff,
            phnum * PROGRAM_HEADER_SIZE as u64,
            "program header table",
        )?;
        let section_headers = file_range(
            data,
            shoff,
            shnum * SECTION_HEADER_SIZE as u64,
            "section header table",
        )?;

        let mut segments = Vec::new();
        let mut prx_param = None;
        for record in program_headers.chunks_exact(PROGRAM_HEADER_SIZE) {
            let vaddr = be64(record, 16);
            match be32(record, 0) {
                PT_LOAD => {
                    let offset = be64(record, 8);
                    let filesz = be64(record, 32);
                    let memsz = be64(record, 40);
                    if filesz > memsz || vaddr.checked_add(memsz).is_none() {
                        return Err(ParseError::Invalid("invalid PT_LOAD virtual range or size"));
                    }
                    if filesz != 0 {
                        file_range(data, offset, filesz, "PT_LOAD segment")?;
                    }
                    if memsz != 0 {
                        segments.push(Segment {
                            vaddr,
                            offset,
                            filesz,
                            memsz,
                            flags: be32(record, 4),
                        });
                    }
                }
                PT_PS3_PRX_PARAM => prx_param = Some(vaddr),
                _ => {}
            }
        }

        let mut sections = Vec::new();
        for record in section_headers.chunks_exact(SECTION_HEADER_SIZE) {
            let section = Section {
                name_offset: be32(record, 0),
                kind: be32(record, 4),
                flags: be64(record, 8),
                addr: be64(record, 16),
                offset: be64(record, 24),
                size: be64(record, 32),
                link: be32(record, 40),
                info: be32(record, 44),
                align: be64(record, 48),
                entsize: be64(record, 56),
            };
            if section.size != 0 && !matches!(section.kind, SHT_NULL | SHT_NOBITS) {
                file_range(data, section.offset, section.size, "section data")?;
            }
            sections.push(section);
        }

        let view = FileView {
            data,
            segments: &segments,
        };
        let entry_descriptor = FunctionDescriptor::read(view.bytes(entry, 8)?);
        let opd = sections
            .get(OPD_SECTION)
            .ok_or(ParseError::Invalid("missing F1CE .opd section"))?;
        if opd.kind != SHT_PROGBITS || opd.size % 8 != 0 {
            return Err(ParseError::Invalid("invalid F1CE .opd section"));
        }
        let opd_entries = if opd.size == 0 {
            Vec::new()
        } else {
            view.bytes(opd.addr, opd.size)?
                .chunks_exact(8)
                .map(FunctionDescriptor::read)
                .collect()
        };
        let prx_param = prx_param.ok_or(ParseError::Invalid("missing PS3 PRX parameters"))?;
        let imports = load_imports(view, prx_param)?;
        Ok(Self {
            data,
            entry,
            entry_descriptor,
            segments,
            sections,
            opd_entries,
            imports,
        })
    }

    pub fn data(&self) -> &'a [u8] {
        self.data
    }

    /// The ELF entry field points to a descriptor, not directly to PPU code.
    pub fn entry(&self) -> u64 {
        self.entry
    }
    pub fn entry_descriptor(&self) -> FunctionDescriptor {
        self.entry_descriptor
    }
    pub fn toc(&self) -> u32 {
        self.entry_descriptor.toc
    }
    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }
    pub fn sections(&self) -> &[Section] {
        &self.sections
    }
    pub fn section(&self, index: usize) -> Option<&Section> {
        self.sections.get(index)
    }
    pub fn opd_entries(&self) -> &[FunctionDescriptor] {
        &self.opd_entries
    }
    pub fn imports(&self) -> &[Import] {
        &self.imports
    }

    /// Maps a guest address to a file offset, excluding zero-filled memory (BSS).
    pub fn v2o(&self, address: u64) -> Option<u64> {
        let (segment, within) = mapped_segment(&self.segments, address)?;
        Some(segment.offset + within)
    }

    pub fn is_code(&self, address: u64) -> bool {
        mapped_segment(
            self.segments.iter().filter(|s| s.flags & PF_X != 0),
            address,
        )
        .is_some()
    }

    pub fn u32(&self, address: u64) -> Result<u32, ParseError> {
        Ok(be32(self.view().bytes(address, 4)?, 0))
    }

    pub fn cstr(&self, address: u64) -> Result<String, ParseError> {
        self.view().cstr(address)
    }

    fn view(&self) -> FileView<'a, '_> {
        FileView {
            data: self.data,
            segments: &self.segments,
        }
    }
}

struct FileView<'data, 'segments> {
    data: &'data [u8],
    segments: &'segments [Segment],
}

impl<'data> FileView<'data, '_> {
    fn bytes(&self, address: u64, size: u64) -> Result<&'data [u8], ParseError> {
        let (segment, within) = mapped_segment(self.segments, address)
            .filter(|(segment, within)| size <= segment.filesz - within)
            .ok_or(ParseError::GuestRange { address, size })?;
        file_range(self.data, segment.offset + within, size, "guest memory")
    }

    fn cstr(&self, address: u64) -> Result<String, ParseError> {
        let (segment, within) = mapped_segment(self.segments, address)
            .ok_or(ParseError::GuestRange { address, size: 1 })?;
        let tail = file_range(
            self.data,
            segment.offset + within,
            segment.filesz - within,
            "guest string",
        )?;
        let end = tail
            .iter()
            .position(|&byte| byte == 0)
            .ok_or(ParseError::UnterminatedString { address })?;
        // The reference parser decodes library names as Latin-1.
        Ok(tail[..end].iter().copied().map(char::from).collect())
    }
}

fn mapped_segment<'a>(
    segments: impl IntoIterator<Item = &'a Segment>,
    address: u64,
) -> Option<(&'a Segment, u64)> {
    segments.into_iter().find_map(|segment| {
        let within = address.checked_sub(segment.vaddr)?;
        (within < segment.filesz).then_some((segment, within))
    })
}

fn load_imports(view: FileView<'_, '_>, prx_param: u64) -> Result<Vec<Import>, ParseError> {
    let params = view.bytes(prx_param, 32)?;
    let start = be32(params, 24);
    let end = be32(params, 28);
    let size = end
        .checked_sub(start)
        .ok_or(ParseError::Invalid("reversed PS3 import bounds"))?;
    if size == 0 {
        return Ok(Vec::new());
    }

    let mut remaining = view.bytes(start.into(), size.into())?;
    let mut imports = Vec::new();
    let names = known_names();
    while let Some(&size) = remaining.first() {
        let size = usize::from(size);
        if size < 0x1c || size > remaining.len() {
            return Err(ParseError::Invalid("invalid PS3 import descriptor size"));
        }
        let (record, rest) = remaining.split_at(size);
        let count = u32::from(be16(record, 6));
        let library = view.cstr(be32(record, 0x10).into())?;
        let nids = be32(record, 0x14);
        let slots = be32(record, 0x18);
        if count != 0 {
            let bytes = count * 4;
            if nids.checked_add(bytes - 1).is_none() || slots.checked_add(bytes - 1).is_none() {
                return Err(ParseError::Invalid(
                    "PS3 import table crosses the 32-bit address space",
                ));
            }
            for (index, word) in view
                .bytes(nids.into(), bytes.into())?
                .chunks_exact(4)
                .enumerate()
            {
                let nid = be32(word, 0);
                imports.push(Import {
                    library: library.clone(),
                    nid,
                    stub_slot: slots + 4 * index as u32,
                    name: names.get(&nid).copied(),
                });
            }
        }
        remaining = rest;
    }
    Ok(imports)
}

/// Derive a PS3 function NID (the little-endian first word of SHA-1(name + suffix)).
pub fn nid_of(name: &str) -> u32 {
    let mut sha = Sha1::new();
    sha.update(name.as_bytes());
    sha.update(NID_SUFFIX);
    u32::from_le_bytes(sha.finalize()[..4].try_into().unwrap())
}

fn known_names() -> &'static HashMap<u32, &'static str> {
    static NAMES: OnceLock<HashMap<u32, &'static str>> = OnceLock::new();
    NAMES.get_or_init(|| {
        include_str!("../../nid_names.txt")
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|name| (nid_of(name), name))
            .collect()
    })
}

fn file_range<'a>(
    data: &'a [u8],
    offset: u64,
    size: u64,
    what: &'static str,
) -> Result<&'a [u8], ParseError> {
    let bounds =
        || Some(usize::try_from(offset).ok()?..usize::try_from(offset.checked_add(size)?).ok()?);
    bounds()
        .and_then(|range| data.get(range))
        .ok_or(ParseError::FileRange { what, offset, size })
}

// Callers first check the containing range and pass fixed field offsets within it.
fn be16(data: &[u8], offset: usize) -> u16 {
    u16::from_be_bytes(data[offset..offset + 2].try_into().unwrap())
}

fn be32(data: &[u8], offset: usize) -> u32 {
    u32::from_be_bytes(data[offset..offset + 4].try_into().unwrap())
}

fn be64(data: &[u8], offset: usize) -> u64 {
    u64::from_be_bytes(data[offset..offset + 8].try_into().unwrap())
}
