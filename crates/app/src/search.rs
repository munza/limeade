//! Finds containers, projects and other things by words.

use engine::ResourceKind;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Goal {
    /// `None` for containers without a project.
    Project(Option<String>),
    Container(String),
    Resource(ResourceKind, String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    /// What else it can be found by, such as its image.
    pub other: String,
    pub goal: Goal,
}

/// Every word has to match somewhere. Matches in the name come first, and those at its start
/// before the rest.
#[must_use]
pub fn find<'a>(entries: &'a [Entry], query: &str) -> Vec<&'a Entry> {
    let query = query.to_lowercase();
    let words: Vec<&str> = query.split_whitespace().collect();
    let mut found: Vec<(u8, &Entry)> = entries
        .iter()
        .filter_map(|entry| {
            let name = entry.name.to_lowercase();
            let other = entry.other.to_lowercase();
            let rank = if words.iter().all(|word| name.contains(word)) {
                let first = words.first().copied().unwrap_or_default();
                let starts = name
                    .split(|c: char| !c.is_alphanumeric())
                    .any(|part| part.starts_with(first));
                u8::from(!starts)
            } else if words
                .iter()
                .all(|word| name.contains(word) || other.contains(word))
            {
                2
            } else {
                return None;
            };
            Some((rank, entry))
        })
        .collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, entry)| entry).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_before_other_matches() {
        let entry = |name: &str, other: &str| Entry {
            name: name.into(),
            other: other.into(),
            goal: Goal::Container(name.into()),
        };
        let entries = [
            entry("shop / web", "postgres-client:1"),
            entry("shop / mypostgres", ""),
            entry("blog / postgres", ""),
        ];
        let names = |query| -> Vec<_> {
            let found = find(&entries, query).into_iter();
            found.map(|entry| entry.name.as_str()).collect()
        };
        assert_eq!(
            names("Postgres"),
            ["blog / postgres", "shop / mypostgres", "shop / web"]
        );
        assert_eq!(names("shop client"), ["shop / web"]);
        assert_eq!(names("").len(), 3);
        assert!(names("redis").is_empty());
    }
}
