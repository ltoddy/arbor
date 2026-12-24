mod actions;
mod commit_panel;
mod diff;
mod file_list;
mod file_row;
mod history;
mod labels;
mod path;
#[cfg(test)]
mod tests;
mod view;

pub use self::actions::{OpenRepository, RefreshChanges, ToggleChangesSidebar, ToggleHistoryPanel};
pub use self::view::ChangesView;
