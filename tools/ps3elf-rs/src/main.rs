use ps3elf::{
    FunctionDescriptor, Import, Ps3Elf, Section, Segment,
    functions::{self, Discovery},
};
use serde::Serialize;
use std::{env, error::Error, ffi::OsString, fs, io, io::Write, path::Path, process::ExitCode};

#[derive(Serialize)]
struct Report<'a> {
    entry: u64,
    entry_descriptor: FunctionDescriptor,
    segments: &'a [Segment],
    sections: &'a [Section],
    opd_entries: &'a [FunctionDescriptor],
    imports: &'a [Import],
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery: Option<Discovery>,
}

fn inspect(path: &Path, discover: bool) -> Result<(), Box<dyn Error>> {
    let data = fs::read(path)?;
    let elf = Ps3Elf::parse(&data)?;
    let report = Report {
        entry: elf.entry(),
        entry_descriptor: elf.entry_descriptor(),
        segments: elf.segments(),
        sections: elf.sections(),
        opd_entries: elf.opd_entries(),
        imports: elf.imports(),
        discovery: discover.then(|| functions::discover(&elf)).transpose()?,
    };
    let mut out = io::BufWriter::new(io::stdout().lock());
    serde_json::to_writer(&mut out, &report)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

fn main() -> ExitCode {
    const USAGE: &str = "Usage: ps3elf [--discover] [--] <decrypted PPU ELF>\nPrints ELF metadata as JSON; --discover adds functions and import stubs.";
    let mut path: Option<OsString> = None;
    let mut discover = false;
    let mut positional = false;
    for arg in env::args_os().skip(1) {
        if !positional && (arg == "--help" || arg == "-h") {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        } else if !positional && arg == "--discover" && !discover {
            discover = true;
        } else if !positional && arg == "--" {
            positional = true;
        } else if path.is_none() && (positional || !arg.to_string_lossy().starts_with('-')) {
            path = Some(arg);
        } else {
            eprintln!("{USAGE}");
            return ExitCode::from(2);
        }
    }
    let Some(path) = path else {
        eprintln!("{USAGE}");
        return ExitCode::from(2);
    };
    let path = Path::new(&path);
    if let Err(error) = inspect(path, discover) {
        eprintln!("ps3elf: {}: {error}", path.display());
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
