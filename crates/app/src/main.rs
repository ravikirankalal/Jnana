//! Jnana: application bootstrap. The shell lives in the `jnana` library
//! (`lib.rs`); feature logic lives in the capability crates.

mod logging;

use gpui_kit::component::TitleBar;
use gpui_kit::{App, AppContext as _, Bounds, WindowBounds, WindowOptions, px, size};

fn main() {
    // `jnana --version` / `-V`: prints and exits before anything starts
    // (QA: it opened a window on the user's store).
    if std::env::args().skip(1).any(|a| a == "--version" || a == "-V") {
        println!("Jnana {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    // The splash shows only when opening takes long, counted from here.
    let launched = std::time::Instant::now();
    logging::init();
    // `jnana --mcp`: the MCP server an AI agent starts (docs/AGENTS.md); it
    // talks to the running Jnana and opens no window.
    #[cfg(unix)]
    if std::env::args().skip(1).any(|a| a == "--mcp") {
        std::process::exit(jnana::agents::bridge::run());
    }
    // Debug builds: `jnana --automation-mcp` is the test driver's bridge
    // (docs/AUTOMATION.md).
    #[cfg(all(debug_assertions, unix))]
    if std::env::args().skip(1).any(|a| a == "--automation-mcp") {
        std::process::exit(jnana::automation::bridge::run());
    }
    // Crash reports: hooked before the app starts, so a startup panic is kept.
    jnana::reporting::capture();
    // Before AppKit starts: it reads these while it builds the menu bar.
    jnana::menus::keep_menu_as_written();
    // One window: closing it quits (after saving), and the Dock icon brings it
    // forward.
    let application = gpui_kit::application().with_assets(jnana_ui::JnanaAssets).with_quit_mode(gpui_kit::QuitMode::LastWindowClosed);
    application.on_reopen(jnana::reopen);
    // Before AppKit's delegate is set: a log out, or the Dock's Quit, is put
    // to the user when quitting would lose something.
    jnana::quit_events::install();
    application.run(move |cx: &mut App| {
            gpui_kit::init(cx);
            jnana::init(cx);
            // Before the window: the first launch's question needs it.
            jnana::reporting::start(cx);

            // Window geometry is a physical boundary: the window opens filling the
            // screen beside the menu bar and the Dock or taskbar (not full
            // screen), and the minimum keeps the editor, grid and sidebar usable.
            // macOS opens it at that size: `Maximized` would open it small and
            // then grow it in view.
            let bounds = match cx.primary_display() {
                Some(display) if cfg!(target_os = "macos") => WindowBounds::Windowed(display.visible_bounds()),
                _ => WindowBounds::Maximized(Bounds::centered(None, size(px(1440.), px(900.)), cx)),
            };
            let options = WindowOptions {
                window_bounds: Some(bounds),
                window_min_size: Some(size(px(880.), px(560.))),
                ..TitleBar::window_options()
            };
            let opened = gpui_kit::open_window(options, cx, move |window, cx| cx.new(|cx| jnana::Startup::new(launched, window, cx)));
            let (_window, _startup) = match opened {
                Ok(opened) => opened,
                Err(e) => {
                    say_the_window_would_not_open(&format!("{e:#}"));
                    jnana::quit_now(cx);
                    return;
                }
            };
            jnana::quit_events::attach(_window.into(), cx);
            // Agents over MCP: listens while Preferences › Agents allows it.
            #[cfg(unix)]
            jnana::agents::start(_window, _startup.clone(), cx);
            // Debug builds with JNANA_AUTOMATION=1: the automation socket.
            #[cfg(all(debug_assertions, unix))]
            jnana::automation::start(_window, _startup, cx);
            // Checks for a newer release now and daily, where this copy can.
            jnana::update::start(cx);
            cx.activate(true);
    });
}

/// There is no window to say it in: macOS shows an alert; elsewhere, and if
/// that fails, it goes to stderr. Logged either way.
fn say_the_window_would_not_open(why: &str) {
    const TITLE: &str = "Jnana couldn’t open its window";
    log::error!("{TITLE}: {why}");
    // The words go as arguments, never as part of the script.
    #[cfg(target_os = "macos")]
    if std::process::Command::new("/usr/bin/osascript")
        .args(["-e", "on run argv", "-e", "display alert (item 1 of argv) message (item 2 of argv) as critical", "-e", "end run"])
        .args([TITLE, why])
        .status()
        .is_ok_and(|s| s.success())
    {
        return;
    }
    eprintln!("{TITLE}: {why}");
}
