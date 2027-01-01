//! OpenCell: a grid cell while it is typed into (board `cell-editing`). The
//! cell itself is the field: the value keeps its place (the cell's padding,
//! font and side), an accent ring is laid over the edges so nothing shifts,
//! and a value longer than the column grows the field over its neighbours, to
//! the right, or to the left for a number. It keeps the marks under it (a
//! changed cell's amber, an agent's bar), turns danger for a value its column
//! can't take, and offers NULL or the default at its free end. It is drawn
//! after everything around it (deferred), so a table's cell, which clips what
//! it holds, doesn't clip a field grown past it; a field of several lines
//! grows down as well ([`OpenCell::tall`]).
//!
//! Not here: the text field itself (given), what the keys do and where the
//! field may grow to (the grid), the words about the old value and the keys
//! (`BottomLine`).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window,
    deferred, div, prelude::FluentBuilder as _, px, relative,
};

use crate::AppIcon;
use crate::system::{OnClick, Tone};

#[derive(IntoElement)]
pub struct OpenCell {
    id: SharedString,
    field: AnyElement,
    numeric: bool,
    changed: bool,
    agent: bool,
    wrong: bool,
    tall: bool,
    /// Which side it grows to, where that isn't the value's own.
    leftward: Option<bool>,
    upward: bool,
    offers: Vec<(SharedString, OnClick)>,
}

impl OpenCell {
    /// `field` holds the value being typed, with no border or padding of its
    /// own. Its parent is the positioned cell. Parts: `{id}-field`,
    /// `{id}-offer-{n}`.
    pub fn new(id: impl Into<SharedString>, field: impl IntoElement) -> Self {
        Self { id: id.into(), field: field.into_any_element(), numeric: false, changed: false, agent: false, wrong: false, tall: false, leftward: None, upward: false, offers: Vec::new() }
    }

    /// Where the room is: it grows to the left (`true`) or to the right,
    /// whatever side the value is aligned to.
    pub fn leftward(mut self, leftward: bool) -> Self {
        self.leftward = Some(leftward);
        self
    }

    /// A field of several lines with no room below: its foot stays on the
    /// cell and it grows up.
    pub fn upward(mut self) -> Self {
        self.upward = true;
        self
    }

    /// The field holds several lines: it grows down past the cell.
    pub fn tall(mut self) -> Self {
        self.tall = true;
        self
    }

    /// A number: the value stays at the right and the field grows leftwards.
    pub fn numeric(mut self) -> Self {
        self.numeric = true;
        self
    }

    /// What is typed differs from what the server has.
    pub fn changed(mut self) -> Self {
        self.changed = true;
        self
    }

    /// The value opened is one an agent set.
    pub fn agent(mut self) -> Self {
        self.agent = true;
        self
    }

    /// The column can't take what is typed. Typing and moving on still work.
    pub fn wrong(mut self) -> Self {
        self.wrong = true;
        self
    }

    /// A value that isn't typed: "NULL", or a new row's "default".
    pub fn offer(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.offers.push((label.into(), Rc::new(on_click)));
        self
    }
}

