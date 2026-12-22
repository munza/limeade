//! Our own small files that every program with this engine reads and writes.

use std::{collections::BTreeMap, fs, io, path::Path};

use serde::{Serialize, de::DeserializeOwned};

use crate::{EngineError, ErrorCode, files};

/// A table by profile, in a file of its own.
pub(crate) struct Store {
    pub(crate) name: &'static str,
    /// What is in it, for messages, such as `sizes`.
    pub(crate) what: &'static str,
}

type Table<T> = BTreeMap<String, T>;

impl Store {
    /// What one profile has.
    pub(crate) fn read<T>(&self, folder: &Path, profile: &str) -> Result<T, EngineError>
    where
        T: DeserializeOwned + Default,
    {
        Ok(self.all(folder)?.remove(profile).unwrap_or_default())
    }

    /// An empty value takes the profile out of the file. Writes only what is new.
    pub(crate) fn change<T>(
        &self,
        folder: &Path,
        profile: &str,
        change: impl FnOnce(&mut T),
    ) -> Result<T, EngineError>
    where
        T: Serialize + DeserializeOwned + Default + PartialEq + Clone,
    {
        let failed = |error: io::Error| {
            EngineError::new(
                ErrorCode::Internal,
                format!("The {} could not be saved", self.what),
            )
            .cause(error.to_string())
            .fix(format!("Check that {} can be written", folder.display()))
        };
        let locks = folder.join("locks");
        fs::create_dir_all(&locks).map_err(failed)?;
        // Another program may change another profile at the same moment. This takes no time, so
        // wait for it.
        let lock = fs::File::create(locks.join(format!("{}.lock", self.name))).map_err(failed)?;
        lock.lock().map_err(failed)?;
        let mut all: Table<T> = self.all(folder)?;
        let old = all.get(profile).cloned().unwrap_or_default();
        let mut new = old.clone();
        change(&mut new);
        if new != old {
            if new == T::default() {
                all.remove(profile);
            } else {
                all.insert(profile.to_owned(), new.clone());
            }
            let text = toml::to_string(&all).map_err(|error| failed(io::Error::other(error)))?;
            files::replace(&folder.join(format!("{}.toml", self.name)), &text).map_err(failed)?;
        }
        Ok(new)
    }

    fn all<T: DeserializeOwned>(&self, folder: &Path) -> Result<Table<T>, EngineError> {
        let path = folder.join(format!("{}.toml", self.name));
        let failed = |cause: String| {
            EngineError::new(
                ErrorCode::ConfigInvalid,
                format!("The saved {} could not be read", self.what),
            )
            .cause(cause)
            .fix(format!("Correct or delete {}", path.display()))
        };
        match fs::read_to_string(&path) {
            Ok(text) => toml::from_str(&text).map_err(|error| failed(error.to_string())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Table::new()),
            Err(error) => Err(failed(error.to_string())),
        }
    }
}
