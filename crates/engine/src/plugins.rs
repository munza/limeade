//! Docker's own config, which says where else its plugins are. It may hold logins, so its text
//! never goes into an error or a log.

use std::{fs, io, path::Path};

use serde::Serialize;
use serde_json::{Map, Value};

use crate::{EngineError, ErrorCode, files};

const KEY: &str = "cliPluginsExtraDirs";

/// Adds a folder to the list, and leaves everything else as it is.
pub(crate) fn add_folder(config: &Path, folder: &str) -> Result<(), EngineError> {
    let refused = |cause: &str| {
        let line = format!("\"{KEY}\": [\"{folder}\"]");
        EngineError::new(
            ErrorCode::InstallFailed,
            "Docker does not know where Homebrew puts its plugins",
        )
        .cause(format!("{} {cause}", config.display()))
        .fix(format!("Add this to it yourself: {line}"))
    };
    let text = match fs::symlink_metadata(config) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(refused("is a link, so another tool looks after it"));
        }
        Ok(_) => Some(
            fs::read_to_string(config)
                .map_err(|error| refused(&format!("could not be read: {error}")))?,
        ),
        Err(error) if error.kind() == io::ErrorKind::NotFound => None,
        Err(error) => return Err(refused(&format!("could not be read: {error}"))),
    };
    let mut keys = match text.as_deref().map(str::trim) {
        None | Some("") => Map::new(),
        // The parser's own message can quote the file, so it is left out.
        Some(text) => serde_json::from_str::<Map<String, Value>>(text)
            .map_err(|_quotes_it| refused("is not valid JSON"))?,
    };
    let folders = keys.entry(KEY).or_insert_with(|| Value::Array(vec![]));
    let Value::Array(folders) = folders else {
        return Err(refused("has something else than a list there"));
    };
    if folders.iter().any(|known| known == folder) {
        return Ok(());
    }
    folders.push(folder.into());
    let write = || -> io::Result<()> {
        if text.is_some() {
            files::back_up(config)?;
        }
        files::replace(config, &as_docker_writes(&keys)?)
    };
    write().map_err(|error| refused(&format!("could not be written: {error}")))
}

fn as_docker_writes(keys: &Map<String, Value>) -> io::Result<String> {
    let mut text = Vec::new();
    let format = serde_json::ser::PrettyFormatter::with_indent(b"\t");
    keys.serialize(&mut serde_json::Serializer::with_formatter(
        &mut text, format,
    ))?;
    String::from_utf8(text).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::{PermissionsExt, symlink};

    use super::*;

    const FOLDER: &str = "/brew/lib/docker/cli-plugins";

    #[test]
    fn makes_a_missing_or_empty_file() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("docker/config.json");
        let expected = format!("{{\n\t\"{KEY}\": [\n\t\t\"{FOLDER}\"\n\t]\n}}");
        add_folder(&config, FOLDER).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), expected);
        assert_eq!(
            config.metadata().unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::write(&config, "\n").unwrap();
        add_folder(&config, FOLDER).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), expected);
    }

    #[test]
    fn keeps_everything_else_and_a_backup() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.json");
        let old =
            r#"{"z":1,"auths":{"b":{"auth":"s3cret"},"a":{}},"cliPluginsExtraDirs":["/mine"]}"#;
        fs::write(&config, old).unwrap();
        fs::set_permissions(&config, fs::Permissions::from_mode(0o640)).unwrap();
        add_folder(&config, FOLDER).unwrap();
        let text = fs::read_to_string(&config).unwrap();
        let flat: String = text.split_whitespace().collect();
        let list = format!(r#"["/mine","{FOLDER}"]"#);
        assert_eq!(flat, old.replace(r#"["/mine"]"#, &list), "also the order");
        assert_eq!(
            config.metadata().unwrap().permissions().mode() & 0o777,
            0o640
        );
        let backup = folder.path().join("config.json.backup-1");
        assert_eq!(fs::read_to_string(backup).unwrap(), old);

        // It is there already, so nothing changes.
        add_folder(&config, FOLDER).unwrap();
        assert_eq!(fs::read_to_string(&config).unwrap(), text);
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }

    #[test]
    fn does_not_touch_what_it_does_not_understand() {
        let folder = tempfile::tempdir().unwrap();
        let config = folder.path().join("config.json");
        for text in [
            r#"{"auth":"s3cret","#,
            r#"["s3cret"]"#,
            r#"{"cliPluginsExtraDirs":"s3cret"}"#,
        ] {
            fs::write(&config, text).unwrap();
            let error = add_folder(&config, FOLDER).unwrap_err();
            assert!(error.fix.as_ref().unwrap().contains(FOLDER));
            assert!(!format!("{error:?}").contains("s3cret"), "{error:?}");
            assert_eq!(fs::read_to_string(&config).unwrap(), text);
        }
        let link = folder.path().join("link.json");
        fs::write(&config, "{}").unwrap();
        symlink(&config, &link).unwrap();
        assert!(add_folder(&link, FOLDER).is_err());
        assert_eq!(fs::read_to_string(&config).unwrap(), "{}");
        assert_eq!(fs::read_dir(folder.path()).unwrap().count(), 2);
    }
}
