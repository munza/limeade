//! `state.toml`: how the user left the window. Not the user's config, which is another file.

use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    path::Path,
};

use serde::{Deserialize, Serialize};

use crate::{
    columns::Chosen,
    nav::{Filter, Nav, Open, Tab},
};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// The one that was open.
    pub profile: Option<String>,
    pub window: Option<WindowSize>,
    pub sidebar_width: Option<f32>,
    pub sidebar_hidden: bool,
    pub details_width: Option<f32>,
    /// The part of a container's tab that its log has.
    pub log_part: Option<f32>,
    /// By the name of the column.
    pub columns: Chosen,
    pub profiles: BTreeMap<String, SavedProfile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WindowSize {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedProfile {
    pub filter: Filter,
    pub active: Option<String>,
    /// Projects whose nested ones are hidden in the sidebar.
    pub folded: BTreeSet<String>,
    pub tabs: Vec<Tab>,
}

impl Saved {
    /// A missing or broken file gives the defaults: losing the layout must not stop the app.
    #[must_use]
    pub fn load(path: &Path) -> Self {
        let text = match std::fs::read_to_string(path) {
            Ok(text) => text,
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    tracing::warn!(%error, path = %path.display(), "saved layout not read");
                }
                return Self::default();
            }
        };
        toml::from_str(&text).unwrap_or_else(|error| {
            tracing::warn!(%error, path = %path.display(), "saved layout ignored");
            Self::default()
        })
    }

    /// Through a temporary file, so that a crash cannot leave half a file.
    pub fn store(&self, path: &Path) -> io::Result<()> {
        let text = toml::to_string(self).map_err(io::Error::other)?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let temporary = path.with_extension("toml.new");
        std::fs::write(&temporary, text)?;
        std::fs::rename(temporary, path)
    }

    #[must_use]
    pub fn open(&self) -> BTreeMap<String, Open> {
        let open = |saved: &SavedProfile| Open {
            tabs: saved.tabs.clone(),
            active: saved.active.clone(),
            // The app opens with the containers.
            filter: saved.filter.for_containers(),
            section: None,
            colima: false,
        };
        self.profiles
            .iter()
            .map(|(name, saved)| (name.clone(), open(saved)))
            .collect()
    }

    #[must_use]
    pub fn folds(&self) -> BTreeMap<String, BTreeSet<String>> {
        let folds = self.profiles.iter();
        folds
            .map(|(name, saved)| (name.clone(), saved.folded.clone()))
            .collect()
    }

    pub fn set_profiles(&mut self, nav: &Nav, folds: &BTreeMap<String, BTreeSet<String>>) {
        let saved = |(name, open): (&String, &Open)| {
            let profile = SavedProfile {
                filter: open.filter.clone(),
                active: open.active.clone(),
                folded: folds.get(name).cloned().unwrap_or_default(),
                tabs: open.tabs.clone(),
            };
            (name.clone(), profile)
        };
        self.profile = Some(nav.profile().to_owned());
        self.profiles = nav.all().iter().map(saved).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nav::Place;

    #[test]
    fn comes_back_as_it_was() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("new/state.toml");
        let mut nav = Nav::new("default", BTreeMap::new());
        nav.go(Place::List(Filter::Project("shop".into())));
        nav.go(Place::Container(Tab {
            id: "1".into(),
            name: "shop / web".into(),
        }));
        nav.switch_profile("work");
        let folds = BTreeMap::from([("default".to_owned(), BTreeSet::from(["shop".to_owned()]))]);
        let mut saved = Saved {
            window: Some(WindowSize {
                x: 1.0,
                y: 2.0,
                width: 900.0,
                height: 600.0,
            }),
            sidebar_width: Some(300.0),
            sidebar_hidden: true,
            details_width: Some(500.0),
            log_part: Some(0.5),
            columns: Chosen::from([("image".to_owned(), 300.0)]),
            ..Saved::default()
        };
        saved.set_profiles(&nav, &folds);
        saved.store(&path).unwrap();

        let loaded = Saved::load(&path);
        assert_eq!(loaded, saved);
        assert_eq!(
            Nav::new("default", loaded.open()).active_tab().unwrap().id,
            "1"
        );
        assert_eq!(loaded.folds()["default"], folds["default"]);
    }

    #[test]
    fn a_missing_or_broken_file_gives_the_defaults() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("state.toml");
        assert_eq!(Saved::load(&path), Saved::default());
        std::fs::write(&path, "sidebar_width = \"wide\"").unwrap();
        assert_eq!(Saved::load(&path), Saved::default());
    }
}