impl RenderOnce for OpenCell {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let id = self.id;
        let numeric = self.numeric;
        let ring = if self.wrong { Tone::Danger.fg(cx) } else { theme.ring };
        let offers = self.offers.into_iter().enumerate().map(|(n, (label, on_click))| {
            Button::new(SharedString::from(format!("{id}-offer-{n}")))
                .ghost()
                .compact()
                .xsmall()
                .flex_none()
                .label(label)
                .on_click(move |e, window, cx| on_click(e, window, cx))
        });
        let offers: Vec<_> = offers.collect();
        let field = div()
            .id(SharedString::from(format!("{id}-field")))
            .test_support()
            .flex_1()
            .whitespace_nowrap()
            .when(numeric, |field| field.text_right())
            .child(self.field);
        let wrong = self.wrong.then(|| div().flex_none().text_color(Tone::Danger.fg(cx)).child(Icon::new(AppIcon::Error).xsmall()));
        // What isn't the value stands at the side the field grows to.
        let leftward = self.leftward.unwrap_or(numeric);
        let (before, after) = if leftward { (Some((offers, wrong)), None) } else { (None, Some((offers, wrong))) };
        let (tall, upward) = (self.tall, self.tall && self.upward);
        let cell = h_flex()
            .id(id.clone())
            .test_support()
            .absolute()
            .when(!upward, |cell| cell.top_0())
            .when(!tall || upward, |cell| cell.bottom_0())
            .when(tall, |cell| cell.min_h(relative(1.)))
            .when(leftward, |cell| cell.right_0())
            .when(!leftward, |cell| cell.left_0())
            .min_w(relative(1.))
            .px_2()
            .gap_1()
            .items_center()
            .bg(theme.background)
            // The marks the cell had, over the background that hides what it covers.
            .when(self.changed, |cell| cell.child(div().absolute().inset_0().bg(theme.warning.opacity(0.16))))
            .when(self.agent, |cell| cell.child(div().absolute().left_0().top_0().bottom_0().w(px(2.)).bg(Tone::Agent.fg(cx))))
            .children(before.map(|(offers, wrong)| h_flex().flex_none().gap_1().items_center().children(offers).children(wrong)))
            .child(field)
            .children(after.map(|(offers, wrong)| h_flex().flex_none().gap_1().items_center().children(wrong).children(offers)))
            // Laid over the edges: a border would move the value.
            .child(div().absolute().inset_0().border_2().border_color(ring));
        // Over whatever clips the cell, so what has grown past it shows.
        deferred(cell)
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{TestAppContext, rems};

    use super::*;
    use crate::system::harness;

    /// Opening doesn't move the value; a long one grows the field away from
    /// its side.
    #[gpui_kit::test]
    fn the_value_stays_put_and_a_long_one_grows_the_field(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 120., |_, _| {
            let cell = |id: &'static str| div().id(id).test_support().relative().ml(px(200.)).w(px(80.)).h(rems(1.4));
            let long = "leave at the side door and ring twice";
            v_flex()
                .child(cell("plain").flex().items_center().px_2().child(div().id("shown").test_support().child("paid")))
                .child(cell("short").child(OpenCell::new("open", "paid")))
                .child(cell("text").child(OpenCell::new("long", long)))
                .child(cell("number").child(OpenCell::new("sum", "123456789012.00").numeric()))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let bounds = |id: &'static str| window.find(id).bounds();
            assert_eq!(bounds("open-field").left(), bounds("shown").left(), "the value doesn't move");
            assert_eq!(bounds("open").size, bounds("short").size);
            assert!(bounds("long").right() > bounds("text").right(), "grows over the neighbours");
            assert_eq!(bounds("long").left(), bounds("text").left());
            assert!(bounds("sum").left() < bounds("number").left());
            assert_eq!(bounds("sum").right(), bounds("number").right());
        });
    }

    /// Where the owner says the room is, it grows that way: left of a text
    /// cell at the grid's right edge, up from one in its last rows.
    #[gpui_kit::test]
    fn it_grows_to_the_side_it_is_told(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 200., |_, _| {
            let cell = |id: &'static str| div().id(id).test_support().relative().ml(px(300.)).mt(px(100.)).w(px(80.)).h(rems(1.4));
            let lines = div().child("one").child("two").child("three");
            v_flex()
                .child(cell("edge").child(OpenCell::new("left", "leave at the side door and ring twice").leftward(true)))
                .child(cell("foot").child(OpenCell::new("up", lines).tall().upward()))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let bounds = |id: &'static str| window.find(id).bounds();
            assert_eq!(bounds("left").right(), bounds("edge").right());
            assert!(bounds("left").left() < bounds("edge").left());
            assert_eq!(bounds("up").bottom(), bounds("foot").bottom());
            assert!(bounds("up").top() < bounds("foot").top());
        });
    }

    /// A field of several lines grows down past its cell.
    #[gpui_kit::test]
    fn a_tall_one_grows_down(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 600., 200., |_, _| {
            let cell = div().id("cell").test_support().relative().w(px(80.)).h(rems(1.4));
            let lines = div().child("one").child("two").child("three");
            cell.child(OpenCell::new("lines", lines).tall()).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let bounds = |id: &'static str| window.find(id).bounds();
            assert!(bounds("lines").bottom() > bounds("cell").bottom());
            assert_eq!(bounds("lines").top(), bounds("cell").top());
        });
    }
}
