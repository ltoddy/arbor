use git2::Delta;
use gpui_kit::component::highlighter::HighlightThemeStyle;
use gpui_kit::component::{ThemeConfig, ThemeMode};
use gpui_kit::{Hsla, SharedString, rgba};

const TRANSPARENT: u32 = 0x0000_0000;
const WHITE: u32 = 0xffff_ffff;
const BRAND: u32 = 0x3871_e1ff;

#[derive(Debug)]
pub struct Palette {
    name: &'static str,
    mode: ThemeMode,
    background: u32,
    foreground: u32,
    border: u32,
    sidebar: u32,
    dialog: u32,
    popover: u32,
    editor_foreground: u32,
    diff_toolbar: u32,
    input_border: u32,
    input_disabled: u32,
    caret: u32,
    button: u32,
    secondary: u32,
    control_hover: u32,
    control_active: u32,
    muted_foreground: u32,
    list_hover: u32,
    item_selected: u32,
    tab_selected: u32,
    tab_selected_border: u32,
    link: u32,
    success: u32,
    danger: u32,
    warning: u32,
    scrollbar_thumb: u32,
    scrollbar_thumb_hover: u32,
    file_added: u32,
    file_modified: u32,
    file_deleted: u32,
    file_untracked: u32,
    file_conflicted: u32,
    commit_graph: [u32; 5],
    error_surface: u32,
    error_border: u32,
}

