//! FolderPicker: where a file goes (phase 23, the Scripts panel's Move
//! to…). The connection's Jnana folder and its subfolders as an indented
//! list, with the Scripts tree's folder mark; the file's current folder says
//! so and can't be picked; one row picked; "New folder…" at the list's foot.
//!
//! It is the dialog's body. [`open_folder_picker`] opens it the way the
//! Scripts panel opens Rename: the kit's dialog, its title ("Move
//! “orders.sql” to…"), then Cancel and the primary action (Move).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::dialog::DialogFooter;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, WindowExt as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, StatefulInteractiveElement as _,
    Styled as _, TestSupportExt as _, Window, div, rems,
};

use crate::system::{Answers, OnClick, words};
use crate::AppIcon;

/// One folder in the list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderRow {
    /// Its name ("Jnana", "reports").
    pub name: SharedString,
    /// 0 for the connection's Jnana folder, 1 for its folders, …
    pub depth: usize,
    /// The file is in it now: shown, not pickable.
    pub current: bool,
}

type OnPick = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct FolderPicker {
    folders: Vec<FolderRow>,
    picked: Option<usize>,
    on_pick: Option<OnPick>,
    on_new_folder: Option<OnClick>,
}

impl FolderPicker {
    pub fn new(folders: Vec<FolderRow>) -> Self {
        Self { folders, picked: None, on_pick: None, on_new_folder: None }
    }

    /// The row picked (never the current folder).
    pub fn picked(mut self, picked: Option<usize>) -> Self {
        self.picked = picked.filter(|&i| self.folders.get(i).is_some_and(|f| !f.current));
        self
    }

    pub fn on_pick(mut self, handler: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_pick = Some(Rc::new(handler));
        self
    }

    /// "New folder…" at the list's foot (it asks for a name as the Scripts
    /// panel's New folder does).
    pub fn on_new_folder(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_new_folder = Some(Rc::new(handler));
        self
    }

    /// A row's words: its name, and "current" for the file's folder.
    pub fn row_words(row: &FolderRow) -> String {
        if row.current { format!("{} · current", row.name) } else { row.name.to_string() }
    }
}

impl RenderOnce for FolderPicker {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme().clone();
        let rows = self.folders.iter().enumerate().map(|(i, row)| {
            let picked = self.picked == Some(i);
            let on_pick = self.on_pick.clone().filter(|_| !row.current);
            h_flex()
                .id(("folder-picker-row", i))
                .test_support()
                .w_full()
                .h(rems(1.8667))
                .pl(rems(0.5 + row.depth as f32))
                .pr_2()
                .gap_1p5()
                .items_center()
                .rounded(theme.radius)
                .text_sm()
                .when(row.current, |r| r.text_color(theme.muted_foreground))
                .when(picked, |r| r.bg(theme.accent).text_color(theme.accent_foreground))
                .when(!row.current && !picked, |r| r.cursor_pointer().hover(|s| s.bg(theme.muted)))
                .child(Icon::new(AppIcon::Schema).xsmall().text_color(theme.muted_foreground))
                .child(words(row.name.clone()).id(SharedString::from(format!("folder-picker-name-{i}"))))
                .when(row.current, |r| r.child(words("current").id(SharedString::from(format!("folder-picker-current-{i}"))).text_xs()))
                .when_some(on_pick, |r, f| r.on_click(move |_, w, cx| f(i, w, cx)))
        });
        let new_folder = self.on_new_folder.map(|f| {
            Button::new("folder-picker-new").ghost().xsmall().icon(AppIcon::NewGroup).label("New folder…").on_click(move |e, w, cx| f(e, w, cx))
        });
        v_flex()
            .id("folder-picker")
            .test_support()
            .w_full()
            .gap_1()
            .child(
                div()
                    .id("folder-picker-list")
                    .w_full()
                    .max_h(rems(16.))
                    .overflow_y_scroll()
                    .p_1()
                    .rounded(theme.radius)
                    .border_1()
                    .border_color(theme.border)
                    .child(v_flex().w_full().children(rows)),
            )
            .children(new_folder.map(|b| h_flex().child(b)))
    }
}

/// Opens the picker as the Scripts panel opens Rename: the kit's dialog
/// with `title` ("Move “orders.sql” to…"), the picker, then Cancel and
/// `ok` ("Move"), which is off until a folder is picked. `body` draws the
/// picker each frame from the caller's state; `on_ok` runs the move and
/// says whether the dialog closes.
pub fn open_folder_picker(
    title: impl Into<SharedString>,
    ok: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
    body: impl Fn(&mut Window, &mut App) -> (FolderPicker, bool) + 'static,
    on_ok: impl Fn(&mut Window, &mut App) -> bool + 'static,
) {
    use gpui_kit::component::Disableable as _;
    let (title, ok) = (title.into(), ok.into());
    let (body, on_ok) = (Rc::new(body), Rc::new(on_ok));
    let width = rems(25.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, window, cx| {
        let (picker, can_move) = body(window, cx);
        let on_ok = on_ok.clone();
        dialog.w(width).title(title.clone()).child(picker).footer(Answers::new(
            DialogFooter::new()
                .child(Button::new("folder-picker-cancel").label("Cancel").on_click(|_, window, cx| window.close_dialog(cx)))
                .child(Button::new("folder-picker-ok").primary().label(ok.clone()).disabled(!can_move).on_click(move |_, window, cx| {
                    if on_ok(window, cx) {
                        window.close_dialog(cx);
                    }
                })),
        ))
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn folders() -> Vec<FolderRow> {
        vec![
            FolderRow { name: "Jnana".into(), depth: 0, current: false },
            FolderRow { name: "reports".into(), depth: 1, current: true },
            FolderRow { name: "daily".into(), depth: 2, current: false },
        ]
    }

    #[test]
    fn the_current_folder_is_never_picked() {
        assert_eq!(FolderPicker::new(folders()).picked(Some(1)).picked, None);
        assert_eq!(FolderPicker::new(folders()).picked(Some(2)).picked, Some(2));
        assert_eq!(FolderPicker::row_words(&folders()[1]), "reports · current");
    }

    #[gpui_kit::test]
    fn a_click_picks_any_folder_but_the_current_one(cx: &mut TestAppContext) {
        let picked = Rc::new(Cell::new(None));
        let p = picked.clone();
        let window = harness::mount(cx, move |_, _| {
            let p = p.clone();
            FolderPicker::new(folders()).on_pick(move |i, _, _| p.set(Some(i))).on_new_folder(|_, _, _| {}).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            let at = |w: &str| labels.iter().position(|l| l == w).unwrap_or_else(|| panic!("{w} in {labels:?}"));
            assert!(at("Jnana") < at("reports") && at("reports") < at("current") && at("current") < at("daily"), "{labels:?}");
            assert!(window.try_find("folder-picker-new").is_some(), "New folder… at the foot");
        });
        harness::act(cx, window, |window, cx| window.click(("folder-picker-row", 1usize), cx));
        assert_eq!(picked.get(), None, "the current folder can't be picked");
        harness::look(cx, window, |_, _| {});
        harness::act(cx, window, |window, cx| window.click(("folder-picker-row", 2usize), cx));
        assert_eq!(picked.get(), Some(2));
    }
}
