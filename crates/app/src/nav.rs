//! Where the user is, was, and can go back to. Plain data, so that it can be tested without a
//! window.

use std::collections::BTreeMap;

use engine::{Owner, ResourceKind};
use serde::{Deserialize, Serialize};

/// Which containers a list shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Filter {
    #[default]
    All,
    Project(String),
    /// What has no Compose project.
    NoProject,
    /// What several projects use. Never containers.
    Shared,
    /// Only what can be removed in bulk, of every project. Never containers.
    Removable,
}

impl Filter {
    #[must_use]
    pub fn project(name: Option<&str>) -> Self {
        name.map_or(Self::NoProject, |name| Self::Project(name.to_owned()))
    }

    #[must_use]
    pub fn shows(&self, project: Option<&str>) -> bool {
        match self {
            Self::All => true,
            Self::Project(name) => project == Some(name),
            Self::NoProject => project.is_none(),
            Self::Shared | Self::Removable => false,
        }
    }

    #[must_use]
    pub fn of(owner: &Owner) -> Self {
        match owner {
            Owner::Project(name) => Self::Project(name.clone()),
            Owner::Shared => Self::Shared,
            Owner::Nobody => Self::NoProject,
        }
    }

    /// The same for containers, which are never shared or removed in bulk.
    #[must_use]
    pub fn for_containers(&self) -> Self {
        match self {
            Self::Shared | Self::Removable => Self::All,
            other => other.clone(),
        }
    }
}

/// An open container. The name is kept so that a closed tab can be reopened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// Of containers.
    List(Filter),
    Resources(ResourceKind, Filter),
    Container(Tab),
    /// The page about the profile itself.
    Colima,
}

/// A step of the history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stop {
    pub profile: String,
    pub place: Place,
}

/// What is open in one profile.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Open {
    pub tabs: Vec<Tab>,
    /// The ID of the open tab. `None` is the list.
    pub active: Option<String>,
    pub filter: Filter,
    /// Another list than that of the containers. The open tab waits behind it.
    pub section: Option<ResourceKind>,
    /// The page about the profile is open, over the list.
    pub colima: bool,
}

const HISTORY: usize = 100;

#[derive(Debug, Clone)]
pub struct Nav {
    profile: String,
    open: BTreeMap<String, Open>,
    past: Vec<Stop>,
    future: Vec<Stop>,
}

impl Nav {
    #[must_use]
    pub fn new(profile: &str, open: BTreeMap<String, Open>) -> Self {
        let mut nav = Self {
            profile: String::new(),
            open,
            past: vec![],
            future: vec![],
        };
        nav.enter(profile);
        nav
    }

    #[must_use]
    pub fn profile(&self) -> &str {
        &self.profile
    }

    /// Everything that is open, by profile.
    #[must_use]
    pub fn all(&self) -> &BTreeMap<String, Open> {
        &self.open
    }

    #[must_use]
    pub fn open(&self) -> &Open {
        static NOTHING: Open = Open {
            tabs: vec![],
            active: None,
            filter: Filter::All,
            section: None,
            colima: false,
        };
        self.open.get(&self.profile).unwrap_or(&NOTHING)
    }

    #[must_use]
    pub fn active_tab(&self) -> Option<&Tab> {
        let open = self.open();
        open.tabs
            .iter()
            .filter(|_| open.section.is_none())
            .find(|tab| Some(&tab.id) == open.active.as_ref())
    }

    #[must_use]
    pub fn is_at_colima(&self) -> bool {
        self.open().colima
    }

    /// After a profile was deleted. Not for the one the user is in.
    pub fn forget(&mut self, profile: &str) {
        self.open.remove(profile);
        self.past.retain(|stop| stop.profile != profile);
        self.future.retain(|stop| stop.profile != profile);
    }

    #[must_use]
    pub fn here(&self) -> Stop {
        let place = match (self.open().section, self.active_tab()) {
            _ if self.is_at_colima() => Place::Colima,
            (Some(kind), _) => Place::Resources(kind, self.open().filter.clone()),
            (None, Some(tab)) => Place::Container(tab.clone()),
            (None, None) => Place::List(self.open().filter.clone()),
        };
        Stop {
            profile: self.profile.clone(),
            place,
        }
    }

    /// Goes somewhere new, which clears Forward. Going where you are is not a step.
    pub fn go(&mut self, place: Place) {
        let stop = Stop {
            profile: self.profile.clone(),
            place,
        };
        self.step(stop);
    }

    pub fn switch_profile(&mut self, profile: &str) {
        let before = self.here();
        self.enter(profile);
        if self.here() != before {
            self.leave(before);
        }
    }

    fn step(&mut self, stop: Stop) {
        let before = self.here();
        if stop != before {
            self.arrive(stop);
            self.leave(before);
        }
    }

    fn leave(&mut self, stop: Stop) {
        self.past.push(stop);
        if self.past.len() > HISTORY {
            self.past.remove(0);
        }
        self.future.clear();
    }

    fn enter(&mut self, profile: &str) {
        profile.clone_into(&mut self.profile);
        self.open.entry(profile.to_owned()).or_default();
    }

