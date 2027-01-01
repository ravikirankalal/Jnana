//! SheetTabs: the tabs over one sheet of a draft (board `edit-schema`, phase
//! 35: foreign keys, indexes, unique rules, checks), as Table details has them,
//! with the button that adds to the one in front at the row's end. A tab says
//! how many lines it has, and, in front or not, that something in it is
//! changed or will be refused.
//!
//! Not here: the sheet under it (`DraftSheet`), an output's results
//! (`ResultStrip`), one of a few choices (`SegmentedChoice`).

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, ClickEvent, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, TestSupportExt as _, Window, div,
};

use crate::system::{OnClick, StatusDot, Tone, words};
use crate::{Accent, AppIcon};

/// One tab.
pub struct SheetTab {
    icon: AppIcon,
    hue: Option<Accent>,
    label: SharedString,
    count: usize,
    changed: bool,
    refused: bool,
}

impl SheetTab {
    pub fn new(icon: AppIcon, label: impl Into<SharedString>, count: usize) -> Self {
        Self { icon, hue: None, label: label.into(), count, changed: false, refused: false }
    }

    /// Its icon carries the hue its kind has elsewhere (a foreign key's).
    pub fn hue(mut self, hue: Accent) -> Self {
        self.hue = Some(hue);
        self
    }

    /// Something in it waits to be applied.
    pub fn changed(mut self, changed: bool) -> Self {
        self.changed = changed;
        self
    }

    /// Something in it is known to be refused, or was.
    pub fn refused(mut self, refused: bool) -> Self {
        self.refused = refused;
        self
    }

    /// "Foreign keys, 2, changed, will be refused".
    fn said(&self) -> String {
        let mut said = format!("{}, {}", self.label, self.count);
        if self.changed {
            said.push_str(", changed");
        }
        if self.refused {
            said.push_str(", will be refused");
        }
        said
    }
}

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SheetTabs {
    id: SharedString,
    selected: usize,
    tabs: Vec<SheetTab>,
    on_select: OnSelect,
    add: Option<(SharedString, OnClick)>,
}

impl SheetTabs {
    /// Parts: `{id}-tab-{n}`, `{id}-add`.
    pub fn new(id: impl Into<SharedString>, selected: usize, on_select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), selected, tabs: Vec::new(), on_select: Rc::new(on_select), add: None }
    }

    pub fn tab(mut self, tab: SheetTab) -> Self {
        self.tabs.push(tab);
        self
    }

    /// Adds a line to the sheet in front ("New index").
    pub fn add(mut self, label: impl Into<SharedString>, on_add: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.add = Some((label.into(), Rc::new(on_add)));
        self
    }
}

impl RenderOnce for SheetTabs {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let muted = cx.theme().muted_foreground;
        let on_select = self.on_select;
        let tabs = self.tabs.into_iter().enumerate().map(|(n, tab)| {
            let part = |part: &str| SharedString::from(format!("{id}-{part}-{n}"));
            let said = tab.said();
            let ink = tab.hue.map_or(muted, |hue| hue.color(cx));
            let content = h_flex()
                .id(part("tab"))
                .test_support()
                .gap_1p5()
                .items_center()
                .child(div().flex_none().text_color(ink).child(Icon::new(tab.icon).xsmall()))
                .child(words(tab.label).id("label"))
                .child(words(tab.count.to_string()).id("count").text_xs().text_color(muted))
                .children(tab.changed.then(|| StatusDot::new(Tone::Warning).label("Changed").id(part("changed"))))
                .children(tab.refused.then(|| div().flex_none().text_color(Tone::Warning.fg(cx)).child(Icon::new(AppIcon::Warning).xsmall())));
            Tab::new().aria_label(said).child(content)
        });
        let bar = TabBar::new(SharedString::from(format!("{id}-bar"))).small().selected_index(self.selected).children(tabs.collect::<Vec<_>>());
        let add = self.add.map(|(label, on_add)| {
            let button = Button::new(SharedString::from(format!("{id}-add"))).ghost().small().icon(Icon::new(AppIcon::Add)).label(label);
            button.on_click(move |event, window, cx| on_add(event, window, cx))
        });
        h_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .w_full()
            .gap_2()
            .items_center()
            .child(div().flex_1().min_w_0().child(bar.on_click(move |n, window, cx| on_select(*n, window, cx))))
            .children(add)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// A press brings a tab forward, the button adds to the one in front, and
    /// a tab behind says what waits in it.
    #[gpui_kit::test]
    fn a_tab_says_what_waits_in_it(cx: &mut TestAppContext) {
        let told = Rc::new(RefCell::new(Vec::new()));
        let seen = told.clone();
        let window = harness::mount_sized(cx, 800., 80., move |_, _| {
            let (tabs, adds) = (seen.clone(), seen.clone());
            SheetTabs::new("keys", 0, move |n, _, _| tabs.borrow_mut().push(n))
                .tab(SheetTab::new(AppIcon::ForeignKey, "Foreign keys", 2).hue(Accent::ForeignKey))
                .tab(SheetTab::new(AppIcon::Index, "Indexes", 1).changed(true).refused(true))
                .add("New foreign key", move |_, _, _| adds.borrow_mut().push(99))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            use gpui_kit::test::TestQueryExt as _;
            let said: Vec<_> = window.find_all_by_role(gpui_kit::Role::Tab).iter().filter_map(|tab| tab.label().map(str::to_string)).collect();
            assert_eq!(said, ["Foreign keys, 2", "Indexes, 1, changed, will be refused"]);
        });
        harness::act(cx, window, |window, cx| window.click("keys-tab-1", cx));
        harness::act(cx, window, |window, cx| window.click("keys-add", cx));
        assert_eq!(*told.borrow(), [1, 99]);
    }
}
