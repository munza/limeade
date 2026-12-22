//! `profiles.toml`: sizes that wait for a profile's next start, whichever program does it.

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Deserialize, Serialize};

use crate::{EngineError, ErrorCode, Profile};

/// What a virtual machine gets. `None` leaves what it has.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sizes {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cpus: Option<u32>,
    /// In GB of 1024 MB, as Colima counts.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub memory: Option<u32>,
    /// As `memory`. A disk can only grow.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub disk: Option<u32>,
}

const GB: u64 = 1 << 30;

impl Sizes {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// These, and where they say nothing, the others.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self {
            cpus: self.cpus.or(other.cpus),
            memory: self.memory.or(other.memory),
            disk: self.disk.or(other.disk),
        }
    }

    pub(crate) fn check(&self, profile: Option<&Profile>) -> Result<(), EngineError> {
        let wrong = |cause: String| {
            EngineError::new(ErrorCode::InvalidSize, "These sizes cannot be used").cause(cause)
        };
        if [self.cpus, self.memory, self.disk].contains(&Some(0)) {
            return Err(wrong("A size must be 1 or more".into()));
        }
        let now = profile.map_or(0, |profile| profile.disk / GB);
        match self.disk {
            Some(disk) if u64::from(disk) < now => Err(wrong(format!(
                "The disk has {now} GB, and a disk can only grow"
            ))),
            _ => Ok(()),
        }
    }

    pub(crate) fn flags(&self) -> Vec<String> {
        [
            ("--cpus", self.cpus),
            ("--memory", self.memory),
            ("--disk", self.disk),
        ]
        .into_iter()
        .filter_map(|(flag, size)| Some([flag.to_owned(), size?.to_string()]))
        .flatten()
        .collect()
    }
}

pub(crate) fn waiting(folder: &Path, profile: &str) -> Result<Sizes, EngineError> {
    let all = read(folder)?;
    Ok(all.get(profile).copied().unwrap_or_default())
}

/// Empty sizes take the profile out of the file.
pub(crate) fn save(folder: &Path, profile: &str, sizes: Sizes) -> Result<(), EngineError> {
    let write = || -> io::Result<Result<(), EngineError>> {
        fs::create_dir_all(folder.join("locks"))?;
        // Another program may change another profile at the same moment. This takes no time, so
        // wait for it.
        let lock = fs::File::create(folder.join("locks/profiles.lock"))?;
        lock.lock()?;
        let mut all = match read(folder) {
            Ok(all) => all,
            Err(error) => return Ok(Err(error)),
        };
        if sizes.is_empty() {
            if all.remove(profile).is_none() {
                return Ok(Ok(()));
            }
        } else {
            all.insert(profile.to_owned(), sizes);
        }
        let text = toml::to_string(&all).map_err(io::Error::other)?;
        let new = folder.join("profiles.toml.new");
        fs::write(&new, text)?;
        fs::rename(new, folder.join("profiles.toml"))?;
        Ok(Ok(()))
    };
    write().unwrap_or_else(|error| {
        Err(
            EngineError::new(ErrorCode::Internal, "The sizes could not be saved")
                .cause(error.to_string())
                .fix(format!("Check that {} can be written", folder.display())),
        )
    })
}

fn read(folder: &Path) -> Result<BTreeMap<String, Sizes>, EngineError> {
    let path = folder.join("profiles.toml");
    let failed = |cause: String| {
        EngineError::new(
            ErrorCode::ConfigInvalid,
            "The saved sizes could not be read",
        )
        .cause(cause)
        .fix(format!("Correct or delete {}", path.display()))
    };
    match fs::read_to_string(&path) {
        Ok(text) => toml::from_str(&text).map_err(|error| failed(error.to_string())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(error) => Err(failed(error.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_each_profile_apart() {
        let folder = tempfile::tempdir().unwrap();
        let folder = folder.path();
        let cpus = |cpus| Sizes {
            cpus: Some(cpus),
            ..Sizes::default()
        };
        assert!(waiting(folder, "a").unwrap().is_empty());
        save(folder, "a", cpus(4)).unwrap();
        save(folder, "b.c", cpus(6)).unwrap();
        assert_eq!(waiting(folder, "a"), Ok(cpus(4)));
        save(folder, "a", Sizes::default()).unwrap();
        assert!(waiting(folder, "a").unwrap().is_empty());
        assert_eq!(waiting(folder, "b.c"), Ok(cpus(6)));

        fs::write(folder.join("profiles.toml"), "a = ").unwrap();
        assert!(
            save(folder, "a", cpus(1)).is_err(),
            "a broken file is not overwritten"
        );
    }

    #[test]
    fn a_disk_only_grows() {
        let profile: Profile = serde_json::from_str(&format!(
            r#"{{"name":"a","status":"Stopped","disk":{}}}"#,
            60 * GB
        ))
        .unwrap();
        let check = |disk| {
            Sizes {
                disk: Some(disk),
                ..Sizes::default()
            }
            .check(Some(&profile))
        };
        assert!(check(60).is_ok() && check(61).is_ok());
        assert!(check(59).unwrap_err().to_string().contains("60 GB"));
        assert!(check(0).is_err());
    }
}
