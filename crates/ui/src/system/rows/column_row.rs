//! ColumnRow: one column of a table, to be read (Table details, board
//! `table-details`): its key, its name, where a foreign key leads, its type in
//! its family's look, and "null" where it can be, which is all that is said of
//! that. The row's commands stand over the last two while the pointer is on
//! it or it is the selected one; a pinned column's pin stays in sight before
//! its type. [`ColumnsHeading`] is the line over a group, on the same lines.
//!
//! The name gives way last: first where a key leads, then a long type.
//!
//! Not here: which columns there are and what is counted (the screen), all
//! that is known of one (`FactList`, at the panel's foot), its right-click
//! menu (the owner wraps the row for it), a result grid's head
//! (`ColumnHeader`), a table's columns while they are edited (`DraftSheet`),
//! and any other list's line (`ListRow`).

use std::rc::Rc;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, ClickEvent, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, relative, rems,
};

use crate::system::{IconButton, OnClick, TypeFamily, tabular_figures, words};
use crate::{Accent, AppIcon};

/// Every line's height, and the width of its first and last places (rem).
const HEIGHT: f32 = 1.75;
const KEY: f32 = 1.;
const END: f32 = 2.25;

type OnToggle = Rc<dyn Fn(bool, &mut Window, &mut App)>;

/// The key a column belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColumnKey {
    Primary,
    Foreign,
}

/// One column.
#[derive(IntoElement)]
pub struct ColumnRow {
    id: SharedString,
    name: SharedString,
    data_type: SharedString,
    key: Option<ColumnKey>,
    leads: Option<(SharedString, OnClick)>,
    nullable: bool,
    actions: Vec<IconButton>,
    pin: Option<IconButton>,
    selected: bool,
    on_click: Option<OnClick>,
}

impl ColumnRow {
    /// `id` is unique per row, also between the two places a column can have.
    /// Parts: `{id}-name`, `{id}-type`, `{id}-end`, `{id}-leads`.
    pub fn new(id: impl Into<SharedString>, name: impl Into<SharedString>, data_type: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            data_type: data_type.into(),
            key: None,
            leads: None,
            nullable: false,
            actions: Vec::new(),
            pin: None,
            selected: false,
            on_click: None,
        }
    }

    pub fn key(mut self, key: impl Into<Option<ColumnKey>>) -> Self {
        self.key = key.into();
        self
    }

    /// The table its foreign key leads to, and what going there does.
    pub fn leads_to(mut self, table: impl Into<SharedString>, on_go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.leads = Some((table.into(), Rc::new(on_go)));
        self
    }

    pub fn nullable(mut self, nullable: bool) -> Self {
        self.nullable = nullable;
        self
    }

    /// A command on it (Copy name, Insert at cursor).
    pub fn action(mut self, button: IconButton) -> Self {
        self.actions.push(button);
        self
    }

    /// It is pinned: the button that unpins it stays in sight, before the
    /// type, whatever the pointer does.
    pub fn pinned(mut self, unpin: IconButton) -> Self {
        self.pin = Some(unpin);
        self
    }

    /// The line in hand: its commands are in sight.
    pub fn selected(mut self, selected: bool) -> Self {
        self.selected = selected;
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }

    /// The whole of what the line may have cut.
    fn tip(&self) -> SharedString {
        let leads = self.leads.as_ref().map(|(table, _)| format!(" · leads to {table}")).unwrap_or_default();
        format!("{} · {}{leads}", self.name, self.data_type).into()
    }
}

