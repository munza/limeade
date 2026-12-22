//! The terminal programs that a shell can be opened in.

use std::path::{Path, PathBuf};

const KNOWN: [&str; 6] = [
    "Terminal",
    "iTerm",
    "Ghostty",
    "Alacritty",
    "kitty",
    "WezTerm",
];

pub(crate) fn installed(home: &Path) -> Vec<String> {
    let folders = [
        "/Applications",
        "/Applications/Utilities",
        "/Applications/Nix Apps",
        "/System/Applications/Utilities",
    ];
    let own = ["Applications", "Applications/Home Manager Apps"].map(|folder| home.join(folder));
    let folders: Vec<PathBuf> = folders.map(PathBuf::from).into_iter().chain(own).collect();
    find(&folders)
}

fn find(folders: &[PathBuf]) -> Vec<String> {
    let is_there = |name: &&str| {
        let app = format!("{name}.app");
        folders.iter().any(|folder| folder.join(&app).is_dir())
    };
    let found = KNOWN.iter().copied().filter(is_there);
    found.map(str::to_owned).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_apps_in_any_of_the_folders() {
        let folder = tempfile::tempdir().unwrap();
        let folders = ["one", "two"].map(|name| folder.path().join(name));
        std::fs::create_dir_all(folders[1].join("Ghostty.app")).unwrap();
        std::fs::create_dir_all(folders[0].join("Terminal.app")).unwrap();
        std::fs::create_dir_all(folders[0].join("Other.app")).unwrap();
        assert_eq!(find(&folders), ["Terminal", "Ghostty"]);
        assert!(find(&[]).is_empty());
    }
}
