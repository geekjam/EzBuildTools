//! `.cab` recovery from a synthetic MSI.
//!
//! The fixture is a 360-byte file with real records at offsets that matter: one at offset 0, one
//! whose marker straddles a 128-byte chunk boundary, one whose marker straddles a 256-byte boundary,
//! a decoy `.cab` preceded by binary junk, and a duplicate record. The chunk sizes below are chosen
//! so the same fixture exercises every boundary case the streaming scan has to survive.

use std::path::Path;

use ezbuildtools::core::install::msi::{RECORD_BYTES, scan_cab_names, scan_cab_names_with_chunk};

const FIXTURE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/fixtures/msi_with_cabs.bin"
);

fn expected() -> Vec<String> {
    vec![
        "a".repeat(32) + ".cab",
        "b".repeat(32) + ".cab",
        "c".repeat(32) + ".cab",
        "d".repeat(32) + ".cab",
    ]
}

#[test]
fn every_valid_record_is_found_once_in_file_order() {
    let names = scan_cab_names(Path::new(FIXTURE)).unwrap();
    assert_eq!(names, expected());
}

#[test]
fn the_scan_is_independent_of_the_chunk_size() {
    for chunk in [7, 8, 36, 64, 100, 128, 256, 4096] {
        let names = scan_cab_names_with_chunk(Path::new(FIXTURE), chunk).unwrap();
        assert_eq!(names, expected(), "chunk size {chunk}");
    }
}

#[test]
fn a_decoy_marker_preceded_by_binary_junk_is_ignored() {
    let names = scan_cab_names(Path::new(FIXTURE)).unwrap();
    assert_eq!(
        names.len(),
        4,
        "the decoy at offset 192 must not be reported"
    );
    assert!(
        !names
            .iter()
            .any(|name| !name.bytes().all(|b| b.is_ascii_graphic()))
    );
}

#[test]
fn a_record_at_offset_zero_is_found() {
    let names = scan_cab_names_with_chunk(Path::new(FIXTURE), 4096).unwrap();
    assert_eq!(names.first().unwrap(), &("a".repeat(32) + ".cab"));
}

#[test]
fn duplicate_records_collapse() {
    let names = scan_cab_names(Path::new(FIXTURE)).unwrap();
    let duplicates = names
        .iter()
        .filter(|name| name.starts_with(&"a".repeat(32)));
    assert_eq!(duplicates.count(), 1);
}

#[test]
fn a_file_without_records_yields_nothing() {
    let path =
        std::env::temp_dir().join(format!("ezbuildtools-cab-test-{}.bin", std::process::id()));
    std::fs::write(&path, vec![0x41_u8; 512]).unwrap();
    assert!(scan_cab_names(&path).unwrap().is_empty());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn a_missing_file_is_an_io_error() {
    let missing = FIXTURE.replace("msi_with_cabs.bin", "nope.bin");
    let error = scan_cab_names(Path::new(&missing)).unwrap_err();
    assert!(error.to_string().contains("cannot open"), "{error}");
}

#[test]
fn a_record_is_thirty_six_bytes_long() {
    assert_eq!(RECORD_BYTES, 36);
}
