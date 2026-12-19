//! IconButton: an icon-only command whose label is required (its tooltip
//! and accessible name), canvas component IconButton. Wraps the kit's
//! Button. Where it sits decides its look, here and nowhere else:
//!
//! | Role | Where | Look |
//! | --- | --- | --- |
//! | [`IconButton::new`] | inside an entry or a line of text (the answer `{ }`) | ghost, xsmall (20 px) |
//! | [`IconButton::in_header`] | a page or header command on its own (Release) | outline, small (26 px) |
//! | [`IconButton::in_bar`] | a table tab's bars (phase 22, DS22 part 1) | ghost or primary, 24 px; the label slides out on hover or focus |

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _};
use gpui_kit::{
    Action, Anchor, AnyElement, App, ClickEvent, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, Task, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{CountBadge, OnClick, RevealLabel, Tone};
use crate::AppIcon;

/// Where the button sits; each fixes its variant and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Inline,
    Header,
    Bar,
    /// The narrow ▾ beside a bar button (Copy's "Copy as…").
    MenuPart,
}

/// What a bar button's menu holds, built when it opens.
type MenuItems = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

/// How long the pointer rests on a bar button before its label slides out
/// (DS22 decision 2), so sweeping along a bar doesn't ripple.
pub const REVEAL_INTENT: Duration = Duration::from_millis(120);

thread_local! {
    /// When a bar button's label was last out: a neighbour reached within
    /// the intent comes out at once.
    static LAST_OUT: Cell<Option<Instant>> = const { Cell::new(None) };
}

/// A bar button's hover state: the pointer is on it, its label is out, and
/// the pending intent.
#[derive(Default)]
struct Hover {
    on: bool,
    out: bool,
    intent: Option<Task<()>>,
}

#[derive(IntoElement)]
pub struct IconButton {
    id: SharedString,
    icon: AppIcon,
    label: SharedString,
    role: Role,
    tone: Tone,
    pressed: bool,
    expanded: Option<bool>,
    on_click: Option<OnClick>,
    focus: Option<gpui_kit::FocusHandle>,
    primary: bool,
    dot: bool,
    shortcut: Option<(Box<dyn Action>, Option<&'static str>)>,
    disabled: Option<SharedString>,
    count: Option<usize>,
    tip: Option<SharedString>,
    menu: Option<(Anchor, MenuItems)>,
    hue: Option<crate::Accent>,
}

impl IconButton {
    /// A command inside an entry or a line of text. `label` names what it
    /// does ("Exact answer"): the tooltip and what a screen reader says.
    pub fn new(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            icon,
            label: label.into(),
            role: Role::Inline,
            tone: Tone::Normal,
            pressed: false,
            expanded: None,
            on_click: None,
            focus: None,
            primary: false,
            dot: false,
            shortcut: None,
            disabled: None,
            count: None,
            tip: None,
            menu: None,
            hue: None,
        }
    }

    /// A bar button whose icon carries a kind hue (Open as query: the query
    /// tab's magenta), the same cue as the tab's own icon.
    pub fn hue(mut self, hue: crate::Accent) -> Self {
        self.hue = Some(hue);
        self
    }

    /// The narrow ▾ that sits hard against a bar button and opens its other
    /// forms (Copy's "Copy as…"): 16 × 24, a 12 px chevron, drawn 4 px
    /// into the bar's gap. Place it as the next item after its button.
    pub fn menu_part(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        items: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        Self { role: Role::MenuPart, ..Self::new(id, AppIcon::Expanded, label) }.dropdown_menu_with_anchor(Anchor::TopLeft, items)
    }

    /// A bar button that opens a menu (Export…), under its left edge; it
    /// reads as expanded while the menu is open.
    pub fn dropdown_menu(self, items: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static) -> Self {
        self.dropdown_menu_with_anchor(Anchor::TopLeft, items)
    }

    /// As [`Self::dropdown_menu`], at the given corner (the kit Button's
    /// signature).
    pub fn dropdown_menu_with_anchor(
        mut self,
        anchor: impl Into<Anchor>,
        items: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
    ) -> Self {
        self.menu = Some((anchor.into(), Rc::new(items)));
        self
    }

    /// A command in one of a table tab's bars (path row, query bar, paging
    /// line): a 24 px ghost square with a 14 px icon; its label ("Raw")
    /// slides out after the pointer rests on it, or with keyboard focus.
    pub fn in_bar(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { role: Role::Bar, ..Self::new(id, icon, label) }
    }

