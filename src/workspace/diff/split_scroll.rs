use gpui_kit::Pixels;
use gpui_kit::component::input::{DisplayMap, EditorState};

fn pixels(value: Pixels) -> f64 {
    f64::from(f32::from(value))
}

pub fn source_at(map: &DisplayMap, display: f64, count: usize) -> f64 {
    let row = display.floor() as usize;
    if row >= map.display_row_count() {
        return count as f64;
    }
    let first = map.display_row_to_buffer_line(row).min(count);
    let next = next_source(map, row, count);
    first as f64 + display.fract() * (next - first) as f64
}

fn next_source(map: &DisplayMap, display: usize, count: usize) -> usize {
    if display + 1 < map.display_row_count() {
        map.display_row_to_buffer_line(display + 1).min(count)
    } else {
        count
    }
}

pub fn display_at(map: &DisplayMap, source: f64, count: usize) -> f64 {
    let source = source.clamp(0., count as f64);
    let row = source.floor() as usize;
    if row >= map.buffer_line_count() {
        return map.display_row_count() as f64;
    }
    let display = map.buffer_line_to_display_row(row);
    let first = map.display_row_to_buffer_line(display);
    let span = next_source(map, display, count).saturating_sub(first).max(1);
    display as f64 + (source - first as f64) / span as f64
}

#[derive(Clone, Copy, PartialEq)]
pub struct Viewport {
    projection: usize,
    line_height: f64,
    height: f64,
    content_height: f64,
}

impl Viewport {
    pub fn new(editor: &EditorState) -> Option<Self> {
        let line_height = pixels(editor.line_height()?);
        let height = pixels(editor.input_bounds().size.height);
        (line_height > 0. && height > 0. && editor.display_map().display_row_count() > 0).then(
            || Self {
                projection: editor.display_map().version(),
                line_height,
                height,
                content_height: editor.content_height_f64(),
            },
        )
    }

    pub fn line_height(&self) -> f64 {
        self.line_height
    }

    pub fn centered_offset(&self, row: f64) -> f64 {
        self.height / 2. - row * self.line_height
    }
}

pub fn clamp_y(state: &EditorState, y: f64) -> f64 {
    let limit = (pixels(state.input_bounds().size.height) - state.content_height_f64()).min(0.);
    y.clamp(limit, 0.)
}
