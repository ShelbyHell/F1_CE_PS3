mod common;

use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicU64, Ordering},
};

struct TempElf(PathBuf);

impl TempElf {
    fn new(data: &[u8]) -> Self {
        static SERIAL: AtomicU64 = AtomicU64::new(0);
        let serial = SERIAL.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("ps3elf-test-{}-{serial}.elf", std::process::id()));
        fs::write(&path, data).unwrap();
        Self(path)
    }
}

impl Drop for TempElf {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[test]
fn outputs_json_metadata_for_a_synthetic_elf() {
    let temp = TempElf::new(&common::fixture());
    let output = Command::new(env!("CARGO_BIN_EXE_ps3elf"))
        .arg(&temp.0)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stderr.is_empty());
    let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report["entry"], common::BASE);
    assert_eq!(report["entry_descriptor"]["toc"], 0x1_8000);
    assert_eq!(report["sections"].as_array().unwrap().len(), 21);
    assert_eq!(report["opd_entries"].as_array().unwrap().len(), 2);
    assert_eq!(report["imports"][0]["name"], "cellFsOpen");
    assert!(report["imports"][1]["name"].is_null());
    assert!(report.get("discovery").is_none());
}

#[test]
fn discovery_flag_outputs_functions_and_import_indices() {
    let temp = TempElf::new(&common::discovery_fixture());
    for before_path in [true, false] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ps3elf"));
        if before_path {
            command.arg("--discover").arg(&temp.0);
        } else {
            command.arg(&temp.0).arg("--discover");
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let report: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let discovery = &report["discovery"];
        assert_eq!(discovery["functions"].as_array().unwrap().len(), 5);
        assert_eq!(discovery["functions"][0]["kind"], "opd");
        assert_eq!(discovery["stubs"][0]["import_index"], 0);
        assert_eq!(discovery["stubs"][1]["import_index"], 1);
        assert!(discovery["stubs"][2]["import_index"].is_null());
    }
}

#[test]
fn discovery_errors_do_not_emit_partial_metadata() {
    let temp = TempElf::new(&common::fixture()); // no code sections
    let output = Command::new(env!("CARGO_BIN_EXE_ps3elf"))
        .arg("--discover")
        .arg(&temp.0)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("entry function"));
}

#[test]
fn reports_invalid_files_without_a_panic_or_partial_json() {
    let temp = TempElf::new(b"not an ELF");
    let output = Command::new(env!("CARGO_BIN_EXE_ps3elf"))
        .arg(&temp.0)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("ELF header"));
    assert!(!stderr.contains("panicked"));
}

#[test]
fn reports_missing_input_files() {
    let temp = TempElf::new(b"");
    let missing = temp.0.clone();
    drop(temp);
    let output = Command::new(env!("CARGO_BIN_EXE_ps3elf"))
        .arg(missing)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("ps3elf:"));
}

#[test]
fn has_help_and_rejects_missing_or_extra_arguments() {
    let help = Command::new(env!("CARGO_BIN_EXE_ps3elf"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("Usage:"));
    for args in [
        vec![],
        vec!["one", "two"],
        vec!["--discover"],
        vec!["--unknown"],
        vec!["--discover", "--discover", "one"],
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ps3elf"))
            .args(args)
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
        assert!(String::from_utf8_lossy(&output.stderr).contains("Usage:"));
    }
}
