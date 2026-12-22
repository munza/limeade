//! One change per profile at a time, across every program that uses this engine.

use std::{
    fs::{self, File, TryLockError},
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
    process::Stdio,
};

use crate::{EngineError, ErrorCode};

/// The system releases it when the last program that has the file open ends. Colima gets the file
/// too, so the lock lasts as long as Colima works, also when our own program closes first.
#[derive(Debug)]
pub(crate) struct Lock(File);

impl Lock {
    /// Does not wait. `work` tells others what goes on, such as `start`.
    pub(crate) fn take(folder: &Path, profile: &str, work: &str) -> Result<Self, EngineError> {
        Self::open(folder, &format!("profile-{profile}"), profile, work)
    }

    /// For the work on one Compose project. A project's name has no dot, so no two share a file.
    pub(crate) fn project(
        folder: &Path,
        profile: &str,
        project: &str,
        work: &str,
    ) -> Result<Self, EngineError> {
        Self::open(
            folder,
            &format!("project-{profile}.{project}"),
            project,
            work,
        )
    }

    fn open(folder: &Path, file: &str, of: &str, work: &str) -> Result<Self, EngineError> {
        let failed = |error: io::Error| {
            EngineError::new(ErrorCode::Internal, format!("{of} could not be locked"))
                .cause(error.to_string())
                .fix(format!("Check that {} can be written", folder.display()))
        };
        fs::create_dir_all(folder).map_err(failed)?;
        let mut file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(folder.join(format!("{file}.lock")))
            .map_err(failed)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                let mut other = String::new();
                // What it is only makes the message better.
                let known = file.read_to_string(&mut other).is_ok() && !other.trim().is_empty();
                let other = if known { other.trim() } else { "change" };
                return Err(EngineError::new(
                    ErrorCode::Busy,
                    format!("Another {other} of {of} is still going on"),
                )
                .fix("Try again when it is done"));
            }
            Err(TryLockError::Error(error)) => return Err(failed(error)),
        }
        file.set_len(0)
            .and_then(|()| file.seek(SeekFrom::Start(0)))
            .and_then(|_| file.write_all(work.as_bytes()))
            .map_err(failed)?;
        Ok(Self(file))
    }

    /// Standard input for the program that does the work. It is at its end, so nothing is read.
    /// Colima does not pass it on to what stays running after it.
    pub(crate) fn share(&self) -> io::Result<Stdio> {
        self.0.try_clone().map(Into::into)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_caller_is_told_what_goes_on() {
        let folder = tempfile::tempdir().unwrap();
        let take = |profile, work| Lock::take(folder.path(), profile, work);
        let first = take("a", "start").unwrap();
        let busy = take("a", "stop").unwrap_err();
        assert_eq!(busy.code, ErrorCode::Busy);
        assert_eq!(busy.message, "Another start of a is still going on");
        drop(take("b", "stop").unwrap());

        // A program that got it keeps it, also when we let go.
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("5")
            .stdin(first.share().unwrap())
            .spawn()
            .unwrap();
        drop(first);
        assert_eq!(take("a", "stop").unwrap_err().code, ErrorCode::Busy);
        child.kill().unwrap();
        child.wait().unwrap();
        take("a", "stop").unwrap();
    }
}
