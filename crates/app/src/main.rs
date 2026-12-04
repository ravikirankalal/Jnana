//! Jnana: application bootstrap. The shell lives in the `jnana` library
//! (`lib.rs`); feature logic lives in the capability crates.

mod logging;

use gpui_kit::component::TitleBar;
use gpui_kit::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

fn main() {
    // The splash shows only when opening takes long, counted from here.
    let launched = std::time::Instant::now();
    logging::init();
    gpui_kit::application()
        .with_assets(jnana_ui::JnanaAssets)
        .run(move |cx: &mut App| {
            gpui_kit::init(cx);
            jnana::init(cx);

            // Window geometry is a physical boundary: the default size matches the
            // design canvas and the minimum keeps the editor, grid and sidebar usable.
            let bounds = Bounds::centered(None, size(px(1440.), px(900.)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(880.), px(560.))),
                ..TitleBar::window_options()
            };
            gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| jnana::Startup::new(launched, window, cx)))
                .expect("failed to open the Jnana window");
            cx.activate(true);
        });
}
