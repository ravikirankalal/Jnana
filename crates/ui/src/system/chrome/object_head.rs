//! ObjectHead: the head of a panel about one table (board `details-switch`):
//! its mark and name, which are the button that chooses another, and the
//! panel's commands. Where the table comes from is not written: the button's
//! tooltip and name say it ("orders in shop"). Where it gets narrow the name
//! is cut; the commands stay whole.
//!
//! Not here: the list it opens (`FindList`, in the owner's popover), what the
//! panel follows (a `Band` under the head), a page's own title (`DraftTitle`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Selectable as _, Sizable as _, h_flex};
use gpui_kit::{Action, App, ClickEvent, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _, rems};
use jnana_db::ObjectKind;

use crate::AppIcon;
use crate::system::{Band, IconButton, ObjectMark, OnClick, words};

#[derive(IntoElement)]
pub struct ObjectHead {
    id: SharedString,
    kind: ObjectKind,
    name: SharedString,
    place: Option<SharedString>,
    choosing: bool,
    shortcut: Option<Box<dyn Action>>,
    commands: Vec<IconButton>,
    on_choose: OnClick,
}

impl ObjectHead {
    /// `on_choose` opens or closes the list. Parts: `{id}-choose`, `{id}-name`.
    pub fn new(id: impl Into<SharedString>, kind: ObjectKind, name: impl Into<SharedString>, on_choose: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), kind, name: name.into(), place: None, choosing: false, shortcut: None, commands: Vec::new(), on_choose: std::rc::Rc::new(on_choose) }
    }

    /// The schema (or database) the table is in.
    pub fn within(mut self, place: impl Into<SharedString>) -> Self {
        self.place = Some(place.into());
        self
    }

    /// Its list is open.
    pub fn choosing(mut self, open: bool) -> Self {
        self.choosing = open;
        self
    }

    /// The key that opens the list, said in the tooltip.
    pub fn shortcut(mut self, action: Box<dyn Action>) -> Self {
        self.shortcut = Some(action);
        self
    }

    /// A command at the head's end, in order.
    pub fn command(mut self, button: IconButton) -> Self {
        self.commands.push(button);
        self
    }
}

impl RenderOnce for ObjectHead {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let part = |what: &str| SharedString::from(format!("{}-{what}", self.id));
        let on_choose = self.on_choose;
        let known_as: SharedString = match &self.place {
            Some(place) => format!("{} in {place}", self.name).into(),
            None => self.name.clone(),
        };
        let tip: SharedString = format!("{known_as}\nChoose another table").into();
        let name = h_flex()
            .min_w_0()
            .gap_1p5()
            .child(ObjectMark::table(self.kind).front(true))
            .child(words(self.name.clone()).id(part("name")).min_w_0().truncate().text_sm().font_weight(FontWeight::SEMIBOLD))
            .child(Icon::new(AppIcon::Expanded).xsmall().text_color(muted));
        // Its mark stands where the rows' keys do: the button's own padding
        // lies outside that line.
        let choose = Button::new(part("choose"))
            .ghost()
            .small()
            .px_1()
            .max_w_full()
            .min_w_0()
            .accessibility_label(format!("{known_as}, choose another table"))
            .map(|button| match &self.shortcut {
                Some(action) => button.tooltip_with_action(tip, action.as_ref(), None),
                None => button.tooltip(tip),
            })
            .selected(self.choosing)
            .aria_expanded(self.choosing)
            .on_click(move |e, window, cx| on_choose(e, window, cx))
            .child(name);
        Band::header(self.id.clone())
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1()
                    .overflow_hidden()
                    .child(div().flex().flex_initial().min_w_0().child(choose)),
            )
            // The commands stand under the title bar row's own at the window's
            // right edge: its gap, and its padding (0.5 rem, the band's is 0.75).
            .child(h_flex().flex_none().gap_2().mr(rems(-0.25)).children(self.commands))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// The name is the button; in the narrowest panel a long one is cut and
    /// the commands stay inside, spaced and ended as the title bar's own, which
    /// stand right above them.
    #[gpui_kit::test]
    fn the_name_chooses_and_the_commands_stay(cx: &mut TestAppContext) {
        let asked = Rc::new(Cell::new(0));
        let seen = asked.clone();
        let window = harness::mount_sized(cx, 262., 100., move |_, _| {
            let seen = seen.clone();
            ObjectHead::new("head", ObjectKind::View, "customer_reference_notes_by_carrier", move |_, _, _| seen.set(seen.get() + 1))
                .within("public")
                .choosing(true)
                .command(IconButton::new("rows", AppIcon::Table, "Show rows"))
                .command(IconButton::new("close", AppIcon::Close, "Close details"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let button = window.find("head-choose");
            assert_eq!(button.label(), Some("customer_reference_notes_by_carrier in public, choose another table"), "where it is, said only here");
            assert_eq!(button.expanded(), Some(true));
            let (rows, close) = (window.find("rows").bounds(), window.find("close").bounds());
            assert!(button.bounds().right() <= rows.left(), "{:?} before {rows:?}", button.bounds());
            let half = window.rem_size() * 0.5;
            let near = |a: gpui_kit::Pixels, b: gpui_kit::Pixels| (a - b).abs() <= gpui_kit::px(0.5);
            assert!(near(close.right(), gpui_kit::px(262.) - half), "{close:?} ends half a rem before the edge");
            assert!(near(close.left() - rows.right(), half), "{rows:?} and {close:?} stand half a rem apart");
        });
        harness::act(cx, window, |window, cx| window.click("head-choose", cx));
        assert_eq!(asked.get(), 1);
    }
}
