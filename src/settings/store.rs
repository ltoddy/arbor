use std::path::{Path, PathBuf};
use std::{env, fs, io};

use gpui_kit::{App, AppContext as _, Task, WindowAppearance};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::i18n::Language;

pub const DEFAULT_INTERFACE_SIZE: u8 = 16;
pub const INTERFACE_SIZES: [u8; 10] = [12, 13, 14, 15, 16, 17, 18, 20, 22, 24];
pub const DEFAULT_DIFF_SIZE: u8 = 13;
pub const DIFF_SIZES: [u8; 12] = [10, 11, 12, 13, 14, 15, 16, 17, 18, 20, 22, 24];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn id(self) -> &'static str {
        match self {
            Self::System => "theme-system",
            Self::Light => "theme-light",
            Self::Dark => "theme-dark",
        }
    }

    pub fn native(self) -> Option<WindowAppearance> {
        match self {
            Self::System => None,
            Self::Light => Some(WindowAppearance::Light),
            Self::Dark => Some(WindowAppearance::Dark),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    appearance: Appearance,
    language: Language,
    interface_font: Option<String>,
    interface_font_size: u8,
    diff_font: Option<String>,
    diff_font_size: u8,
    wrap_diff_lines: bool,
    last_repository: Option<PathBuf>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            appearance: Appearance::default(),
            language: Language::default(),
            interface_font: None,
            interface_font_size: DEFAULT_INTERFACE_SIZE,
            diff_font: None,
            diff_font_size: DEFAULT_DIFF_SIZE,
            wrap_diff_lines: false,
            last_repository: None,
        }
    }
}

impl Preferences {
    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn interface_font(&self) -> Option<&str> {
        self.interface_font.as_deref()
    }

    pub fn interface_font_size(&self) -> u8 {
        self.interface_font_size
    }

    pub fn diff_font(&self) -> Option<&str> {
        self.diff_font.as_deref()
    }

    pub fn diff_font_size(&self) -> u8 {
        self.diff_font_size
    }

    pub fn wrap_diff_lines(&self) -> bool {
        self.wrap_diff_lines
    }

    pub fn last_repository(&self) -> Option<&Path> {
        self.last_repository.as_deref()
    }

    pub fn set_appearance(&mut self, appearance: Appearance) {
        self.appearance = appearance;
    }

    pub fn set_language(&mut self, language: Language) {
        self.language = language;
    }

    pub fn set_interface_font(&mut self, family: Option<String>, size: u8) {
        self.interface_font = family;
        self.interface_font_size = size;
    }

    pub fn set_diff_font(&mut self, family: Option<String>, size: u8) {
        self.diff_font = family;
        self.diff_font_size = size;
    }

    pub fn set_wrap_diff_lines(&mut self, wrap_diff_lines: bool) {
        self.wrap_diff_lines = wrap_diff_lines;
    }

    pub fn set_last_repository(&mut self, last_repository: Option<PathBuf>) {
        self.last_repository = last_repository;
    }
}

#[derive(Clone, Debug)]
pub struct Store {
    path: Option<PathBuf>,
}

impl Store {
    pub fn new() -> Self {
        Self { path: settings_path() }
    }

    pub fn load(&self) -> Result<Preferences, StoreError> {
        let Some(path) = &self.path else { return Ok(Preferences::default()) };
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Preferences::default());
            },
            Err(error) => return Err(StoreError::io(path, error)),
        };
        let mut preferences: Preferences =
            serde_json::from_slice(&bytes).map_err(|source| StoreError::invalid(path, source))?;
        if !INTERFACE_SIZES.contains(&preferences.interface_font_size) {
            preferences.interface_font_size = DEFAULT_INTERFACE_SIZE;
        }
        if !DIFF_SIZES.contains(&preferences.diff_font_size) {
            preferences.diff_font_size = DEFAULT_DIFF_SIZE;
        }
        Ok(preferences)
    }

    pub fn save_in_background(
        &self,
        preferences: Preferences,
        cx: &App,
    ) -> Task<Result<Preferences, StoreError>> {
        let store = self.clone();
        cx.background_spawn(async move { store.save(&preferences).map(|()| preferences) })
    }

    fn save(&self, preferences: &Preferences) -> Result<(), StoreError> {
        let path = self.path.as_ref().ok_or_else(StoreError::unavailable)?;
        let directory = path.parent().ok_or_else(StoreError::unavailable)?;
        let bytes = serde_json::to_vec_pretty(preferences)
            .map_err(|source| StoreError::invalid(path, source))?;
        fs::create_dir_all(directory).map_err(|error| StoreError::io(path, error))?;
        fs::write(path, bytes).map_err(|error| StoreError::io(path, error))
    }
}

fn settings_path() -> Option<PathBuf> {
    let home = || env::var_os("HOME").filter(|home| !home.is_empty()).map(PathBuf::from);
    let directory = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support/Arbor")
    } else if cfg!(target_os = "windows") {
        PathBuf::from(env::var_os("APPDATA")?).join("Arbor")
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| home().map(|path| path.join(".config")))?
            .join("arbor")
    };
    Some(directory.join("settings.json"))
}

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("the settings directory could not be determined")]
    Unavailable,
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("invalid settings in {path}: {source}")]
    Invalid { path: PathBuf, source: serde_json::Error },
}

impl StoreError {
    fn unavailable() -> Self {
        Self::Unavailable
    }

    fn io(path: impl AsRef<Path>, source: io::Error) -> Self {
        Self::Io { path: path.as_ref().to_owned(), source }
    }

    fn invalid(path: impl AsRef<Path>, source: serde_json::Error) -> Self {
        Self::Invalid { path: path.as_ref().to_owned(), source }
    }
}
