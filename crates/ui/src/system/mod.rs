//! Jnana's design system in code (canvas "Jnana: shared components",
//! approved 11 Dec 2026): one Rust component per canvas component, with the
//! same name and props.
//!
//! The rules every component here keeps:
//! - its look comes only from `cx.theme()` and [`Tone`]; it owns all of it;
//! - its public API takes meaning and content (tone, label, value, icon,
//!   actions, handlers), never a colour, size, padding or style;
//! - it does not implement `Styled`, so a call site cannot restyle it
//!   (checked by `tests/no_style_overrides.rs`);
//! - it has a headless test.
//!
//! Change a component here and every screen that uses it changes with it.
//!
//! Text is drawn with the kit's `Label`, so every word is in the
//! accessibility tree (and in UI tests' queries).
//!
//! Where a component lives, by what it is for (one concern per folder):
//! - `agent/`: what an agent did and is doing (Agent panel, log, runs, strip).
//! - `rows/`: rows and lists that hold content (facts, settings, a form's
//!   labelled field, headings, menu rows, a result grid's column header,
//!   empty states).
//! - `chrome/`: controls and frames around content (icon and link buttons,
//!   bars, docked panels, popovers, the folder picker).
//! - `marks/`: small marks that carry a meaning (a state, a dot, a count,
//!   a progress bar).
//! - `tone.rs`: the one list of meanings a component may colour by.
//! - this file: the shared helpers (`OnClick`, `words`, the test `harness`)
//!   and the re-exports. No component is written here.
//!
//! Rules for adding a component (the user's standing instruction, 19 Dec
//! 2026; the library grows only as a phase touches it, never by extracting
//! finished work):
//! 1. A board in `crates/mocks` needs it, or an existing component needs a
//!    change for one: the library changes first, then the board, then the
//!    screen. Never a component for a screen that has no approved board.
//! 2. Put it in the folder whose concern it has; if none fits, ask before
//!    creating a fifth. One component (with its small parts) per file, named
//!    for the component in snake case.
//! 3. Start the file with a `//!` header: what the component is, where it is
//!    used (board or phase), and a `Not here:` line for what belongs
//!    elsewhere.
//! 4. Keep the rules above: look only from `cx.theme()` and [`Tone`]; the API
//!    takes meaning and content, never a colour, size, padding or style; no
//!    `Styled`; text through [`words`].
//! 5. Add a headless test in the file (through its public builders and the
//!    drawn tree, never a private function), and an entry with its allowed
//!    builders in `tests/no_style_overrides.rs`.
//! 6. Re-export every public name from its folder's `mod.rs`, and use siblings
//!    through `crate::system::{...}`, never `super::` (a component's folder
//!    can change; the paths don't).
//! 7. Extend an existing component before adding a near-duplicate: if two
//!    would differ only by a flag or a tone, they are one component.

mod agent;
mod chrome;
mod marks;
mod rows;
mod tone;

use std::rc::Rc;

use gpui_kit::{App, ClickEvent, SharedString, Window};

// Every component is re-exported here: a call site names `crate::system::X`
// (or `jnana_ui::system::X`), never the group it lives in.
pub use agent::*;
pub use chrome::*;
pub(crate) use chrome::bar_high;
pub use marks::*;
pub use rows::*;
pub use tone::Tone;

/// A click handler as the components keep it.
pub(crate) type OnClick = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Words, as every component draws them: the kit's Label (accessible,
/// and queryable in tests).
///
/// The label's id is the caller's line (`track_caller`): without it every
/// `words` shares this one line's id, and two under one parent are one node in
/// the accessibility tree, which gpui refuses with a panic. Words drawn twice
/// from one line under one parent (a loop, a helper called twice) still need
/// `.id(...)` of their own.
#[track_caller]
pub(crate) fn words(text: impl Into<SharedString>) -> gpui_kit::component::label::Label {
    gpui_kit::component::label::Label::new(text)
}