    /// The bar's primary action (Run): the accent fill.
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// The "not yet run" dot on the corner: the bar differs from what the
    /// grid shows. Its accessible name says so.
    pub fn dot(mut self, dot: bool) -> Self {
        self.dot = dot;
        self
    }

    /// The command's key, shown in the tooltip from its binding.
    pub fn shortcut(mut self, action: Box<dyn Action>, context: Option<&'static str>) -> Self {
        self.shortcut = Some((action, context));
        self
    }

    /// Not available, and why ("a view can't be edited"): faint, no label
    /// on hover; the tooltip says "Edit · a view can't be edited".
    pub fn disabled_because(mut self, why: impl Into<SharedString>) -> Self {
        self.disabled = Some(why.into());
        self
    }

    /// A count on its corner ([`CountBadge`]): none at 0, "99+" from 100.
    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// The tooltip, when it says more than the label ("Activity for this
    /// tab · 3 rows"); also what a screen reader says.
    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// A composite that shows the button only on hover or focus (EventRow)
    /// tracks its focus.
    pub(crate) fn track_focus(mut self, focus: &gpui_kit::FocusHandle) -> Self {
        self.focus = Some(focus.clone());
        self
    }

    /// A page or header command that stands on its own ("Release Shop from
    /// Claude Code").
    pub fn in_header(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { role: Role::Header, ..Self::new(id, icon, label) }
    }

    /// What the icon means (Danger for Release).
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }

    /// Shown pressed: what it opens is open.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self
    }

    /// It opens and closes something: whether that is open (aria-expanded).
    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = Some(expanded);
        self
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// A popover's trigger (ConfirmPopover): open shows it pressed.
impl gpui_kit::component::Selectable for IconButton {
    fn selected(self, selected: bool) -> Self {
        self.pressed(selected)
    }

    fn is_selected(&self) -> bool {
        self.pressed
    }
}

