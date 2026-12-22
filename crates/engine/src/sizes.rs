//! `profiles.toml`: sizes that wait for a profile's next start, whichever program does it.

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::{EngineError, ErrorCode, Profile, store::Store};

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

const STORE: Store = Store {
    name: "profiles",
    what: "sizes",
};

pub(crate) fn waiting(folder: &Path, profile: &str) -> Result<Sizes, EngineError> {
    STORE.read(folder, profile)
}

/// Empty sizes take the profile out of the file.
pub(crate) fn save(folder: &Path, profile: &str, sizes: Sizes) -> Result<(), EngineError> {
    STORE
        .change(folder, profile, |old| *old = sizes)
        .map(drop::<Sizes>)
}

#[cfg(test)]
mod tests {
    use std::fs;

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