/// Words a screen reader says by itself when they first appear and each time
/// they change, wherever its focus is; nothing is seen. For news of a control
/// whose focus is elsewhere (the lit entry of a list under a field, a
/// statement that failed). Its parent is a positioned element; the words are
/// its value.
pub(crate) fn said_aloud(id: impl Into<SharedString>, words: impl Into<SharedString>) -> gpui_kit::AnyElement {
    use gpui_kit::accesskit::Live;
    use gpui_kit::{InteractiveElement as _, IntoElement as _, Role, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, div, px};
    div()
        .id(id.into())
        .test_support()
        .role(Role::Status)
        .aria_value(words)
        .a11y_synthetic_children(|node| node.parent_node().set_live(Live::Polite))
        .absolute()
        .top_0()
        .left_0()
        .size(px(1.))
        .into_any_element()
}

/// A headless window to mount components in, for their tests.
#[cfg(test)]
pub(crate) mod harness {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{
        AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, IntoElement, ParentElement as _, Render, Styled as _, TestAppContext, Window,
        WindowBounds, WindowOptions, div, px, size,
    };

    struct Host(Box<dyn Fn(&mut Window, &mut App) -> AnyElement>);

    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child((self.0)(window, cx))
        }
    }

    struct Ready;
    impl gpui_kit::Global for Ready {}

    /// Initialises the kit and Jnana once per test app.
    pub(crate) fn setup(cx: &mut TestAppContext) {
        cx.update(|cx| {
            if cx.has_global::<Ready>() {
                return;
            }
            cx.set_global(Ready);
            gpui_kit::init(cx);
            crate::init(cx);
            // Never the developer's own settings or remembered layout: a
            // docked panel they left at 314 px is not the component's
            // default (test-ui, phase 23).
            crate::prefs::init_isolated(cx);
            crate::layout::init_isolated(cx);
            cx.set_reduce_motion(true);
        });
    }

    /// Opens a window drawing `content` every frame.
    pub(crate) fn mount(cx: &mut TestAppContext, content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> AnyWindowHandle {
        mount_sized(cx, 370., 600., content)
    }

    /// [`mount`] in a window `width` × `height` px: for what lives in a
    /// wide place (a tab's docked Activity spans the results).
    pub(crate) fn mount_sized(cx: &mut TestAppContext, width: f32, height: f32, content: impl Fn(&mut Window, &mut App) -> AnyElement + 'static) -> AnyWindowHandle {
        setup(cx);
        let (handle, _) = cx.update(|cx| {
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(width), px(height))))),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host(Box::new(content)))).expect("open the test window")
        });
        cx.run_until_parked();
        handle.into()
    }

    /// Draws a frame, then looks.
    pub(crate) fn look<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        cx.update_window(window, |_, window, cx| {
            window.render_frame(cx);
            f(window, cx)
        })
        .expect("the test window is open")
    }

    /// Acts in the window, then lets everything settle.
    pub(crate) fn act(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App)) {
        cx.update_window(window, |_, window, cx| f(window, cx)).expect("the test window is open");
        cx.run_until_parked();
    }

    /// Every Label's words drawn in the window's last frame, in order.
    pub(crate) fn labels(window: &Window) -> Vec<String> {
        use gpui_kit::test::TestQueryExt as _;
        window.find_all_by_role(gpui_kit::Role::Label).iter().filter_map(|e| e.value().map(str::to_string)).collect()
    }

    /// Whether the element `id` is drawn left of the words `text`, on the
    /// same line (labels are listed by their top edge, so a smaller one
    /// centred beside bigger words comes after them).
    pub(crate) fn left_of(window: &Window, id: &str, text: &str) -> bool {
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        let words = window.find_all_by_role(gpui_kit::Role::Label).into_iter().find(|e| e.value() == Some(text)).unwrap_or_else(|| panic!("no words {text}")).bounds();
        let it = window.find(gpui_kit::SharedString::from(id.to_string())).bounds();
        it.origin.x < words.origin.x && it.origin.y < words.origin.y + words.size.height && words.origin.y < it.origin.y + it.size.height
    }
}
