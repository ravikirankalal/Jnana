//! The boards as PNGs, for approval: each board in its frame, dark then
//! light, at 2x like a Retina display, drawn by the real offscreen Metal
//! renderer with the real text system and Jnana's embedded fonts (as
//! crates/shots draws the app). One file per board per theme:
//! `target/shots/mock-<board>-<theme>.png`, each checked to have rendered
//! and not be blank.
//!
//! Renders only what is asked for (the user, 22 Dec 2026: "they should be
//! generated only when needed"): name boards (prefix match),
//! `cargo test -p jnana-mocks --test boards -- terminal-zero-row`, or
//! `-- all` for every board. With no name (as in `cargo test --workspace`)
//! it renders nothing and says so; that every board draws without a panic
//! is checked headlessly, with no PNG, by the crate's own unit test
//! (`every_board_draws_in_both_themes` in `src/lib.rs`). Through the build
//! service: `touch .build/queue/shots-<board>` (or `shots-all`).
//!
//! A harness of its own: GPUI's macOS platform must be created on the main
//! thread. macOS only, with a working GPU renderer; elsewhere it prints why
//! it skipped and exits 0.

fn main() {
    #[cfg(target_os = "macos")]
    std::process::exit(boards::run());
    #[cfg(not(target_os = "macos"))]
    println!("boards: skipped: the boards render on macOS only (Metal renderer, the app's fonts)");
}

