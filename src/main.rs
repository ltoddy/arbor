use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::label::Label;
use gpui_kit::{
    App, AppContext as _, Context, IntoElement, ParentElement as _, QuitMode, Render, Styled as _,
    TaskExt as _, TitlebarOptions, Window, WindowBounds, WindowOptions, div, px, size,
};

#[cfg(target_os = "macos")]
gpui_kit::actions!(arbor, [Quit]);

#[cfg(target_os = "macos")]
impl Quit {
    fn new() -> Self {
        Self
    }
}

struct HelloWorld;

impl Render for HelloWorld {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .bg(cx.theme().background)
            .child(Label::new("Hello, world!").text_2xl().text_center())
    }
}

fn new_window_options(cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(480.), px(320.)), cx)),
        window_min_size: Some(size(px(240.), px(160.))),
        titlebar: Some(TitlebarOptions { title: Some("Arbor".into()), ..Default::default() }),
        ..Default::default()
    }
}

#[cfg(target_os = "macos")]
fn setup_app_menu(cx: &mut App) {
    use gpui_kit::{KeyBinding, Menu, MenuItem};

    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.bind_keys([KeyBinding::new("cmd-q", Quit::new(), None)]);
    cx.set_menus([Menu::new("Arbor").items([MenuItem::action("Quit Arbor", Quit::new())])]);
}

fn main() {
    gpui_kit::application().with_quit_mode(QuitMode::LastWindowClosed).run(|cx| {
        gpui_kit::init(cx);
        #[cfg(target_os = "macos")]
        setup_app_menu(cx);
        gpui_kit::open_window(new_window_options(cx), cx, |_, cx| cx.new(|_| HelloWorld))
            .detach_and_log_err(cx);
    });
}
