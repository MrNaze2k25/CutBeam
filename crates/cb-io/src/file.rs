use crate::{IoError, MAX_FILE_BYTES};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub(crate) fn read(path: &Path) -> Result<Vec<u8>, IoError> {
    let fail = |source| IoError::File {
        path: path.to_owned(),
        source,
    };
    if fs::metadata(path).map_err(fail)?.len() > MAX_FILE_BYTES {
        return Err(IoError::TooLarge(path.to_owned()));
    }
    fs::read(path).map_err(fail)
}

/// Writes next to the target, then renames. A crash never leaves half a file.
pub fn write_atomically(path: &Path, data: &[u8]) -> Result<(), IoError> {
    let fail = |source| IoError::File {
        path: path.to_owned(),
        source,
    };
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let temporary: PathBuf = path.with_file_name(name);
    let result = fs::File::create(&temporary)
        .and_then(|mut file| {
            file.write_all(data)?;
            file.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, path));
    if result.is_err() {
        // Best effort: the first error is the one worth reporting.
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(fail)
}
