gpui_kit::actions!(
    arbor,
    [
        OpenRepository,
        RefreshChanges,
        RefreshWorkspaceLocale,
        ToggleChangesSidebar,
        ToggleHistoryPanel
    ]
);

impl ToggleChangesSidebar {
    pub fn new() -> Self {
        Self
    }
}

impl ToggleHistoryPanel {
    pub fn new() -> Self {
        Self
    }
}

impl OpenRepository {
    pub fn new() -> Self {
        Self
    }
}

impl RefreshChanges {
    pub fn new() -> Self {
        Self
    }
}
