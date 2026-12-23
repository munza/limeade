//! Icons: the kit's own, and the few more that this app uses.

use std::borrow::Cow;

use gpui_kit::{
    AssetSource, Result, SharedString,
    assets::{Assets, icon_assets},
};

icon_assets!(
    MoreIcons,
    [BrushCleaning, HardDrive, Layers, Mountain, Network, Trash]
);

/// The stacked containers of the logo. Drawn in one color, which is for the caller.
pub const MARK: &str = "limeade/mark.svg";
const MARK_FILE: &[u8] = include_bytes!("../../../docs/design/logo/mark-white.svg");

#[derive(Debug, Clone, Copy, Default)]
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if path == MARK {
            return Ok(Some(Cow::Borrowed(MARK_FILE)));
        }
        match MoreIcons.load(path)? {
            Some(icon) => Ok(Some(icon)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(MoreIcons.list(path)?);
        Ok(paths)
    }
}