    fn arrive(&mut self, stop: Stop) {
        self.enter(&stop.profile);
        let open = self.open.entry(stop.profile).or_default();
        open.colima = stop.place == Place::Colima;
        open.section = None;
        match stop.place {
            Place::Colima => open.active = None,
            Place::List(filter) => {
                open.active = None;
                open.filter = filter;
            }
            Place::Resources(kind, filter) => {
                open.section = Some(kind);
                open.filter = filter;
            }
            Place::Container(tab) => {
                open.active = Some(tab.id.clone());
                match open.tabs.iter_mut().find(|other| other.id == tab.id) {
                    Some(same) => *same = tab,
                    None => open.tabs.push(tab),
                }
            }
        }
        if open.section.is_none() {
            // The list behind the tab is that of the containers again.
            open.filter = open.filter.for_containers();
        }
    }

    /// Whether Back would go anywhere. `exists` says if a place is still there.
    #[must_use]
    pub fn can_go_back(&self, exists: impl Fn(&Stop) -> bool) -> bool {
        self.past
            .iter()
            .any(|stop| self.is_other(stop) && exists(stop))
    }

    #[must_use]
    pub fn can_go_forward(&self, exists: impl Fn(&Stop) -> bool) -> bool {
        self.future
            .iter()
            .any(|stop| self.is_other(stop) && exists(stop))
    }

    fn is_other(&self, stop: &Stop) -> bool {
        *stop != self.here()
    }

    pub fn back(&mut self, exists: impl Fn(&Stop) -> bool) {
        let here = self.here();
        while let Some(stop) = self.past.pop() {
            if stop != here && exists(&stop) {
                self.arrive(stop);
                self.future.push(here);
                return;
            }
        }
    }

    pub fn forward(&mut self, exists: impl Fn(&Stop) -> bool) {
        let here = self.here();
        while let Some(stop) = self.future.pop() {
            if stop != here && exists(&stop) {
                self.arrive(stop);
                self.past.push(here);
                return;
            }
        }
    }

