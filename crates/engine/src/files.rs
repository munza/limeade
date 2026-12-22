//! Changes to files that belong to the user.

use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

/// Through a temporary file next to it, so that a crash cannot leave half a file. Keeps who may
/// read it; a new one is for the user alone.
pub(crate) fn replace(path: &Path, text: &str) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mode = match path.metadata() {
        Ok(meta) => meta.permissions().mode() & 0o777,
        Err(error) if error.kind() == io::ErrorKind::NotFound => 0o600,
        Err(error) => return Err(error),
    };
    let new = beside(path, &format!(".new-{}", std::process::id()));
    let write = || {
        let mut file = create(&new, mode)?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        fs::rename(&new, path)
    };
    write().inspect_err(|_| {
        // Nothing uses it. What went wrong is in the error.
        drop(fs::remove_file(&new));
    })
}

/// Copies a file to a name that is still free, and returns that.
pub(crate) fn back_up(path: &Path) -> io::Result<PathBuf> {
    let text = fs::read(path)?;
    let mode = path.metadata()?.permissions().mode() & 0o777;
    let mut number = 1;
    loop {
        let copy = beside(path, &format!(".backup-{number}"));
        match create(&copy, mode) {
            Ok(mut file) => {
                file.write_all(&text)?;
                return Ok(copy);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => number += 1,
            Err(error) => return Err(error),
        }
    }
}

/// Never opens a file that exists. The mode holds from the first byte, since it may be a secret.
fn create(path: &Path, mode: u32) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

fn beside(path: &Path, end: &str) -> PathBuf {
    let mut name = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(end);
    path.with_file_name(name)
}