impl RenderOnce for ColumnRow {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, hover, active) = (theme.muted_foreground, theme.list_hover, theme.list_active);
        let mono = theme.mono_font_family.clone();
        let (primary, foreign) = (Accent::TabTable.color(cx), Accent::ForeignKey.color(cx));
        let family = TypeFamily::of(&self.data_type);
        let ink = family.ink(cx);
        let part = |what: &str| SharedString::from(format!("{}-{what}", self.id));
        let tip = self.tip();
        let (selected, group) = (self.selected, self.id.clone());
        // Two keys, two heads: they tell apart without their colours.
        let key = self.key.map(|key| match key {
            ColumnKey::Primary => Icon::new(AppIcon::PrimaryKey).xsmall().text_color(primary),
            ColumnKey::Foreign => Icon::new(AppIcon::ForeignKey).xsmall().text_color(foreign),
        });
        let key_said = match self.key {
            Some(ColumnKey::Primary) => ", primary key",
            Some(ColumnKey::Foreign) => ", foreign key",
            None => "",
        };
        let end: SharedString = if self.nullable { "null".into() } else { "".into() };
        let has_actions = !self.actions.is_empty();
        // What gives way to the row's commands.
        let gives_way = |d: gpui_kit::Div| {
            d.when(has_actions, |d| d.when(selected, |d| d.invisible()).group_hover(group.clone(), |s| s.invisible()))
        };
        let data_type = gives_way(h_flex().flex_none().max_w(relative(0.42)).gap_1().text_color(ink))
            .child(div().flex_none().child(Icon::new(family.icon()).xsmall()))
            .child(words(self.data_type).id(part("type")).min_w_0().truncate().text_xs().font_family(mono).text_color(ink));
        let end = gives_way(div().flex_none().w(rems(END)).text_right())
            .child(words(end).id(part("end")).text_xs().text_color(muted).font_features(tabular_figures()));
        let actions = has_actions.then(|| {
            h_flex()
                .absolute()
                .top_0()
                .bottom_0()
                .right(rems(0.375))
                .gap_0p5()
                // Clear, never `invisible()`: an element with no visibility
                // takes no press, so a screen reader's (a click at its
                // middle) or a quick hand's lands on the row instead.
                .when(!selected, |d| d.opacity(0.).group_hover(group.clone(), |s| s.opacity(1.)))
                .children(self.actions)
        });
        let leads = self.leads.map(|(table, on_go)| LeadsTo { id: part("leads"), table, on_go });
        h_flex()
            .id(self.id.clone())
            .test_support()
            .aria_label(format!("{}{key_said}", self.name))
            .group(self.id.clone())
            .relative()
            .w_full()
            .h(rems(HEIGHT))
            .px(rems(0.75))
            .gap_2()
            .when(selected, |d| d.bg(active))
            .when(!selected, |d| d.hover(move |s| s.bg(hover)))
            .when_some(self.on_click, |d, f| d.on_click(move |e, w, cx| f(e, w, cx)))
            .child(h_flex().flex_none().w(rems(KEY)).justify_center().children(key))
            .child(
                h_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_2()
                    .overflow_hidden()
                    .child(words(self.name).id(part("name")).when(leads.is_some(), |l| l.flex_none().max_w_full()).min_w_0().truncate().text_sm().font_weight(FontWeight::MEDIUM))
                    .children(leads),
            )
            .children(self.pin.map(|unpin| div().flex_none().child(unpin)))
            .child(data_type)
            .child(end)
            .children(actions)
            .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
    }
}

/// The table a foreign key leads to, as the way there: an arrow and its name
/// in the foreign key's hue, after the column or key it belongs to.
#[derive(IntoElement)]
pub struct LeadsTo {
    id: SharedString,
    table: SharedString,
    on_go: OnClick,
}

impl LeadsTo {
    pub fn new(id: impl Into<SharedString>, table: impl Into<SharedString>, on_go: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), table: table.into(), on_go: Rc::new(on_go) }
    }
}

impl RenderOnce for LeadsTo {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (hue, on_go) = (Accent::ForeignKey.color(cx), self.on_go);
        h_flex()
            .id(self.id.clone())
            .test_support()
            .role(Role::Link)
            .aria_label(format!("Go to {}", self.table))
            .flex_initial()
            .min_w_0()
            .gap_1()
            .overflow_hidden()
            .cursor_pointer()
            .text_color(hue)
            .hover(|s| s.underline())
            // Going there is not choosing the line it stands on.
            .on_click(move |e, window, cx| {
                cx.stop_propagation();
                on_go(e, window, cx)
            })
            .child(div().flex_none().child(Icon::new(AppIcon::Follow).xsmall()))
            .child(words(self.table).id(SharedString::from(format!("{}-to", self.id))).min_w_0().truncate().text_xs().text_color(hue))
    }
}

/// The line over a group of columns: its name, quiet words at the end, and a
/// fold mark where it folds.
#[derive(IntoElement)]
pub struct ColumnsHeading {
    id: SharedString,
    title: SharedString,
    meta: Option<SharedString>,
    fold: Option<(bool, OnToggle)>,
}

impl ColumnsHeading {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), meta: None, fold: None }
    }

    /// Quiet words at the end ("uses, last 30 days").
    pub fn meta(mut self, meta: impl Into<SharedString>) -> Self {
        self.meta = Some(meta.into());
        self
    }

    /// It folds: whether it is, and what is told the state a click asks for.
    pub fn foldable(mut self, folded: bool, on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.fold = Some((folded, Rc::new(on_toggle)));
        self
    }
}