    /// Closing the open tab goes to the one after it, or else before it, or else to the list.
    pub fn close(&mut self, id: &str) {
        let before = self.here();
        let Some(open) = self.open.get_mut(&self.profile) else {
            return;
        };
        let Some(index) = open.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };
        open.tabs.remove(index);
        if open.active.as_deref() == Some(id) {
            let next = open.tabs.get(index).or_else(|| open.tabs.last());
            open.active = next.map(|tab| tab.id.clone());
            self.leave(before);
        }
    }

    /// Drops the tabs of containers that are gone. Not a step: the user did not go anywhere.
    /// Returns the names of the dropped ones.
    pub fn drop_missing(&mut self, exists: impl Fn(&str) -> bool) -> Vec<String> {
        let Some(open) = self.open.get_mut(&self.profile) else {
            return vec![];
        };
        let gone = open
            .tabs
            .iter()
            .filter(|tab| !exists(&tab.id))
            .map(|tab| tab.name.clone());
        let gone = gone.collect();
        open.tabs.retain(|tab| exists(&tab.id));
        if open.active.as_ref().is_some_and(|id| !exists(id)) {
            open.active = None;
        }
        gone
    }

    /// Moves a tab to the place of another one.
    pub fn move_tab(&mut self, id: &str, to: usize) {
        let Some(open) = self.open.get_mut(&self.profile) else {
            return;
        };
        if let Some(from) = open.tabs.iter().position(|tab| tab.id == id) {
            let tab = open.tabs.remove(from);
            open.tabs.insert(to.min(open.tabs.len()), tab);
        }
    }

    /// Goes to a tab by its place in the bar. 0 is the list.
    pub fn go_to_index(&mut self, index: usize) {
        if self.open().section.is_some() {
            // Its bar has only the list.
            return;
        }
        let place = match index.checked_sub(1) {
            None => Some(Place::List(self.open().filter.clone())),
            Some(index) => self.open().tabs.get(index).cloned().map(Place::Container),
        };
        if let Some(place) = place {
            self.go(place);
        }
    }

    /// The next tab (`1`) or the previous one (`-1`), round and round. The list is one of them.
    pub fn cycle(&mut self, by: isize) {
        let open = self.open();
        let count = open.tabs.len() + 1;
        let now = open
            .active
            .as_ref()
            .and_then(|id| open.tabs.iter().position(|tab| tab.id == *id))
            .map_or(0, |index| index + 1);
        let next = if by >= 0 {
            (now + 1) % count
        } else {
            (now + count - 1) % count
        };
        self.go_to_index(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nav() -> Nav {
        Nav::new("default", BTreeMap::new())
    }

    fn tab(id: &str) -> Place {
        Place::Container(Tab {
            id: id.into(),
            name: id.to_uppercase(),
        })
    }

    fn list(project: &str) -> Place {
        Place::List(Filter::Project(project.into()))
    }

    const ANY: fn(&Stop) -> bool = |_| true;

    #[test]
    fn opening_an_open_container_goes_to_its_tab() {
        let mut nav = nav();
        for id in ["a", "b", "a"] {
            nav.go(tab(id));
        }
        assert_eq!(nav.open().tabs.len(), 2);
        assert_eq!(nav.active_tab().unwrap().id, "a");
    }

    #[test]
    fn a_project_filters_the_list_and_keeps_the_tabs() {
        let mut nav = nav();
        nav.go(tab("a"));
        nav.go(list("shop"));
        assert_eq!(nav.open().active, None);
        assert_eq!(nav.open().filter, Filter::Project("shop".into()));
        assert_eq!(nav.open().tabs.len(), 1);
    }

    #[test]
    fn another_section_keeps_the_open_tab() {
        let volumes = || Place::Resources(ResourceKind::Volume, Filter::Shared);
        let mut nav = nav();
        nav.go(tab("a"));
        nav.go(volumes());
        assert_eq!((nav.here().place, nav.active_tab()), (volumes(), None));
        nav.cycle(1);
        assert_eq!(nav.here().place, volumes(), "its bar has only the list");
        assert_eq!(nav.open().active.as_deref(), Some("a"));
        nav.back(ANY);
        assert_eq!(nav.active_tab().unwrap().id, "a");
        assert_eq!(nav.open().filter, Filter::All, "containers are not shared");
    }

    #[test]
    fn back_and_forward() {
        let mut nav = nav();
        nav.go(list("shop"));
        nav.go(tab("a"));
        nav.go(tab("a"));
        nav.back(ANY);
        assert_eq!(
            nav.here().place,
            list("shop"),
            "the same place twice is one step"
        );
        nav.back(ANY);
        assert_eq!(nav.here().place, Place::List(Filter::All));
        assert!(!nav.can_go_back(ANY) && nav.can_go_forward(ANY));
        nav.forward(ANY);
        nav.forward(ANY);
        assert_eq!(nav.here().place, tab("a"));
        nav.back(ANY);
        nav.go(tab("b"));
        assert!(
            !nav.can_go_forward(ANY),
            "going somewhere new clears Forward"
        );
    }

    #[test]
    fn back_reopens_a_closed_tab() {
        let mut nav = nav();
        nav.go(tab("a"));
        nav.close("a");
        assert_eq!(nav.here().place, Place::List(Filter::All));
        nav.back(ANY);
        assert_eq!(nav.active_tab().unwrap().id, "a");
    }

    #[test]
    fn back_skips_places_that_are_gone() {
        let mut nav = nav();
        nav.go(list("gone"));
        nav.go(tab("a"));
        nav.go(tab("b"));
        nav.drop_missing(|id| id != "a");
        let exists = |stop: &Stop| stop.place != tab("a") && stop.place != list("gone");
        assert!(nav.can_go_back(exists));
        nav.back(exists);
        assert_eq!(nav.here().place, Place::List(Filter::All));
        assert!(!nav.can_go_back(exists));
    }

    #[test]
    fn a_deleted_container_closes_its_tab_without_a_step() {
        let mut nav = nav();
        nav.go(tab("a"));
        assert_eq!(nav.drop_missing(|_| false), ["A"]);
        assert_eq!(nav.here().place, Place::List(Filter::All));
        assert!(!nav.can_go_back(ANY));
    }

    #[test]
    fn closing_goes_to_the_neighbour() {
        let mut nav = nav();
        for id in ["a", "b", "c"] {
            nav.go(tab(id));
        }
        nav.go(tab("b"));
        nav.close("b");
        assert_eq!(nav.active_tab().unwrap().id, "c");
        nav.close("c");
        assert_eq!(nav.active_tab().unwrap().id, "a");
        nav.go(Place::List(Filter::All));
        nav.close("a");
        assert_eq!(nav.here().place, Place::List(Filter::All));
    }

    #[test]
    fn each_profile_has_its_own_tabs_and_is_a_step() {
        let mut nav = nav();
        nav.go(tab("a"));
        nav.switch_profile("work");
        assert!(nav.open().tabs.is_empty());
        nav.back(ANY);
        assert_eq!(
            (nav.profile(), nav.active_tab().unwrap().id.as_str()),
            ("default", "a")
        );
    }

    #[test]
    fn cycles_through_the_list_and_the_tabs() {
        let mut nav = nav();
        nav.go(tab("a"));
        nav.go(tab("b"));
        nav.cycle(1);
        assert_eq!(nav.active_tab(), None);
        nav.cycle(-1);
        assert_eq!(nav.active_tab().unwrap().id, "b");
        nav.go_to_index(1);
        assert_eq!(nav.active_tab().unwrap().id, "a");
        nav.go_to_index(9);
        assert_eq!(nav.active_tab().unwrap().id, "a");
    }

    #[test]
    fn tabs_can_be_moved() {
        let mut nav = nav();
        for id in ["a", "b", "c"] {
            nav.go(tab(id));
        }
        nav.move_tab("c", 0);
        nav.move_tab("a", 9);
        let ids: Vec<_> = nav.open().tabs.iter().map(|tab| tab.id.as_str()).collect();
        assert_eq!(ids, ["c", "b", "a"]);
    }
}
