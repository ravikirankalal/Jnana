//! Jnana: application bootstrap. Feature logic lives in the capability crates;
//! this crate composes them into the window shell.

mod conn_tabs;
mod history;
mod logging;
mod nav;
mod palette;
mod preferences;
mod workspace;

use gpui_kit::component::TitleBar;
use gpui_kit::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};
use jnana_ui::actions::Quit;

fn main() {
    logging::init();
    gpui_kit::application()
        .with_assets(jnana_ui::JnanaAssets)
        .run(|cx: &mut App| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            jnana_connections::init(cx);
            jnana_explorer::init(cx);
            palette::init(cx);
            cx.on_action(|_: &Quit, cx| cx.quit());

            // Window geometry is a physical boundary: the default size matches the
            // design canvas and the minimum keeps the editor, grid and sidebar usable.
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(880.), px(560.))),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                cx.new(|cx| workspace::Workspace::new(window, cx))
            })
            .expect("failed to open the Jnana window");
            cx.activate(true);
        });
}
