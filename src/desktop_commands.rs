use gpui_kit::component::kbd::Kbd;
use gpui_kit::{Action, App, KeyBinding, Window};
#[cfg(target_os = "macos")]
use gpui_kit::{Menu, MenuItem};

use crate::i18n;
use crate::settings::OpenSettings;
use crate::workspace::{OpenRepository, RefreshChanges, ToggleChangesSidebar, ToggleHistoryPanel};

#[cfg(target_os = "macos")]
gpui_kit::actions!(arbor, [Quit]);

#[cfg(target_os = "macos")]
impl Quit {
    fn new() -> Self {
        Self
    }
}

struct Command<A> {
    action: fn() -> A,
    label: fn() -> &'static str,
    key: &'static str,
}

impl<A: Action> Command<A> {
    const fn new(action: fn() -> A, label: fn() -> &'static str, key: &'static str) -> Self {
        Self { action, label, key }
    }

    #[cfg(target_os = "macos")]
    fn menu_item(&self) -> MenuItem {
        MenuItem::action((self.label)(), (self.action)())
    }

    fn binding(&self) -> KeyBinding {
        KeyBinding::new(self.key, (self.action)(), None)
    }

    fn shortcut(&self, window: &Window) -> Option<(&'static str, Kbd)> {
        Kbd::global_binding_for_action(&(self.action)(), window).map(|key| ((self.label)(), key))
    }
}

const fn platform_key(macos: &'static str, other: &'static str) -> &'static str {
    if cfg!(target_os = "macos") { macos } else { other }
}

const OPEN: Command<OpenRepository> =
    Command::new(OpenRepository::new, i18n::open_repository_menu, platform_key("cmd-o", "ctrl-o"));
const REFRESH: Command<RefreshChanges> =
    Command::new(RefreshChanges::new, i18n::refresh_changes_menu, platform_key("cmd-r", "ctrl-r"));
const SETTINGS: Command<OpenSettings> =
    Command::new(OpenSettings::new, i18n::menu_settings, platform_key("cmd-,", "ctrl-,"));
const SIDEBAR: Command<ToggleChangesSidebar> = Command::new(
    ToggleChangesSidebar::new,
    i18n::toggle_changes_sidebar,
    platform_key("cmd-shift-b", "ctrl-shift-b"),
);
const HISTORY: Command<ToggleHistoryPanel> = Command::new(
    ToggleHistoryPanel::new,
    i18n::toggle_history_panel,
    platform_key("cmd-shift-h", "ctrl-shift-h"),
);
#[cfg(target_os = "macos")]
const QUIT: Command<Quit> = Command::new(Quit::new, i18n::quit_arbor, "cmd-q");

pub fn register(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([
        OPEN.binding(),
        REFRESH.binding(),
        SETTINGS.binding(),
        SIDEBAR.binding(),
        HISTORY.binding(),
        #[cfg(target_os = "macos")]
        QUIT.binding(),
    ]);
}

#[cfg(target_os = "macos")]
pub fn rebuild_menus(cx: &App) {
    cx.set_menus([
        Menu::new("Arbor").items([SETTINGS.menu_item(), MenuItem::separator(), QUIT.menu_item()]),
        Menu::new(i18n::menu_file()).items([OPEN.menu_item(), REFRESH.menu_item()]),
        Menu::new(i18n::menu_view()).items([SIDEBAR.menu_item(), HISTORY.menu_item()]),
    ]);
}

#[cfg(not(target_os = "macos"))]
pub fn rebuild_menus(_: &App) {}

pub fn shortcuts(window: &Window) -> impl Iterator<Item = (&'static str, Kbd)> {
    [
        OPEN.shortcut(window),
        REFRESH.shortcut(window),
        SETTINGS.shortcut(window),
        SIDEBAR.shortcut(window),
        HISTORY.shortcut(window),
        #[cfg(target_os = "macos")]
        QUIT.shortcut(window),
    ]
    .into_iter()
    .flatten()
}