impl IconButton {
    /// The bar role: the button with its sliding label, the dot and the
    /// count laid over its corner.
    fn render_bar(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let id = self.id.clone();
        let hover = window.use_keyed_state(ElementId::NamedChild(std::sync::Arc::new(id.clone().into()), "hover".into()), cx, |_, _| Hover::default());
        let focus = self.focus.clone().unwrap_or_else(|| {
            window
                .use_keyed_state(ElementId::NamedChild(std::sync::Arc::new(id.clone().into()), "focus".into()), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone()
        });
        let enabled = self.disabled.is_none();
        let out = enabled && self.role == Role::Bar && (hover.read(cx).out || focus.is_focused(window));
        if out {
            LAST_OUT.with(|last| last.set(Some(Instant::now())));
        }
        // Words: "Run, not yet run"; "Edit · a view can't be edited".
        let tip: SharedString = match (&self.disabled, &self.tip) {
            (Some(why), _) => format!("{} · {why}", self.label).into(),
            (None, Some(tip)) => tip.clone(),
            (None, None) => self.label.clone(),
        };
        let name: SharedString = {
            let base = tip.replace(" · ", ", ");
            if self.dot { format!("{base}, not yet run").into() } else { base.into() }
        };
        let part = self.role == Role::MenuPart;
        // Sizes in rems of Jnana's 15 px: 24 px tall, 24 px square at rest.
        let button = Button::new(id.clone()).small().p_0().h(rems(24. / 15.));
        let button = if part {
            // The narrow ▾ (16 × 24, a 12 px chevron, 4 px into the gap): no
            // label slides out of it.
            let muted = cx.theme().muted_foreground;
            button
                .w(rems(16. / 15.))
                .min_w(rems(16. / 15.))
                .ml(rems(-4. / 15.))
                .child(Icon::new(self.icon).text_color(muted).with_size(rems(12. / 15.).to_pixels(window.rem_size())))
        } else {
            let reveal = RevealLabel::new(ElementId::Name(id.clone()), self.icon, self.label.clone()).out(out).strong(self.primary).hue(self.hue);
            button.min_w(rems(24. / 15.)).child(reveal)
        };
        let button = button
            .accessibility_label(name)
            .track_focus(&focus)
            .selected(self.pressed)
            .disabled(!enabled)
            .when(self.count.is_some(), |b| b.toggled(self.pressed))
            .when_some(self.expanded, |b, open| b.aria_expanded(open));
        let button = if self.primary { button.primary() } else { button.ghost() };
        let button = match self.shortcut {
            Some((action, context)) if enabled => button.tooltip_with_action(tip, action.as_ref(), context),
            _ => button.tooltip(tip),
        };
        // The hover intent listens on the wrapper, not the Button: the kit's
        // tooltip already holds the Button's one on_hover (GPUI allows one
        // per element).
        let hovered = hover.clone();
        let on_hover = move |on: &bool, window: &mut Window, cx: &mut App| {
            let on = *on;
            hovered.update(cx, |h, _| {
                h.on = on;
                if !on {
                    h.out = false;
                    h.intent = None;
                }
            });
            if on {
                // A neighbour's label was just out: this one comes at once.
                let recent = LAST_OUT.with(|last| last.get()).is_some_and(|at| at.elapsed() < REVEAL_INTENT);
                if recent {
                    hovered.update(cx, |h, _| h.out = true);
                } else {
                    let state = hovered.clone();
                    let wait = window.spawn(cx, async move |cx| {
                        cx.background_executor().timer(REVEAL_INTENT).await;
                        _ = cx.update(|window, cx| {
                            state.update(cx, |h, _| h.out = h.on);
                            window.refresh();
                        });
                    });
                    hovered.update(cx, |h, _| h.intent = Some(wait));
                }
            }
            window.refresh();
        };
        let button = match self.on_click {
            Some(f) => button.on_click(move |e, w, cx| f(e, w, cx)),
            None => button,
        };
        let button = match self.menu {
            Some((anchor, items)) => button.dropdown_menu_with_anchor(anchor, move |menu, window, cx| items(menu, window, cx)).into_any_element(),
            None => button.into_any_element(),
        };
        let theme = cx.theme();
        div()
            .id(SharedString::from(format!("{id}-hover")))
            .relative()
            .flex_none()
            // A flex row, so the button keeps its own size in any parent
            // (a block parent would stretch it).
            .flex()
            .items_center()
            .on_hover(on_hover)
            .child(button)
            .when(self.dot, |wrap| {
                // 7 px ochre, ringed in the bar's colour, 2 px past the corner.
                wrap.child(
                    div()
                        .absolute()
                        .top(rems(-2. / 15.))
                        .right(rems(-2. / 15.))
                        .size(rems(7. / 15.))
                        .rounded_full()
                        .bg(theme.warning)
                        .border_1()
                        .border_color(theme.background),
                )
            })
            .when_some(self.count.filter(|n| *n > 0), |wrap, n| wrap.child(CountBadge::new(n).owned_by(&id)))
            .into_any_element()
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if matches!(self.role, Role::Bar | Role::MenuPart) {
            return self.render_bar(window, cx);
        }
        let button = Button::new(self.id)
            .icon(Icon::new(self.icon).text_color(self.tone.fg(cx)))
            .tooltip(self.label.clone())
            .accessibility_label(self.label)
            .selected(self.pressed);
        let button = match self.role {
            Role::Header => button.outline().small(),
            Role::Inline | Role::Bar | Role::MenuPart => button.ghost().xsmall(),
        };
        button
            .when_some(self.focus, |b, focus| b.track_focus(&focus))
            .when_some(self.expanded, |b, open| b.aria_expanded(open))
            .when_some(self.on_click, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn its_label_names_it_and_a_click_reaches_it(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            IconButton::in_header("release", AppIcon::Release, "Release Shop from Claude Code")
                .tone(Tone::Danger)
                .on_click(move |_, _, _| seen.set(seen.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let b = window.find("release");
            assert_eq!(b.label(), Some("Release Shop from Claude Code"));
            assert_eq!(b.expanded(), None, "it opens nothing");
        });
        harness::act(cx, window, |window, cx| window.click("release", cx));
        assert_eq!(clicks.get(), 1);
    }

    #[gpui_kit::test]
    fn a_toggle_says_whether_it_is_open(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(IconButton::new("answer-open", AppIcon::Answer, "Exact answer").pressed(true).expanded(true))
                .child(IconButton::new("answer-shut", AppIcon::Answer, "Exact answer").expanded(false))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (open, shut) = (window.find("answer-open"), window.find("answer-shut"));
            // Pressed is the look of an open toggle; assistive technology
            // hears it as expanded (the kit's selected style isn't announced).
            assert_eq!((open.expanded(), shut.expanded()), (Some(true), Some(false)));
        });
    }

    /// DS22 part 1: a bar button is a 24 px square at rest; its name is the
    /// label, with what the dot means or why it is off; a click reaches it.
    #[gpui_kit::test]
    fn a_bar_button_is_a_square_that_names_itself(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            gpui_kit::div()
                .child(IconButton::in_bar("raw", AppIcon::RawText, "Raw").on_click(move |_, _, _| seen.set(seen.get() + 1)))
                .child(IconButton::in_bar("run", AppIcon::Run, "Run").primary().dot(true))
                .child(IconButton::in_bar("edit", AppIcon::Write, "Edit").disabled_because("a view can't be edited"))
                .child(IconButton::in_bar("activity", AppIcon::Activity, "Activity").tooltip("Activity for this tab · 3 rows").count(3).pressed(true))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let raw = window.find("raw");
            assert_eq!(raw.bounds().size.width, raw.bounds().size.height, "a square at rest");
            assert_eq!(raw.bounds().size.height, gpui_kit::px(24.));
            assert_eq!(raw.label(), Some("Raw"));
            assert_eq!(window.find("run").label(), Some("Run, not yet run"));
            assert_eq!(window.find("edit").label(), Some("Edit, a view can't be edited"));
            assert_eq!(window.find("activity").label(), Some("Activity for this tab, 3 rows"));
        });
        harness::act(cx, window, |window, cx| window.click("raw", cx));
        assert_eq!(clicks.get(), 1);
    }

    /// A count stays inside its button (phase 23 boards: on the 28 px line
    /// under a table tab's rows, a badge hung above the corner crossed the
    /// line's top border and was cut). One figure, two, and "99+".
    #[gpui_kit::test]
    fn a_count_stays_inside_its_button(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::h_flex()
                .gap(rems(8. / 15.))
                .child(IconButton::in_bar("one", AppIcon::Activity, "Activity").count(3))
                .child(IconButton::in_bar("two", AppIcon::Activity, "Activity").count(42))
                .child(IconButton::in_bar("many", AppIcon::Activity, "Activity").count(120).pressed(true))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for id in ["one", "two", "many"] {
                let button = window.find(id).bounds();
                let badge = window.find(SharedString::from(format!("{id}-count"))).bounds();
                assert!(badge.size.width > gpui_kit::px(0.) && badge.size.height > gpui_kit::px(0.), "{id}: the badge is drawn");
                assert!(
                    badge.top() >= button.top() && badge.right() <= button.right() && badge.left() >= button.left() && badge.bottom() <= button.bottom(),
                    "{id}: the badge {badge:?} stays inside its button {button:?}"
                );
            }
        });
    }

    /// Copy and its ▾: the ▾ is the narrow 16 × 24 part drawn 4 px into
    /// the bar's gap, named for what it opens; a click opens its menu.
    #[gpui_kit::test]
    fn the_menu_part_is_narrow_and_opens_its_menu(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::h_flex()
                .gap(rems(8. / 15.))
                .child(IconButton::in_bar("copy", AppIcon::Copy, "Copy"))
                .child(IconButton::menu_part("copy-as", "Copy as…", |menu, _, _| menu.label("As CSV")))
                .child(IconButton::in_bar("export", AppIcon::Export, "Export…").dropdown_menu(|menu, _, _| menu.label("CSV file")))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (copy, part) = (window.find("copy").bounds(), window.find("copy-as").bounds());
            assert_eq!((part.size.width, part.size.height), (gpui_kit::px(16.), gpui_kit::px(24.)));
            assert_eq!(part.origin.x - (copy.origin.x + copy.size.width), gpui_kit::px(4.), "4 px closer than the 8 px gap");
            assert_eq!(window.find("copy-as").label(), Some("Copy as…"));
        });
        harness::act(cx, window, |window, cx| window.click("copy-as", cx));
        harness::look(cx, window, |window, _| {
            use gpui_kit::test::TestQueryExt as _;
            assert!(window.try_find_by_label("As CSV").is_some() || harness::labels(window).iter().any(|l| l == "As CSV"), "the menu is open");
        });
    }

    /// The role decides the size: inline fits a 20 px line, a header
    /// command is the 26 px control.
    #[gpui_kit::test]
    fn where_it_sits_decides_its_size(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(IconButton::new("inline", AppIcon::Answer, "Exact answer"))
                .child(IconButton::in_header("header", AppIcon::Release, "Release"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (inline, header) = (window.find("inline").bounds().size, window.find("header").bounds().size);
            assert!(inline.height < header.height, "inline {inline:?} is smaller than header {header:?}");
            assert_eq!(inline.width, inline.height, "square");
            assert_eq!(header.width, header.height, "square");
        });
    }
}
