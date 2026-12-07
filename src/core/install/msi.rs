//! Recovering the `.cab` payload names an MSI references.
//!
//! An SDK MSI keeps its cabinets *next to it* instead of embedding them: each `.cab` it needs is
//! named by a 36-byte record — 32 ASCII characters, then the `.cab` extension — that sits somewhere
//! in the MSI's own bytes. Upstream scans the file for the four bytes `.cab`, walks 32 bytes back
//! and keeps the 36 bytes it finds; the SDK payload list is then filtered by those names.
//!
//! The scan is chunked with a three-byte overlap so a marker that straddles a chunk boundary is
//! still found, exactly like upstream's `file_seek(&msi, msi.pos - 3)`.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::error::{Error, Result};

/// Length of one `.cab` record: 32 name characters plus the extension.
pub const RECORD_BYTES: usize = 36;
/// How far the record starts before the `.cab` marker.
pub const NAME_OFFSET: usize = 32;
/// Read size, the upstream page size.
pub const CHUNK: usize = 4096;
/// How many bytes of a chunk are re-read at the start of the next one.
pub const OVERLAP: usize = 3;
/// The marker the scan looks for.
pub const MARKER: &[u8; 4] = b".cab";

/// Reads every `.cab` name out of one MSI.
pub fn scan_cab_names(msi: &Path) -> Result<Vec<String>> {
    scan_cab_names_with_chunk(msi, CHUNK)
}

/// [`scan_cab_names`] with an explicit chunk size, so a test can force boundary crossings.
pub fn scan_cab_names_with_chunk(msi: &Path, chunk: usize) -> Result<Vec<String>> {
    let chunk = chunk.max(OVERLAP + MARKER.len());
    let mut scanner = std::fs::File::open(msi)
        .map_err(|error| Error::io(format!("cannot open {}", msi.display()), error))?;
    // A second handle reads the records, so seeking never disturbs the forward scan.
    let mut records = std::fs::File::open(msi)
        .map_err(|error| Error::io(format!("cannot open {}", msi.display()), error))?;

    let mut names: Vec<String> = Vec::new();
    let mut buffer = vec![0_u8; chunk];
    let mut filled = 0_usize;
    let mut base = 0_u64;

    loop {
        let read = scanner
            .read(&mut buffer[filled..chunk])
            .map_err(|error| Error::io(format!("cannot read {}", msi.display()), error))?;
        filled += read;
        let end_of_file = filled < chunk;

        for index in 0..filled.saturating_sub(MARKER.len() - 1) {
            if &buffer[index..index + MARKER.len()] != MARKER {
                continue;
            }
            let marker = base + index as u64;
            let Some(start) = marker.checked_sub(NAME_OFFSET as u64) else {
                // A marker in the first 32 bytes cannot be a record.
                continue;
            };
            if let Some(name) = read_record(&mut records, start)?
                && !names.contains(&name)
            {
                names.push(name);
            }
        }

        if end_of_file {
            break;
        }
        let carry = OVERLAP.min(filled);
        buffer.copy_within(filled - carry..filled, 0);
        base += (filled - carry) as u64;
        filled = carry;
    }
    Ok(names)
}

/// Reads the 36 bytes at `start` and turns them into a name, if they look like one.
fn read_record(records: &mut std::fs::File, start: u64) -> Result<Option<String>> {
    let mut record = [0_u8; RECORD_BYTES];
    records
        .seek(SeekFrom::Start(start))
        .map_err(|error| Error::io("cannot seek inside the MSI", error))?;
    let mut filled = 0;
    while filled < RECORD_BYTES {
        let read = records
            .read(&mut record[filled..])
            .map_err(|error| Error::io("cannot read inside the MSI", error))?;
        if read == 0 {
            break;
        }
        filled += read;
    }
    Ok(cab_name(&record[..filled]))
}

/// Validates one record.
///
/// A record is `xxxxxxxxxxxxxxxxxxxxxxxxxxxxxxxx.cab`: printable ASCII that ends with the marker.
/// Anything else is a `.cab` that merely happens to appear inside the MSI's data, and is dropped —
/// upstream keeps the raw bytes, but the only consumer is a name comparison, so a decoy can only
/// waste a download.
pub fn cab_name(record: &[u8]) -> Option<String> {
    let end = record
        .iter()
        .position(|byte| *byte == 0)
        .unwrap_or(record.len());
    let record = &record[..end];
    if record.len() != RECORD_BYTES || !record.ends_with(MARKER) {
        return None;
    }
    let text = std::str::from_utf8(record).ok()?;
    if !text.bytes().all(|byte| byte.is_ascii_graphic()) {
        return None;
    }
    Some(text.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        std::env::temp_dir().join(format!(
            "ezbuildtools-msi-test-{}-{name}",
            std::process::id()
        ))
    }

    #[test]
    fn a_record_is_thirty_two_printable_characters_and_the_extension() {
        let record = b"0123456789abcdef0123456789abcdef.cab";
        assert_eq!(record.len(), RECORD_BYTES);
        assert_eq!(
            cab_name(record).unwrap(),
            "0123456789abcdef0123456789abcdef.cab"
        );
        assert!(cab_name(b"short.cab").is_none());
        assert!(cab_name(&[0x80; RECORD_BYTES]).is_none());
    }

    #[test]
    fn a_record_that_is_not_terminated_by_the_extension_is_rejected() {
        let mut record = [b'a'; RECORD_BYTES];
        record[RECORD_BYTES - 1] = b'x';
        assert!(cab_name(&record).is_none());
    }

    #[test]
    fn a_marker_at_the_very_start_of_the_file_is_ignored() {
        let path = scratch("marker-at-zero");
        std::fs::write(&path, b".cab").unwrap();
        assert!(scan_cab_names(&path).unwrap().is_empty());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_record_found_across_a_chunk_boundary_is_still_reported() {
        let path = scratch("boundary");
        let mut bytes = vec![0_u8; 200];
        bytes[100..136].copy_from_slice(b"0123456789abcdef0123456789abcdef.cab");
        std::fs::write(&path, &bytes).unwrap();
        // The marker starts at 132, so a 128-byte chunk puts it across the boundary.
        assert_eq!(
            scan_cab_names_with_chunk(&path, 128).unwrap(),
            vec!["0123456789abcdef0123456789abcdef.cab".to_string()]
        );
        let _ = std::fs::remove_file(&path);
    }
}
