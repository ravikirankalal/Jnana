//! SheetTabs: the fixed places inside a panel or a page, as segments: Columns,
//! Keys & indexes and DDL in Table details (board `panel-places`), the sheets
//! of a draft in Edit schema (board `edit-schema`), with the button that adds
//! to the one in front at the row's end. They look as an output's tabs do
//! (`ResultStrip`) and the row is as high as every bar
//! ([`crate::BAR_HEIGHT`]). The app has two looks of tabs: this one, and the
//! window's, whose tabs are opened, moved and closed.
//!
//! A tab says how many lines it has, when it is told, and, in front or not,
//! that something in it is changed or will be refused.
//!
//! Short of room nothing is cut: the words give way to their short form, then
//! the counts go, then the words of a tab that has an icon. Its name and
//! tooltip always say all of it.
//!
//! A place that can be filtered has a Filter button at the row's end: the
//! field opens in the tabs' place, and the button is pressed while it is
//! there; another press, Esc or the field's ✕ brings the tabs back.
//!
//! Not here: the sheet or content under it, an output's results
//! (`ResultStrip`), one of a few values (`SegmentedChoice`), when the field
//! shows and what it keeps (`PanelFilter`).

use std::rc::Rc;

use gpui_kit::base::ElementExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::{
    App, ClickEvent, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Pixels, RenderOnce, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, px,
};

use crate::system::chrome::room::{keep_width, last_width, words_width};
use crate::actions::FocusPanelFilter;
use crate::system::{IconButton, OnClick, PanelFilter, PanelFilterField, StatusDot, Tone, words};
use crate::{Accent, AppIcon};

/// What gives way, one after the other.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Form {
    Whole,
    Short,
    Uncounted,
    Icons,
}

/// One tab.
pub struct SheetTab {
    icon: Option<AppIcon>,
    hue: Option<Accent>,
    label: SharedString,
    short: Option<SharedString>,
    count: Option<usize>,
    changed: bool,
    refused: bool,
}

impl SheetTab {
    /// A sheet: what it holds and how many lines.
    pub fn new(icon: AppIcon, label: impl Into<SharedString>, count: usize) -> Self {
        Self { icon: Some(icon), count: Some(count), ..Self::place(label) }
    }

    /// A place of a panel, by its words alone.
    pub fn place(label: impl Into<SharedString>) -> Self {
        Self { icon: None, hue: None, label: label.into(), short: None, count: None, changed: false, refused: false }
    }

    /// How many lines are in it; `None` while there are none to say.
    pub fn count(mut self, count: Option<usize>) -> Self {
        self.count = count;
        self
    }

    /// Its words where the whole ones don't fit ("Keys").
    pub fn short(mut self, words: impl Into<SharedString>) -> Self {
        self.short = Some(words.into());
        self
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
        let mut said = self.label.to_string();
        if let Some(count) = self.count {
            said.push_str(&format!(", {count}"));
        }
        if self.changed {
            said.push_str(", changed");
        }
        if self.refused {
            said.push_str(", will be refused");
        }
        said
    }

    /// The words drawn in `form`.
    fn words(&self, form: Form) -> Option<SharedString> {
        match form {
            Form::Whole => Some(self.label.clone()),
            Form::Icons if self.icon.is_some() => None,
            _ => Some(self.short.clone().unwrap_or_else(|| self.label.clone())),
        }
    }

    fn counted(&self, form: Form) -> Option<usize> {
        self.count.filter(|_| form < Form::Uncounted)
    }

    /// What it takes in `form`, its own padding and the gap to the next in it.
    fn width(&self, form: Form, window: &mut Window, cx: &App) -> Pixels {
        // The tab's words are a size up from a bar's small text.
        let label = self.words(form).map(|label| words_width(&label, window, cx) * (0.875 / 0.75));
        let count = self.counted(form).map(|count| words_width(&count.to_string(), window, cx));
        let mark = px(14.);
        let parts = [self.icon.map(|_| mark), label, count, self.changed.then_some(px(7.)), self.refused.then_some(mark)];
        // 6 px between its parts, 10 px at either side, 2 px to the next.
        let drawn = parts.iter().flatten().count().max(1);
        parts.into_iter().flatten().fold(px(22. + 6. * (drawn - 1) as f32), |sum, part| sum + part)
    }
}

/// The fullest form of `tabs` that fits `room`.
fn fitting(tabs: &[SheetTab], room: Option<Pixels>, window: &mut Window, cx: &App) -> Form {
    let Some(room) = room else { return Form::Whole };
    [Form::Whole, Form::Short, Form::Uncounted]
        .into_iter()
        .find(|form| tabs.iter().fold(px(6.), |sum, tab| sum + tab.width(*form, window, cx)) <= room)
        .unwrap_or(Form::Icons)
}