#[cfg(target_os = "macos")]
mod boards {
    use std::panic::AssertUnwindSafe;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui_kit::component::{ActiveTheme as _, Theme, ThemeMode};
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyWindowHandle, AppContext as _, Bounds, Context, HeadlessAppContext, IntoElement, ParentElement as _, Render, Styled as _, Window,
        WindowBounds, WindowOptions, div, px, size,
    };
    use jnana_mocks::palettes::{PALETTE_BOARD, PALETTES, show_palette};
    use jnana_mocks::{Board, boards, frame};

    /// GPUI's test window draws at 2x.
    const SCALE: f32 = 2.;

    pub fn run() -> i32 {
        let mut args = std::env::args().skip(1);
        let mut only = Vec::new();
        while let Some(a) = args.next() {
            if a == "--skip" {
                args.next();
            } else if !a.starts_with('-') {
                only.push(a);
            }
        }
        // Nothing named: nothing rendered (a workspace test run).
        if only.is_empty() {
            println!("boards: nothing rendered: name the boards to render (prefix match), or `all`: cargo test -p jnana-mocks --test boards -- <board>…");
            return 0;
        }
        let every = only.iter().any(|o| o == "all");
        let unknown: Vec<&String> = only.iter().filter(|o| o.as_str() != "all" && !boards().iter().any(|b| b.id.starts_with(o.as_str()))).collect();
        if !unknown.is_empty() {
            let ids: Vec<&str> = boards().iter().map(|b| b.id).collect();
            println!("boards: no board starts with {unknown:?}; the boards are: {}", ids.join(", "));
            return 1;
        }
        match gpui_kit::platform::current_headless_renderer() {
            Ok(Some(_)) => {}
            Ok(None) => {
                println!("boards: skipped: GPUI has no headless renderer on this machine");
                return 0;
            }
            Err(e) => {
                println!("boards: skipped: the headless renderer is unavailable ({e:#})");
                return 0;
            }
        }
        // Never the user's settings: a fresh folder for the run.
        let dir = std::env::temp_dir().join(format!("jnana-mocks-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).expect("create the settings folder");
        // SAFETY: boards render one after another on this thread.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
        }
        let out = out_dir();
        std::fs::create_dir_all(&out).expect("create target/shots");
        let mut failures = Vec::new();
        let mut written = 0;
        for board in boards() {
            if !every && !only.iter().any(|o| board.id.starts_with(o.as_str())) {
                continue;
            }
            // Dark first: the user reviews dark first.
            // The palette board is also drawn in each candidate light palette.
            let candidates = if board.id == PALETTE_BOARD { PALETTES.len() } else { 1 };
            let light = (0..candidates).map(|palette| (ThemeMode::Light, palette));
            for (theme, palette) in std::iter::once((ThemeMode::Dark, 0)).chain(light) {
                let label = format!("{} ({}, {})", board.id, theme_name(theme), PALETTES[palette].name);
                let started = Instant::now();
                match std::panic::catch_unwind(AssertUnwindSafe(|| render(board, theme, palette, &out))) {
                    Ok(file) => {
                        written += 1;
                        println!("ok    {label:<32} {:>5} ms  {file}", started.elapsed().as_millis());
                    }
                    Err(e) => {
                        let why = e.downcast_ref::<String>().cloned().or_else(|| e.downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_else(|| "panic".into());
                        println!("FAIL  {label:<32} {why}");
                        failures.push(label);
                    }
                }
            }
        }
        println!("\n{written} PNGs in {}", out.display());
        if failures.is_empty() {
            println!("boards: all rendered");
            0
        } else {
            println!("boards: {} failed: {}", failures.len(), failures.join(", "));
            1
        }
    }

    fn theme_name(theme: ThemeMode) -> &'static str {
        match theme {
            ThemeMode::Dark => "dark",
            _ => "light",
        }
    }

    /// `<workspace>/target/shots`, as crates/shots writes.
    fn out_dir() -> PathBuf {
        if let Some(dir) = std::env::var_os("JNANA_SHOTS_DIR") {
            return PathBuf::from(dir);
        }
        let target = std::env::var_os("CARGO_TARGET_DIR").map(PathBuf::from).unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target"));
        target.join("shots")
    }

    /// The board in its frame, the window's background behind it.
    struct Host(&'static Board);

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().bg(cx.theme().background).child(frame(self.0, window, cx))
        }
    }

    /// Draws `board` in `theme` and writes its PNG. The file's name.
    fn render(board: &'static Board, theme: ThemeMode, palette: usize, out: &Path) -> String {
        let mut cx = HeadlessAppContext::with_platform(
            gpui_kit::platform::current_platform(true).text_system(),
            Arc::new(jnana_ui::JnanaAssets),
            gpui_kit::platform::current_headless_renderer,
        );
        cx.allow_parking();
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            cx.set_reduce_motion(true);
            Theme::change(theme, None, cx);
            if palette != 0 {
                show_palette(palette, cx);
            }
        });
        let (w, h) = board.size;
        // The kit's open_window gives the window and its root view; the view
        // stays alive (`_host`) while the frames are drawn.
        let (window, _host) = cx
            .update(|cx| {
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(w), px(h))))), ..Default::default() };
                gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host(board)))
            })
            .expect("open the window");
        let window: AnyWindowHandle = window.into();
        // A few frames over real time: some components place things from the
        // previous frame's layout.
        for _ in 0..4 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("the window is open");
            cx.run_until_parked();
            std::thread::sleep(Duration::from_millis(20));
            cx.advance_clock(Duration::from_millis(16));
        }
        let image = cx.capture_screenshot(window).expect("the offscreen renderer drew the frame");
        assert_eq!(image.dimensions(), ((w * SCALE) as u32, (h * SCALE) as u32), "{}: captured at the frame's size and scale", board.id);
        assert_not_blank(board.id, &image);
        let suffix = ["", "-a", "-b"][palette];
        let file = format!("mock-{}-{}{suffix}.png", board.id, theme_name(theme));
        image.save(out.join(&file)).unwrap_or_else(|e| panic!("write {file}: {e}"));
        file
    }

    /// Fails when the image is one flat colour or close to it. A board is
    /// small and mostly background, so the bar is lower than a whole
    /// window's: some colours beyond the background, some pixels off it.
    fn assert_not_blank(name: &str, image: &image::RgbaImage) {
        let first = *image.get_pixel(0, 0);
        let mut colours = std::collections::HashSet::new();
        let (mut differing, mut samples) = (0u64, 0u64);
        for (_, _, p) in image.enumerate_pixels() {
            samples += 1;
            if *p != first {
                differing += 1;
            }
            if colours.len() < 4096 {
                colours.insert(p.0);
            }
        }
        assert!(colours.len() >= 16, "{name}: only {} colours: blank or nearly blank", colours.len());
        assert!(differing * 100 > samples, "{name}: more than 99% of the frame is one colour");
    }
}