impl Palette {
    pub const fn for_mode(mode: ThemeMode) -> &'static Self {
        const LIGHT: Palette = Palette::light();
        const DARK: Palette = Palette::dark();
        match mode {
            ThemeMode::Light => &LIGHT,
            ThemeMode::Dark => &DARK,
        }
    }

    const fn light() -> Self {
        Self {
            name: "Arbor Light",
            mode: ThemeMode::Light,
            background: 0xe9ea_eeff,
            foreground: 0x0000_00ff,
            border: 0xe9ea_eeff,
            sidebar: WHITE,
            dialog: 0xf7f8_f9ff,
            popover: WHITE,
            editor_foreground: 0x0808_08ff,
            diff_toolbar: 0xf7f8_f9ff,
            input_border: 0xd1d3_d9ff,
            input_disabled: 0xf7f8_f9ff,
            caret: 0x0000_00ff,
            button: WHITE,
            secondary: 0xf7f8_f9ff,
            control_hover: 0x0000_0012,
            control_active: 0x0000_0020,
            muted_foreground: 0x5f62_69ff,
            list_hover: 0x0000_0008,
            item_selected: 0xd0df_feff,
            tab_selected: 0xe3eb_feff,
            tab_selected_border: 0xa7c5_ffff,
            link: 0x2f5e_b9ff,
            success: 0x3385_55ff,
            danger: 0xc54e_58ff,
            warning: 0xa569_06ff,
            scrollbar_thumb: 0x8080_8059,
            scrollbar_thumb_hover: 0x8080_808c,
            file_added: 0x067d_17ff,
            file_modified: 0x0033_b3ff,
            file_deleted: 0x6c70_7eff,
            file_untracked: 0xb232_47ff,
            file_conflicted: 0xde1b_2eff,
            commit_graph: [0x2463_cbff, 0x007d_73ff, 0x8248_b5ff, 0x9b5e_15ff, 0xb443_71ff],
            error_surface: 0xfff6_f5ff,
            error_border: 0xffc4_c5ff,
        }
    }

    const fn dark() -> Self {
        Self {
            name: "Arbor Dark",
            mode: ThemeMode::Dark,
            background: 0x2628_2cff,
            foreground: 0xd1d3_d9ff,
            border: 0x2628_2cff,
            sidebar: 0x191a_1cff,
            dialog: 0x191a_1cff,
            popover: 0x2628_2cff,
            editor_foreground: 0xbcbe_c4ff,
            diff_toolbar: 0x2123_26ff,
            input_border: 0x4043_4aff,
            input_disabled: 0x191a_1cff,
            caret: 0xced0_d6ff,
            button: TRANSPARENT,
            secondary: 0x2628_2cff,
            control_hover: 0xffff_ff17,
            control_active: 0xffff_ff29,
            muted_foreground: 0x9fa2_a8ff,
            list_hover: 0xffff_ff10,
            item_selected: 0x2a43_71ff,
            tab_selected: 0x2335_58ff,
            tab_selected_border: 0x2e4d_89ff,
            link: 0x71a1_feff,
            success: 0x6db0_83ff,
            danger: 0xf57e_84ff,
            warning: 0xd596_37ff,
            scrollbar_thumb: 0x8080_8059,
            scrollbar_thumb_hover: 0x8080_808c,
            file_added: 0x73bd_79ff,
            file_modified: 0x70ae_ffff,
            file_deleted: 0x6f73_7aff,
            file_untracked: 0xe88f_89ff,
            file_conflicted: 0xde6a_66ff,
            commit_graph: [0x7baaffff, 0x54c3_b0ff, 0xbd96_eaff, 0xdca7_59ff, 0xe68a_b4ff],
            error_surface: 0x5627_2bff,
            error_border: 0x8038_3eff,
        }
    }

    pub fn commit_graph_colors(&self) -> [Hsla; 5] {
        self.commit_graph.map(|color| rgba(color).into())
    }

    pub fn file_status(&self, status: Delta) -> Hsla {
        rgba(match status {
            Delta::Added | Delta::Copied => self.file_added,
            Delta::Modified | Delta::Renamed | Delta::Typechange => self.file_modified,
            Delta::Deleted => self.file_deleted,
            Delta::Untracked => self.file_untracked,
            Delta::Conflicted => self.file_conflicted,
            Delta::Unreadable => self.warning,
            _ => self.muted_foreground,
        })
        .into()
    }

    pub fn dialog(&self) -> Hsla {
        rgba(self.dialog).into()
    }

    pub fn diff_toolbar(&self) -> Hsla {
        rgba(self.diff_toolbar).into()
    }

    pub fn tab_selected_border(&self) -> Hsla {
        rgba(self.tab_selected_border).into()
    }

    pub fn disabled_input(&self) -> Hsla {
        rgba(self.input_disabled).into()
    }

    pub fn popup(&self) -> Hsla {
        rgba(self.popover).into()
    }

    pub fn error_surface(&self) -> Hsla {
        rgba(self.error_surface).into()
    }

    pub fn error_border(&self) -> Hsla {
        rgba(self.error_border).into()
    }

    pub fn config(&self, base: &ThemeConfig) -> ThemeConfig {
        let mut config = ThemeConfig::default();
        config.name = self.name.into();
        config.mode = self.mode;
        config.radius = Some(8);
        config.radius_lg = Some(12);
        config.shadow = Some(false);

        let colors = &mut config.colors;
        colors.background = Some(hex(self.background));
        colors.foreground = Some(hex(self.foreground));
        colors.border = Some(hex(self.border));
        colors.title_bar = colors.background.clone();
        colors.title_bar_border = Some(hex(TRANSPARENT));
        colors.sidebar = Some(hex(self.sidebar));
        colors.sidebar_foreground = colors.foreground.clone();
        colors.group_box = Some(hex(self.dialog));
        colors.popover = Some(hex(self.popover));
        colors.popover_foreground = colors.foreground.clone();
        colors.input = Some(hex(self.input_border));
        colors.ring = Some(hex(BRAND));
        colors.drag_border = colors.ring.clone();
        colors.caret = Some(hex(self.caret));
        colors.selection = Some(hex(self.item_selected));
        colors.primary = Some(hex(BRAND));
        colors.primary_foreground = Some(hex(WHITE));
        colors.primary_hover = Some(hex(0x2f5e_b9ff));
        colors.primary_active = Some(hex(0x2e4d_89ff));
        colors.button = Some(hex(self.button));
        colors.button_foreground = colors.foreground.clone();
        colors.button_hover = Some(hex(self.control_hover));
        colors.button_active = Some(hex(self.control_active));
        colors.secondary = Some(hex(self.secondary));
        colors.secondary_foreground = colors.foreground.clone();
        colors.secondary_hover = colors.button_hover.clone();
        colors.secondary_active = colors.button_active.clone();
        colors.accent = Some(hex(self.item_selected));
        colors.accent_foreground = colors.foreground.clone();
        colors.muted = colors.secondary.clone();
        colors.muted_foreground = Some(hex(self.muted_foreground));
        colors.list = colors.title_bar_border.clone();
        colors.list_active = Some(hex(self.item_selected));
        colors.list_active_border = colors.list_active.clone();
        colors.list_hover = Some(hex(self.list_hover));
        colors.list_highlight_foreground = Some(hex(self.link));
        colors.tab_bar = colors.title_bar_border.clone();
        colors.tab = colors.title_bar_border.clone();
        colors.tab_active = Some(hex(self.tab_selected));
        colors.tab_active_foreground = colors.foreground.clone();
        colors.tab_foreground = colors.foreground.clone();
        colors.info = Some(hex(self.link));
        colors.link = colors.info.clone();
        colors.success = Some(hex(self.success));
        colors.danger = Some(hex(self.danger));
        colors.warning = Some(hex(self.warning));
        colors.scrollbar = Some(hex(TRANSPARENT));
        colors.scrollbar_thumb = Some(hex(self.scrollbar_thumb));
        colors.scrollbar_thumb_hover = Some(hex(self.scrollbar_thumb_hover));

        let mut highlight = HighlightThemeStyle::default();
        highlight.editor_background = Some(rgba(self.sidebar).into());
        highlight.editor_foreground = Some(rgba(self.editor_foreground).into());
        if let Some(base) = &base.highlight {
            highlight.syntax = base.syntax.clone();
        }
        config.highlight = Some(highlight);
        config
    }
}

fn hex(rgba: u32) -> SharedString {
    format!("#{rgba:08x}").into()
}

#[cfg(test)]
mod tests;