type OnSelect = Rc<dyn Fn(usize, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct SheetTabs {
    id: SharedString,
    selected: usize,
    in_panel: bool,
    tabs: Vec<SheetTab>,
    on_select: OnSelect,
    add: Option<(SharedString, OnClick)>,
    /// The button's words and the filter it opens.
    filter: Option<(SharedString, Entity<PanelFilter>)>,
}

impl SheetTabs {
    /// Parts: `{id}-tab-{n}`, `{id}-add`, `{id}-filter`, `{id}-field`.
    pub fn new(id: impl Into<SharedString>, selected: usize, on_select: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        Self { id: id.into(), selected, in_panel: false, tabs: Vec::new(), on_select: Rc::new(on_select), add: None, filter: None }
    }

    /// What is in front (`what`, "columns") can be filtered: the button
    /// "Filter {what}" at the row's end, and `filter`'s field in the tabs'
    /// place while it is on. The owner observes `filter`, and opens it on ⌘F.
    pub fn filter(mut self, what: impl Into<SharedString>, filter: &Entity<PanelFilter>) -> Self {
        self.filter = Some((format!("Filter {}", what.into()).into(), filter.clone()));
        self
    }

    pub fn tab(mut self, tab: SheetTab) -> Self {
        self.tabs.push(tab);
        self
    }

    /// It is one of a panel's bars, from edge to edge, with the line under it
    /// that every bar has; else it stands on a page, over its sheet.
    pub fn in_panel(mut self) -> Self {
        self.in_panel = true;
        self
    }

    /// Adds a line to the sheet in front ("New index").
    pub fn add(mut self, label: impl Into<SharedString>, on_add: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.add = Some((label.into(), Rc::new(on_add)));
        self
    }
}

impl RenderOnce for SheetTabs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let (kept, room) = last_width(SharedString::from(format!("{id}-room")), window, cx);
        let form = fitting(&self.tabs, room, window, cx);
        let muted = cx.theme().muted_foreground;
        let border = cx.theme().border;
        let on_select = self.on_select;
        let tabs = self.tabs.into_iter().enumerate().map(|(n, tab)| {
            let part = |part: &str| SharedString::from(format!("{id}-{part}-{n}"));
            let said = SharedString::from(tab.said());
            let ink = tab.hue.map_or(muted, |hue| hue.color(cx));
            let content = h_flex()
                .id(part("tab"))
                .test_support()
                .gap_1p5()
                .items_center()
                .children(tab.icon.map(|icon| div().flex_none().text_color(ink).child(Icon::new(icon).xsmall())))
                .children(tab.words(form).map(|label| words(label).id("label")))
                .children(tab.counted(form).map(|count| words(count.to_string()).id("count").text_xs().text_color(muted)))
                .children(tab.changed.then(|| StatusDot::new(Tone::Warning).label("Changed").id(part("changed"))))
                .children(tab.refused.then(|| div().flex_none().text_color(Tone::Warning.fg(cx)).child(Icon::new(AppIcon::Warning).xsmall())));
            let tip = said.clone();
            Tab::new()
                .aria_label(said)
                .child(content)
                .when(form > Form::Whole, |tab| tab.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)))
        });
        let bar = TabBar::new(SharedString::from(format!("{id}-bar")))
            .segmented()
            .small()
            .selected_index(self.selected)
            .children(tabs.collect::<Vec<_>>())
            .on_click(move |n, window, cx| on_select(*n, window, cx));
        let add = self.add.map(|(label, on_add)| {
            let button = Button::new(SharedString::from(format!("{id}-add"))).ghost().small().icon(Icon::new(AppIcon::Add)).label(label);
            button.on_click(move |event, window, cx| on_add(event, window, cx))
        });
        let filtering = self.filter.as_ref().is_some_and(|(_, filter)| filter.read(cx).is_open(cx));
        let field = self.filter.as_ref().filter(|_| filtering).map(|(_, filter)| PanelFilterField::new(format!("{id}-field"), filter));
        let funnel = self.filter.map(|(said, filter)| {
            IconButton::in_bar(format!("{id}-filter"), AppIcon::Filter, said)
                .pressed(filtering)
                .shortcut(Box::new(FocusPanelFilter), None)
                .on_click(move |_, window, cx| filter.update(cx, |f, cx| if f.is_open(cx) { f.fold(window, cx) } else { f.show(window, cx) }))
        });
        h_flex()
            .id(id.clone())
            .test_support()
            .flex_none()
            .w_full()
            .h(crate::BAR_HEIGHT)
            .gap_2()
            .items_center()
            .when(self.in_panel, |row| row.px_2().border_b_1().border_color(border))
            .map(|row| match field {
                Some(field) => row.child(div().flex_1().min_w_0().child(field)),
                // As wide as its tabs, in all the room there is for them.
                None => row
                    .child(h_flex().flex_1().min_w_0().overflow_hidden().on_prepaint(keep_width(kept)).child(div().min_w_0().child(bar)))
                    .children(add.map(|add| div().flex_none().child(add))),
            })
            .children(funnel)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};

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
            let said: Vec<_> = window.find_all_by_role(gpui_kit::Role::Tab).iter().filter_map(|tab| tab.label().map(str::to_string)).collect();
            assert_eq!(said, ["Foreign keys, 2", "Indexes, 1, changed, will be refused"]);
            assert_eq!(window.find("keys").bounds().size.height, crate::BAR_HEIGHT);
        });
        harness::act(cx, window, |window, cx| window.click("keys-tab-1", cx));
        harness::act(cx, window, |window, cx| window.click("keys-add", cx));
        assert_eq!(*told.borrow(), [1, 99]);
    }

    /// The Filter button opens the field in the tabs' place, with the
    /// keyboard; it is pressed meanwhile, and a second press or Esc brings
    /// the tabs back with the field empty.
    #[gpui_kit::test]
    fn the_filter_takes_the_tabs_place(cx: &mut TestAppContext) {
        use gpui_kit::component::input::InputState;
        use gpui_kit::{AppContext as _, Entity};

        let made: Rc<RefCell<Option<Entity<PanelFilter>>>> = Rc::default();
        let kept = made.clone();
        let window = harness::mount_sized(cx, 400., 80., move |window, cx| {
            let filter = kept
                .borrow_mut()
                .get_or_insert_with(|| {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    cx.new(|cx| PanelFilter::new(input, window, cx))
                })
                .clone();
            places("p").filter("columns", &filter).into_any_element()
        });
        let pressed = |window: &Window| window.find("p-filter").selected() == Some(true) || window.find("p-filter").checked() == Some(true);
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("p-filter").label(), Some("Filter columns"), "told apart from the other filters");
            assert!(window.try_find("p-tab-0").is_some() && window.try_find("p-field").is_none());
            assert!(!pressed(window));
        });
        harness::act(cx, window, |window, cx| window.click("p-filter", cx));
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("p-tab-0").is_none(), "the field stands where the tabs stood");
            assert!(window.try_find("p-field").is_some() && pressed(window));
            assert_eq!(window.find("p").bounds().size.height, crate::BAR_HEIGHT);
        });
        harness::act(cx, window, |window, cx| window.input("abc", cx));
        harness::act(cx, window, |window, cx| window.click("p-filter", cx));
        harness::look(cx, window, |window, _| assert!(window.try_find("p-tab-0").is_some() && window.try_find("p-field").is_none()));
        let typed = cx.read(|cx| made.borrow().as_ref().map(|f| f.read(cx).input().read(cx).value().to_string()));
        assert_eq!(typed.as_deref(), Some(""), "every line is back");
        harness::act(cx, window, |window, cx| window.click("p-filter", cx));
        harness::act(cx, window, |window, cx| window.press("escape", cx));
        harness::look(cx, window, |window, _| assert!(window.try_find("p-tab-0").is_some()));
    }

    fn places(id: &'static str) -> SheetTabs {
        SheetTabs::new(id, 0, |_, _, _| {})
            .in_panel()
            .tab(SheetTab::place("Columns"))
            .tab(SheetTab::place("Keys & indexes").short("Keys").count(Some(5)))
            .tab(SheetTab::place("DDL"))
    }

    /// Wide, a panel's places are said in full; in the narrowest panel the
    /// short words stand in, every tab stays inside, and the names stay whole.
    #[gpui_kit::test]
    fn a_narrow_panel_cuts_no_place(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 700., 200., |_, _| {
            gpui_kit::component::v_flex()
                .child(div().w(px(390.)).child(places("wide")))
                .child(div().w(px(262.)).child(places("least")))
                .child(div().w(px(150.)).child(places("tiny")))
                .into_any_element()
        });
        for _ in 0..3 {
            harness::look(cx, window, |_, _| {});
        }
        harness::look(cx, window, |window, _| {
            let words = harness::labels(window);
            assert!(words.iter().any(|w| w == "Keys & indexes") && words.iter().any(|w| w == "Keys"), "{words:?}");
            for id in ["wide", "least"] {
                let row = window.find(SharedString::from(id)).bounds();
                assert_eq!(row.size.height, crate::BAR_HEIGHT);
                for n in 0..3 {
                    let tab = window.find(SharedString::from(format!("{id}-tab-{n}"))).bounds();
                    assert!(tab.left() >= row.left() && tab.right() <= row.right(), "{id} {n}: {tab:?} in {row:?}");
                }
            }
            let named = window.find_all_by_role(gpui_kit::Role::Tab).iter().filter(|tab| tab.label() == Some("Keys & indexes, 5")).count();
            assert_eq!(named, 3, "its name is whole in every form");
            assert!(words.iter().filter(|w| *w == "5").count() < 3, "the counts went in the tiny one: {words:?}");
        });
    }
}
