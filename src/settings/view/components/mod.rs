mod appearance;
mod behavior;
mod field;
mod footer;
mod language;
mod typography;

pub use self::appearance::appearance_section;
pub use self::behavior::{error_message, wrap_switch};
pub use self::footer::footer;
pub use self::language::language_section;
pub use self::typography::{
    FontChoice, FontSelect, FontSize, diff_grid, font_index, interface_grid,
};
