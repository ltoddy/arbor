use std::borrow::Cow;

use gpui_kit::assets::{Assets, icon_assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    FileIcons,
    [FileCode, FileCog, FileImage, FileMusic, FileSpreadsheet, FileTerminal, FileVideoCamera,]
);

pub struct AppAssets {
    file_icons: FileIcons,
    defaults: Assets,
}

impl AppAssets {
    pub fn new() -> Self {
        Self { file_icons: FileIcons, defaults: Assets }
    }
}

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(icon) = self.file_icons.load(path)? {
            return Ok(Some(icon));
        }
        self.defaults.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut assets = self.defaults.list(path)?;
        assets.extend(self.file_icons.list(path)?);
        assets.sort_unstable();
        assets.dedup();
        Ok(assets)
    }
}