impl RenderOnce for ColumnsHeading {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, hover) = (theme.muted_foreground, theme.list_hover);
        let part = |what: &str| SharedString::from(format!("{}-{what}", self.id));
        let chevron = self.fold.as_ref().map(|(folded, _)| Icon::new(if *folded { AppIcon::Collapsed } else { AppIcon::Expanded }).xsmall().text_color(muted));
        h_flex()
            .id(self.id.clone())
            .test_support()
            .w_full()
            .h(rems(HEIGHT))
            .px(rems(0.75))
            .gap_2()
            .when_some(self.fold, |d, (folded, on_toggle)| {
                d.role(Role::Button)
                    .aria_label(self.title.clone())
                    .aria_expanded(!folded)
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .on_click(move |_, window, cx| on_toggle(!folded, window, cx))
            })
            // In the keys' place, so the title starts where the names do.
            .child(h_flex().flex_none().w(rems(KEY)).justify_center().children(chevron))
            // The words at the end give way first, then the title is cut.
            .child(words(self.title).id(part("title")).flex_initial().min_w_0().truncate().text_xs().font_weight(FontWeight::SEMIBOLD))
            .children(self.meta.map(|meta| {
                h_flex().flex_1().min_w_0().justify_end().child(words(meta).id(part("meta")).min_w_0().truncate().text_xs().text_color(muted))
            }))
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui_kit::component::v_flex;
    use gpui_kit::test::{TestEventExt as _, TestWindowExt as _};
    use gpui_kit::{MouseButton, TestAppContext, px};

    use super::*;
    use crate::system::harness;

    fn text_left(window: &Window, text: &str) -> gpui_kit::Pixels {
        gpui_kit::base::test_support::texts(window).iter().find(|t| t.text() == text).unwrap_or_else(|| panic!("{text} is drawn")).bounds().left()
    }

    /// A heading and a column are as tall and start on one line; only what can
    /// be null says so.
    #[gpui_kit::test]
    fn a_heading_and_a_column_share_their_lines(cx: &mut TestAppContext) {
        let folded = Rc::new(Cell::new(false));
        let seen = folded.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            v_flex()
                .child(ColumnsHeading::new("often", "Frequently used").meta("5 columns").foldable(false, move |to, _, _| seen.set(to)))
                .child(ColumnRow::new("used", "status", "text").nullable(true).pinned(IconButton::new("unpin", AppIcon::Pin, "Unpin status")))
                .child(ColumnRow::new("plain", "id", "bigint").key(ColumnKey::Primary))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert_eq!(labels.iter().filter(|l| l.contains("null")).count(), 1, "only where it can be: {labels:?}");
            assert!(window.find("unpin").bounds().right() <= window.find("used-type").bounds().left(), "the pin stands before the type");
            let height = |id: &'static str| window.find(id).bounds().size.height;
            assert_eq!((height("often"), height("used")), (height("plain"), height("plain")));
            assert_eq!(text_left(window, "Frequently used"), text_left(window, "status"));
            assert_eq!(window.find("often").expanded(), Some(true));
            assert_eq!(window.find("plain").label(), Some("id, primary key"));
        });
        harness::act(cx, window, |window, cx| window.click("often", cx));
        assert!(folded.get(), "a click asks for the other state");
    }

    /// A press at a command's middle with no pointer having come first, as a
    /// screen reader sends it, reaches the command, not the line.
    #[gpui_kit::test]
    fn a_command_out_of_sight_still_takes_a_press(cx: &mut TestAppContext) {
        let said = Rc::new(RefCell::new(Vec::new()));
        let seen = said.clone();
        let window = harness::mount_sized(cx, 400., 100., move |_, _| {
            let (pin, choose) = (seen.clone(), seen.clone());
            ColumnRow::new("row", "fee", "numeric")
                .action(IconButton::new("pin", AppIcon::Pin, "Pin fee").tooltip("Pin column").named("Pin fee").on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    pin.borrow_mut().push("pin")
                }))
                .on_click(move |_, _, _| choose.borrow_mut().push("choose"))
                .into_any_element()
        });
        let at = harness::look(cx, window, |window, _| {
            assert_eq!(window.find("pin").label(), Some("Pin fee"), "the line's own name, not the tooltip's");
            window.find("pin").bounds().center()
        });
        harness::act(cx, window, move |window, cx| {
            window.pointer_down(at, MouseButton::Left, cx);
            window.pointer_up(at, MouseButton::Left, cx);
        });
        assert_eq!(*said.borrow(), ["pin"]);
    }

    /// Going where a key leads is not choosing the line; in the narrowest pane
    /// both stay inside with the commands.
    #[gpui_kit::test]
    fn a_key_leads_away_without_choosing_the_line(cx: &mut TestAppContext) {
        let said = Rc::new(RefCell::new(Vec::new()));
        let seen = said.clone();
        let window = harness::mount_sized(cx, 262., 100., move |_, _| {
            let (go, choose) = (seen.clone(), seen.clone());
            ColumnRow::new("row", "customer_id", "bigint")
                .key(ColumnKey::Foreign)
                .leads_to("customers", move |_, _, _| go.borrow_mut().push("go"))
                .selected(true)
                .action(IconButton::new("copy", AppIcon::Copy, "Copy name"))
                .on_click(move |_, _, _| choose.borrow_mut().push("choose"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let row = window.find("row").bounds();
            for id in ["row-leads", "copy"] {
                let at = window.find(id).bounds();
                assert!(at.size.width > px(8.) && at.left() > row.left() && at.right() <= row.right(), "{id}: {at:?} in {row:?}");
            }
        });
        harness::act(cx, window, |window, cx| window.click("row-leads", cx));
        assert_eq!(*said.borrow(), ["go"]);
    }
}
