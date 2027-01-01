//! IconButton: an icon command whose label is required (its tooltip and
//! accessible name; drawn beside the icon in the labelled role), canvas
//! component IconButton. Wraps the kit's Button. Where it sits decides its
//! look, here and nowhere else. Not here: a button of words alone
//! (`LinkButton`), a form's Save and Cancel, or the kit's `Button` restyled
//! by a screen.
//!
//! | Role | Where | Look |
//! | --- | --- | --- |
//! | [`IconButton::new`] | inside an entry or a line of text (the answer `{ }`) | ghost, xsmall (20 px) |
//! | [`IconButton::in_header`] | a page or header command on its own (Release) | outline, small (26 px) |
//! | [`IconButton::in_bar`] | a bar (a table tab's, a schema tab's, a panel's head) | ghost or primary, a 24 px square that never changes size, wider only for a `count` beside its icon; the label is its tooltip and name |
//! | [`IconButton::in_title_bar`] | the title bar's row (sidebar, back and forward, "+", tab list, ⋯, Table details, Preferences) | as `in_bar`, at the row's optical size |
//! | [`IconButton::labelled`] | a toolbar or panel command that shows its words (Copy all, Add row, Explain) | ghost or primary, 24 px tall, icon and label always shown (phase 24, toolbar board) |
//! | [`IconButton::in_rail`] | the activity rail | ghost, 36 px square, 20 px icon |
//!
//! Every role takes the same meanings: `tone`, `pressed` (selected or
//! toggled), `disabled_because`, `tooltip`, `shortcut`, a menu with
//! `dropdown_menu` and `on_menu_open_change`, and, for the inline role,
//! `reveal_on_hover` (the button shows only while its row is hovered or
//! while it is pressed, e.g. its menu is open).
//!
//! More meanings (phase 24, board "toolbar-buttons-more"):
//! - `loading`: a spinner takes the icon's place and the button ignores clicks
//!   until it is false again (a refresh that is reading);
//! - `tooltip_lines`: a tooltip with a title and lines under it, drawn here;
//!   the accessible name stays plain words (`named`, or the label);
//! - `named`: what a screen reader says, when it is not the tooltip;
//! - `keep_focus_in_place`: the Tab key passes it by (a button inside a list
//!   that holds the keyboard focus);
//! - `outline`: the labelled role as a bordered command rather than a ghost
//!   one (Find local databases on a first run);
//! - `badge`: a short word of news after the label ("2 changed"), in the
//!   warning tone;
//! - `under_way`: a short progress bar after the words of a labelled button
//!   (an update downloading): a share done, or sliding when unknown;
//! - `pressed` also tells assistive technology that the button is a toggle
//!   (Word wrap on or off), unless the button opens a menu or reports
//!   `expanded`, where pressed only means "open".
//!
//! [`IconButton::row_end`] (board "close-connection") is the one command at a
//! list row's end (✕ Close Shop): a 24 px ghost square, its icon quiet at
//! rest and in full ink under the pointer or with the keyboard on it, its
//! label its tooltip and name. [`IconButton::reached_by`] draws it in either
//! state for a board, which has no pointer or keyboard; a screen never calls
//! it.

use std::rc::Rc;

use gpui_kit::component::button::{Button, ButtonCustomVariant, ButtonVariants as _};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Selectable as _, Sizable as _, Size, v_flex};
use gpui_kit::{
    Action, Anchor, AnyElement, App, ClickEvent, Context, ElementId, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce,
    SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{CountBadge, OnClick, ProgressBar, Tone, busy, words};
use crate::{AppIcon, BrandMark, PopupTrigger as _};

/// Where the button sits; each fixes its variant and size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Role {
    Inline,
    Header,
    Bar,
    /// Icon and words, always shown.
    Labelled,
    /// The activity rail's 36 px square.
    Rail,
    /// The narrow ▾ beside a bar button (Copy's "Copy as…").
    MenuPart,
    /// The one command at a list row's end.
    RowEnd,
}

/// What has reached a button that a board draws in a fixed state.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// The pointer is on it.
    Pointer,
    /// The keyboard is on it.
    Keyboard,
}

/// What a bar button's menu holds, built when it opens.
type MenuItems = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;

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
    /// The kind a bar's second primary action acts on.
    primary_on: Option<crate::Accent>,
    dot: bool,
    dot_says: Option<SharedString>,
    shortcut: Option<(Box<dyn Action>, Option<&'static str>)>,
    disabled: Option<SharedString>,
    count: Option<usize>,
    tip: Option<SharedString>,
    menu: Option<(Anchor, MenuItems)>,
    reveal: Option<SharedString>,
    on_menu_open_change: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    loading: bool,
    named: Option<SharedString>,
    tip_lines: Option<(SharedString, Vec<SharedString>)>,
    keep_focus: bool,
    outlined: bool,
    badge: Option<SharedString>,
    under_way: Option<Option<f32>>,
    /// `pressed` was called (not the popover's `selected`): the button is a
    /// toggle and says so.
    toggle: bool,
    /// In the title bar's row, beside the tabs' kind icons.
    title_bar: bool,
    /// Drawn in place of the icon (the rail only).
    mark: Option<BrandMark>,
    /// A board's fixed hover or focus state.
    reached: Option<Reach>,
    /// It opens a menu or a popover.
    opens: bool,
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
            primary_on: None,
            dot: false,
            dot_says: None,
            shortcut: None,
            disabled: None,
            count: None,
            tip: None,
            menu: None,
            reveal: None,
            on_menu_open_change: None,
            loading: false,
            named: None,
            tip_lines: None,
            keep_focus: false,
            outlined: false,
            badge: None,
            under_way: None,
            toggle: false,
            title_bar: false,
            mark: None,
            reached: None,
            opens: false,
        }
    }

    /// The one command at a list row's end (close this connection): 24 px,
    /// quiet until the pointer or the keyboard reaches it.
    pub fn row_end(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { role: Role::RowEnd, ..Self::new(id, icon, label) }
    }

    /// The row-end role drawn as it looks under the pointer or with the
    /// keyboard on it, for a board's fixed state. The size does not change.
    pub fn reached_by(mut self, reach: Reach) -> Self {
        self.reached = Some(reach);
        self
    }

    /// A command that shows its words beside the icon (Copy all, Add row,
    /// Explain): 24 px tall, the label always drawn. `tooltip` is optional
    /// here, since the label already says what it does.
    pub fn labelled(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { role: Role::Labelled, ..Self::new(id, icon, label) }
    }

    /// A button of the activity rail: a 36 px square with an 18 px icon.
    /// `pressed` marks the view that is shown.
    pub fn in_rail(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { role: Role::Rail, ..Self::new(id, icon, label) }
    }

    /// The rail button that holds the Jnana mark itself in place of an icon
    /// (About Jnana, first in the rail): the same 36 px square.
    pub fn brand_in_rail(id: impl Into<SharedString>, label: impl Into<SharedString>, mark: BrandMark) -> Self {
        Self { mark: Some(mark), ..Self::in_rail(id, AppIcon::Brand, label) }
    }

    /// Shown only while the row that holds it is hovered (the row's
    /// `group` name), or while it is pressed (its menu is open). For the
    /// inline role.
    pub fn reveal_on_hover(mut self, group: impl Into<SharedString>) -> Self {
        self.reveal = Some(group.into());
        self
    }

    /// Called when this button's menu opens or closes, with the new state:
    /// the owner keeps it to show the button pressed while the menu is open.
    pub fn on_menu_open_change(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_menu_open_change = Some(Rc::new(handler));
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
        self.opens = true;
        self
    }

    /// A command in a bar (a table tab's, a schema tab's, a panel's head): a
    /// 24 px ghost square with a 14 px icon that never changes size, so it
    /// moves no neighbour. Its label ("Raw") is its tooltip and accessible
    /// name. A tone is the icon's ink (Copy just after it copied).
    pub fn in_bar(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { role: Role::Bar, ..Self::new(id, icon, label) }
    }

    /// A command in the title bar's row: as [`Self::in_bar`], its glyph
    /// at the optical size the tabs' kind icons have beside it.
    pub fn in_title_bar(id: impl Into<SharedString>, icon: AppIcon, label: impl Into<SharedString>) -> Self {
        Self { title_bar: true, ..Self::in_bar(id, icon, label) }
    }

    /// The bar's primary action (Run): the accent fill.
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    /// A bar's second primary action, filled in the hue of the kind it acts
    /// on (Run file beside Run: a file's), so that the two tell apart.
    pub fn primary_on(mut self, kind: crate::Accent) -> Self {
        self.primary_on = Some(kind);
        self
    }

    /// The "not yet run" dot on the corner: the bar differs from what the
    /// grid shows. Its accessible name says so.
    pub fn dot(mut self, dot: bool) -> Self {
        self.dot = dot;
        self
    }

    /// What the dot says where "not yet run" would not be true ("the last
    /// run failed").
    pub fn dot_says(mut self, said: impl Into<SharedString>) -> Self {
        self.dot_says = Some(said.into());
        self
    }

    /// The command's key, shown in the tooltip from its binding.
    pub fn shortcut(mut self, action: Box<dyn Action>, context: Option<&'static str>) -> Self {
        self.shortcut = Some((action, context));
        self
    }

    /// Not available, and why ("a view can't be edited"): faint; the tooltip
    /// says "Edit · a view can't be edited".
    pub fn disabled_because(mut self, why: impl Into<SharedString>) -> Self {
        self.disabled = Some(why.into());
        self
    }

    /// As [`Self::disabled_because`] when there is a reason, nothing when
    /// there is none: for a button that is only sometimes unavailable.
    pub fn maybe_disabled_because(mut self, why: Option<impl Into<SharedString>>) -> Self {
        self.disabled = why.map(Into::into);
        self
    }

    /// A count ([`CountBadge`]), after a bar button's icon or a labelled one's
    /// words: none at 0, "99+" from 100.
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

    /// For who moves the keyboard to this button: a composite that shows it
    /// only on hover or focus (EventRow), or a screen that gives the keyboard
    /// back to it when what it opened closes (the table's Filter).
    pub fn track_focus(mut self, focus: &gpui_kit::FocusHandle) -> Self {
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

    /// Shown pressed: what it opens is open, or the toggle is on. A button
    /// without a menu or `expanded` also tells assistive technology that it
    /// is a toggle, and whether it is on.
    pub fn pressed(mut self, pressed: bool) -> Self {
        self.pressed = pressed;
        self.toggle = true;
        self
    }

    /// Working: a spinner takes the icon's place and a click does nothing
    /// until it is false again (Refresh while the details are read).
    pub fn loading(mut self, loading: bool) -> Self {
        self.loading = loading;
        self
    }

    /// What assistive technology says, when that is not the tooltip ("Word
    /// wrap" while the tooltip says "Stop wrapping long lines").
    pub fn named(mut self, name: impl Into<SharedString>) -> Self {
        self.named = Some(name.into());
        self
    }

    /// A tooltip with a title and lines under it (why a command is off, and
    /// what to do). Drawn here; it replaces `tooltip` and, in the non-bar
    /// roles, the key line of `shortcut`. The name stays plain words:
    /// [`Self::named`], or the label.
    pub fn tooltip_lines(mut self, title: impl Into<SharedString>, lines: impl IntoIterator<Item = SharedString>) -> Self {
        self.tip_lines = Some((title.into(), lines.into_iter().collect()));
        self
    }

    /// Tab passes it by: the keyboard stays where it was (a command inside a
    /// list or an input's row that holds the focus). A click still works.
    pub fn keep_focus_in_place(mut self) -> Self {
        self.keep_focus = true;
        self
    }

    /// The labelled role as a bordered command rather than a quiet one
    /// (Find local databases when it is the first thing to do). The other
    /// roles ignore it; the header role is already outlined.
    pub fn outline(mut self) -> Self {
        self.outlined = true;
        self
    }

    /// A short word of news after the label ("2 changed"), in the warning
    /// tone. For the inline and labelled roles.
    pub fn badge(mut self, text: impl Into<SharedString>) -> Self {
        self.badge = Some(text.into());
        self
    }

    /// What it stands for is under way: a short bar after the words, filled
    /// to `fraction` (0 to 1), or sliding when that is unknown. For the
    /// labelled role.
    pub fn under_way(mut self, fraction: Option<f32>) -> Self {
        self.under_way = Some(fraction);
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
    fn selected(mut self, selected: bool) -> Self {
        // Open, not on: the popover's trigger is no toggle.
        self.pressed = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.pressed
    }

    /// Only a popover calls this, on its trigger, open or not.
    fn open(mut self, open: bool) -> Self {
        self.opens = true;
        self.selected(open)
    }
}

/// The kit's button with this one's click; one that only opens something has
/// none of its own, and still can be pressed by a screen reader.
fn clicked(button: Button, on_click: Option<OnClick>, opens: bool) -> Button {
    match on_click {
        Some(f) => button.on_click(move |e, w, cx| f(e, w, cx)),
        None if opens => button.opens_a_popup(),
        None => button,
    }
}

impl IconButton {
    /// The bar role: the button, with the dot laid over its corner.
    fn render_bar(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let id = self.id.clone();
        let enabled = self.disabled.is_none();
        // Words: "Run, not yet run"; "Edit · a view can't be edited".
        let tip: SharedString = match (&self.disabled, &self.tip) {
            (Some(why), _) => format!("{} · {why}", self.label).into(),
            (None, Some(tip)) => tip.clone(),
            (None, None) => self.label.clone(),
        };
        let name: SharedString = {
            let base = self.named.as_ref().map_or_else(|| tip.replace(" · ", ", "), |n| n.to_string());
            if self.dot { format!("{base}, {}", self.dot_says.as_deref().unwrap_or("not yet run")).into() } else { base.into() }
        };
        let part = self.role == Role::MenuPart;
        // Sizes in rems of Jnana's 15 px: a 24 px square.
        let button = Button::new(id.clone()).small().p_0().h(rems(24. / 15.));
        let button = if part {
            // The narrow ▾ (16 × 24, a 12 px chevron, 4 px into the gap).
            let muted = cx.theme().muted_foreground;
            button
                .w(rems(16. / 15.))
                .min_w(rems(16. / 15.))
                .ml(rems(-4. / 15.))
                .child(Icon::new(self.icon).text_color(muted).with_size(rems(12. / 15.).to_pixels(window.rem_size())))
        } else if self.loading {
            // Working: a spinner takes the icon's place, the button is dimmed
            // and ignores clicks.
            busy(button.w(rems(24. / 15.)).min_w(rems(24. / 15.)), None, Size::Small, !enabled)
        } else {
            // The icon and nothing else, in the same square whatever happens
            // to it: a tone (just copied) is its ink. In the title bar it has
            // the size of the tabs' icons.
            let glyph = if self.title_bar { crate::bar_glyph_size(self.icon) } else { rems(14. / 15.).to_pixels(window.rem_size()) };
            let icon = Icon::new(self.icon).with_size(glyph);
            let icon = match self.tone {
                Tone::Normal => icon,
                tone => icon.text_color(tone.fg(cx)),
            };
            let icon = div().id(SharedString::from(format!("{id}-glyph"))).test_support().flex_none().child(icon);
            button.w(rems(24. / 15.)).min_w(rems(24. / 15.)).child(icon)
        };
        // A count takes its own room: over the icon it hid it.
        let button = match self.count.filter(|n| *n > 0) {
            Some(n) => button.w_auto().px(rems(4. / 15.)).child(CountBadge::new(n).owned_by(&id)),
            None => button,
        };
        let button = button
            .accessibility_label(name)
            .when_some(self.focus, |b, focus| b.track_focus(&focus))
            .selected(self.pressed)
            .disabled(!enabled)
            .when(self.count.is_some() || (self.toggle && self.menu.is_none() && self.expanded.is_none()), |b| b.toggled(self.pressed))
            .when_some(self.expanded, |b, open| b.aria_expanded(open));
        let button = match self.primary_on {
            Some(kind) => {
                let theme = cx.theme();
                let fill = kind.color(cx);
                // The dark theme's hues are light, so their ink is dark; by
                // day it is the white of the other state fills (the fill is
                // the kind's hue, not the accent).
                let ink = if theme.is_dark() { theme.background } else { theme.danger_foreground };
                let look = ButtonCustomVariant::new(cx).color(fill).foreground(ink).hover(fill.opacity(0.9)).active(fill.opacity(0.8));
                // The kit rests a custom look at a tint, which reads as off.
                button.custom(look).when(enabled, |b| b.bg(fill))
            }
            None if self.primary => button.primary(),
            None => button.ghost(),
        };
        let button = match self.shortcut {
            Some((action, context)) if enabled => button.tooltip_with_action(tip, action.as_ref(), context),
            _ => button.tooltip(tip),
        };
        // A working button takes no press: no click and no menu.
        let loading = self.loading;
        let button = if loading { button } else { clicked(button, self.on_click, self.opens) };
        let button = match self.menu.filter(|_| !loading) {
            Some((anchor, items)) => {
                let popover = button.dropdown_menu_with_anchor(anchor, move |menu, window, cx| items(menu, window, cx));
                match self.on_menu_open_change {
                    Some(f) => popover.on_open_change(move |open, w, cx| f(*open, w, cx)).into_any_element(),
                    None => popover.into_any_element(),
                }
            }
            None => button.into_any_element(),
        };
        let theme = cx.theme();
        div()
            .relative()
            .flex_none()
            // A flex row, so the button keeps its own size in any parent
            // (a block parent would stretch it).
            .flex()
            .items_center()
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
            .into_any_element()
    }
}

impl IconButton {
    /// The row-end role. It keeps its own hover and focus, so that the icon
    /// takes full ink under either; the kit draws the real focus ring.
    fn render_row_end(self, window: &mut Window, cx: &mut App) -> AnyElement {
        let id = self.id.clone();
        let key = |part: &'static str| ElementId::NamedChild(std::sync::Arc::new(id.clone().into()), part.into());
        let over = window.use_keyed_state(key("over"), cx, |_, _| false);
        let focus = window.use_keyed_state(key("focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let reach = self.reached;
        let full = reach.is_some() || *over.read(cx) || focus.is_focused(window);
        let theme = cx.theme();
        let (radius, hover, ring) = (theme.radius, theme.secondary_hover, theme.ring);
        // A tone (a bin's danger) shows once it is reached, not in every row.
        let ink = if full { self.tone.fg(cx) } else { theme.muted_foreground };
        let button = Button::new(id.clone())
            .ghost()
            .small()
            .p_0()
            .w(rems(24. / 15.))
            .h(rems(24. / 15.))
            .icon(Icon::new(self.icon).text_color(ink))
            .accessibility_label(self.label.clone())
            .tooltip(self.label.clone())
            .track_focus(&focus);
        let button = clicked(button, self.on_click, self.opens);
        div()
            .id(SharedString::from(format!("{id}-over")))
            .relative()
            .flex()
            .flex_none()
            .rounded(radius)
            .when(reach == Some(Reach::Pointer), |d| d.bg(hover))
            .on_hover(move |on, window, cx| {
                over.update(cx, |o, _| *o = *on);
                window.refresh();
            })
            .child(button)
            .when(reach == Some(Reach::Keyboard), |d| {
                d.child(div().id(SharedString::from(format!("{id}-ring"))).test_support().absolute().inset_0().rounded(radius).border_1().border_color(ring))
            })
            .into_any_element()
    }
}

impl RenderOnce for IconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.role == Role::RowEnd {
            return self.render_row_end(window, cx);
        }
        if matches!(self.role, Role::Bar | Role::MenuPart) {
            return self.render_bar(window, cx);
        }
        let enabled = self.disabled.is_none();
        let (pressed, primary, role) = (self.pressed, self.primary, self.role);
        // Words: "Edit · a view can't be edited" as the tooltip, "Edit, a
        // view can't be edited" as the name.
        let tip: Option<SharedString> = match (&self.disabled, &self.tip) {
            (Some(why), _) => Some(format!("{} · {why}", self.label).into()),
            (None, Some(tip)) => Some(tip.clone()),
            // The words already say what it does; a key still needs its tooltip.
            (None, None) if role == Role::Labelled && self.shortcut.is_none() => None,
            (None, None) => Some(self.label.clone()),
        };
        let id = self.id.clone();
        // A title-and-lines tooltip is drawn by a wrapper below, so the
        // button carries none of its own; its name is plain words.
        let rich = self.tip_lines.clone();
        let derived = match &rich {
            Some(_) => match &self.disabled {
                Some(why) => format!("{}, {why}", self.label).into(),
                None => self.label.clone(),
            },
            None => tip.as_ref().map(|t| t.replace(" · ", ", ").into()).unwrap_or_else(|| self.label.clone()),
        };
        let name: SharedString = self.named.clone().unwrap_or(derived);
        let tip = if rich.is_some() { None } else { tip };
        // Inline and header keep the tone on the icon always; the others
        // only when it means something (the kit's own ink otherwise).
        let tinted = matches!(role, Role::Inline | Role::Header) || self.tone != Tone::Normal;
        let icon = Icon::new(self.icon).when(tinted, |i| i.text_color(self.tone.fg(cx)));
        let button = Button::new(id.clone());
        let loading = self.loading;
        let button = match self.mark {
            // Without the padding the kit gives a button with children: it
            // clips what doesn't fit, so a mark wider than the rest lost its sides.
            Some(mark) => button.px_0().child(mark),
            // A child too: the kit resizes a button's own icon to the
            // button's size (15 px here), whatever size it was given.
            None if role == Role::Rail => {
                let glyph = div().id(SharedString::from(format!("{id}-glyph"))).test_support().flex_none();
                button.px_0().child(glyph.child(icon.with_size(crate::RAIL_ICON)))
            }
            None if loading => {
                // With a child the kit would pad an icon-only button as one
                // with words.
                let button = match role {
                    Role::Inline => button.size_5().p_0(),
                    Role::Header => button.size_6().p_0(),
                    _ => button,
                };
                let words = (role == Role::Labelled).then(|| self.label.clone());
                busy(button, words, if role == Role::Inline { Size::XSmall } else { Size::Small }, !enabled)
            }
            None => button.icon(icon),
        };
        let button = button
            .accessibility_label(name)
            .selected(pressed)
            .disabled(!enabled)
            .tab_stop(!self.keep_focus);
        let announce = self.toggle && self.expanded.is_none() && self.menu.is_none();
        let button = button.when(announce, |b| b.toggled(pressed));
        let button = match role {
            Role::Header => button.outline().small(),
            Role::Labelled => {
                // The label is the kit's own; a tone colours the words too.
                let tone = self.tone;
                let b = button.small().h(rems(24. / 15.)).when(!loading, |b| b.label(self.label.clone()));
                let b = if primary {
                    b.primary()
                } else if self.outlined {
                    b.outline()
                } else {
                    b.ghost()
                };
                if tone != Tone::Normal { b.text_color(tone.fg(cx)) } else { b }
            }
            Role::Rail => button.ghost().w(crate::RAIL_BUTTON).h(crate::RAIL_BUTTON),
            Role::Inline | Role::Bar | Role::MenuPart | Role::RowEnd => button.ghost().xsmall(),
        };
        let button = match (tip, self.shortcut) {
            (Some(tip), Some((action, context))) if enabled => button.tooltip_with_action(tip, action.as_ref(), context),
            (Some(tip), _) => button.tooltip(tip),
            (None, _) => button,
        };
        let button = if loading { button } else { clicked(button, self.on_click, self.opens) };
        let button = button
            .when_some(self.focus, |b, focus| b.track_focus(&focus))
            .when_some(self.expanded, |b, open| b.aria_expanded(open))
            .when_some(self.reveal.filter(|_| !pressed), |b, group| b.opacity(0.).group_hover(group, |s| s.opacity(1.)));
        let button = match self.badge {
            Some(text) => {
                let news = words(text).id(SharedString::from(format!("{id}-badge"))).text_xs().text_color(Tone::Warning.fg(cx));
                button.child(news)
            }
            None => button,
        };
        let button = match self.count.filter(|n| *n > 0 && role == Role::Labelled) {
            Some(n) => button.child(CountBadge::new(n).owned_by(&id)),
            None => button,
        };
        let button = match self.under_way.filter(|_| role == Role::Labelled) {
            Some(fraction) => {
                let bar = ProgressBar::new(SharedString::from(format!("{id}-bar")), self.label.clone());
                let bar = match fraction {
                    Some(fraction) => bar.value(fraction),
                    None => bar,
                };
                button.child(div().flex_none().w(rems(48. / 15.)).child(bar))
            }
            None => button,
        };
        let element = match self.menu.filter(|_| !loading) {
            Some((anchor, items)) => {
                let popover = button.dropdown_menu_with_anchor(anchor, move |menu, window, cx| items(menu, window, cx));
                match self.on_menu_open_change {
                    Some(f) => popover.on_open_change(move |open, w, cx| f(*open, w, cx)).into_any_element(),
                    None => popover.into_any_element(),
                }
            }
            None => button.into_any_element(),
        };
        match rich {
            Some((title, lines)) => div()
                .id(SharedString::from(format!("{id}-tip")))
                .flex()
                .flex_none()
                .child(element)
                .tooltip(move |window, cx| {
                    let (title, lines, id) = (title.clone(), lines.clone(), id.clone());
                    Tooltip::element(move |_, cx| {
                        let muted = cx.theme().muted_foreground;
                        v_flex()
                            .w(rems(24.))
                            .gap_1()
                            .text_xs()
                            .child(words(title.clone()).id(SharedString::from(format!("{id}-tip-title"))).font_weight(gpui_kit::FontWeight::SEMIBOLD))
                            .children(lines.iter().enumerate().map(|(n, line)| {
                                words(line.clone()).id(SharedString::from(format!("{id}-tip-line-{n}"))).text_color(muted)
                            }))
                    })
                    .build(window, cx)
                })
                .into_any_element(),
            None => element,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_caller_can_give_it_the_keyboard(cx: &mut TestAppContext) {
        let focus = cx.update(|cx| cx.focus_handle());
        let held = focus.clone();
        let window = harness::mount(cx, move |_, _| IconButton::labelled("filter", AppIcon::Filter, "Filter").track_focus(&held).into_any_element());
        harness::look(cx, window, |window, cx| focus.focus(window, cx));
        harness::look(cx, window, |window, _| assert_eq!(window.find("filter").focused(), Some(true)));
    }

    #[gpui_kit::test]
    fn a_bar_button_keeps_its_size_when_hovered(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| IconButton::in_bar("prefs", AppIcon::Preferences, "Preferences").into_any_element());
        let rest = harness::look(cx, window, |window, _| window.find("prefs").bounds());
        harness::look(cx, window, |window, cx| window.hover("prefs", cx));
        cx.executor().advance_clock(std::time::Duration::from_secs(2));
        let after = harness::look(cx, window, |window, _| window.find("prefs").bounds());
        assert_eq!(rest.size, after.size, "no label slides out");
    }

    /// As drawn, not as asked for: the title bar's pictures reach as far as
    /// the tabs' icons beside them, in the same 24 px square.
    #[gpui_kit::test]
    fn the_title_bars_icons_are_drawn_at_the_tabs_size(cx: &mut TestAppContext) {
        let icons = [
            ("sidebar", AppIcon::Sidebar),
            ("details", AppIcon::Inspector),
            ("list", AppIcon::TabList),
            ("prefs", AppIcon::Preferences),
            ("back", AppIcon::Back),
            ("forward", AppIcon::Forward),
        ];
        let window = harness::mount(cx, move |_, _| {
            gpui_kit::div().children(icons.map(|(id, icon)| IconButton::in_title_bar(id, icon, id))).into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for (id, icon) in icons {
                let glyph = window.find(SharedString::from(format!("{id}-glyph"))).bounds().size.width;
                // Layout rounds a box to whole pixels.
                assert!((f32::from(glyph) - f32::from(crate::bar_glyph_size(icon))).abs() <= 0.5, "{id} is drawn at {glyph}");
                if !icon.is_sign() {
                    let extent = f32::from(glyph) * icon.ink() / 24.;
                    assert!((extent - f32::from(crate::TAB_ICON_EXTENT)).abs() < 0.5, "{id} reaches {extent}");
                }
                assert_eq!(window.find(id).bounds().size.width, rems(24. / 15.).to_pixels(window.rem_size()), "{id}'s square");
            }
        });
    }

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
                .child(IconButton::in_bar("run-file", AppIcon::RunScript, "Run file").primary_on(crate::Accent::TabQuery))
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
            assert_eq!(window.find("run-file").bounds().size, raw.bounds().size, "the second primary action too");
            assert_eq!(window.find("edit").label(), Some("Edit, a view can't be edited"));
            assert_eq!(window.find("activity").label(), Some("Activity for this tab, 3 rows"));
        });
        harness::act(cx, window, |window, cx| window.click("raw", cx));
        assert_eq!(clicks.get(), 1);
    }

    /// A count stays inside its button and clear of its icon (phase 23: one
    /// hung past the corner was cut; phase 42: one inside it hid the icon).
    /// One figure, two, and "99+"; at none the button keeps its square.
    #[gpui_kit::test]
    fn a_count_stands_beside_the_icon_inside_its_button(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::h_flex()
                .gap(rems(8. / 15.))
                .child(IconButton::in_bar("one", AppIcon::Activity, "Activity").count(3))
                .child(IconButton::in_bar("two", AppIcon::Activity, "Activity").count(42))
                .child(IconButton::in_bar("many", AppIcon::Activity, "Activity").count(120).pressed(true))
                .child(IconButton::in_bar("none", AppIcon::Activity, "Activity").count(0))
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
                let icon = window.find(SharedString::from(format!("{id}-glyph"))).bounds();
                assert!(icon.size.width > gpui_kit::px(0.) && icon.right() <= badge.left() && icon.left() >= button.left(), "{id}: {icon:?} beside {badge:?}");
                assert_eq!(button.size.height, gpui_kit::px(24.), "{id}");
            }
            assert_eq!(window.find("none").bounds().size, gpui_kit::size(gpui_kit::px(24.), gpui_kit::px(24.)));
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

    /// The toolbar roles: a labelled button is 24 px tall and says its
    /// words, a rail button is a 36 px square, a disabled one says why, a
    /// revealed one is drawn, and a click on a live one reaches its owner.
    #[gpui_kit::test]
    fn labelled_and_rail_buttons_have_one_size_each(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            gpui_kit::div()
                .child(IconButton::labelled("copy-all", AppIcon::Copy, "Copy all").on_click(move |_, _, _| seen.set(seen.get() + 1)))
                .child(IconButton::labelled("add-row", AppIcon::Add, "Add row").disabled_because("a view can't be edited"))
                .child(IconButton::in_rail("rail-query", AppIcon::Query, "Query").pressed(true))
                .child(IconButton::new("shown", AppIcon::Refresh, "Refresh").reveal_on_hover("row").pressed(true))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("copy-all").bounds().size.height, gpui_kit::px(24.));
            assert_eq!(window.find("add-row").bounds().size.height, gpui_kit::px(24.));
            assert_eq!(window.find("add-row").label(), Some("Add row, a view can't be edited"));
            let rail = window.find("rail-query").bounds().size;
            assert_eq!((rail.width, rail.height), (gpui_kit::px(36.), gpui_kit::px(36.)));
            let (glyph, button) = (window.find("rail-query-glyph").bounds(), window.find("rail-query").bounds());
            assert_eq!(glyph.size.width, crate::RAIL_ICON, "as drawn: the kit would make it 15 px");
            assert!((f32::from(glyph.center().x) - f32::from(button.center().x)).abs() < 0.6, "centred");
            // The kit's Button draws its words as plain text inside the button, not as a Label node; they are the button's name, and they make it wider than a square icon button.
            assert_eq!(window.find("copy-all").label(), Some("Copy all"), "its words are its name");
            assert!(window.find("copy-all").bounds().size.width > gpui_kit::px(24.), "its words are drawn beside the icon");
            assert!(window.find("shown").bounds().size.width > gpui_kit::px(0.), "a pressed hover-reveal button is drawn");
        });
        harness::act(cx, window, |window, cx| {
            window.click("add-row", cx);
            window.click("copy-all", cx);
        });
        assert_eq!(clicks.get(), 1);
    }

    /// The mark in the rail is whole at every size: the Button's own side
    /// padding would leave it a narrower box that cuts its sides off. The
    /// mark's edge strips are visible only where nothing cuts them.
    #[gpui_kit::test]
    fn the_mark_in_the_rail_is_not_cut_at_the_sides(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .children([24., 28., 32.].map(|h| {
                    IconButton::brand_in_rail(format!("about-{h}"), "About Jnana", BrandMark::new(format!("mark-{h}"), gpui_kit::px(h)))
                }))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for h in [24., 28., 32.] {
                let button = window.find(SharedString::from(format!("about-{h}"))).bounds();
                assert_eq!((button.size.width, button.size.height), (gpui_kit::px(36.), gpui_kit::px(36.)));
                let mark = window.find(SharedString::from(format!("mark-{h}"))).bounds();
                eprintln!("{h}: mark laid out {:?}", mark.size);
                assert_eq!(mark.size.height, gpui_kit::px(h));
                for side in ["left", "right"] {
                    assert!(window.find(SharedString::from(format!("mark-{h}-{side}-edge"))).visible(), "{h}: the {side} edge is cut off");
                }
            }
        });
    }

    /// An inline button can open a menu and tell its owner when it opens.
    #[gpui_kit::test]
    fn an_inline_button_opens_its_menu_and_says_so(cx: &mut TestAppContext) {
        let open = Rc::new(Cell::new(false));
        let seen = open.clone();
        let window = harness::mount(cx, move |_, _| {
            let seen = seen.clone();
            IconButton::new("row-more", AppIcon::More, "More actions")
                .dropdown_menu(|menu, _, _| menu.label("Open in a tab"))
                .on_menu_open_change(move |now, _, _| seen.set(now))
                .into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("row-more", cx));
        assert!(open.get(), "the owner is told the menu opened");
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

    /// A reading button ignores clicks until it is done; the same button
    /// not loading passes them on.
    #[gpui_kit::test]
    fn a_loading_button_ignores_clicks(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let (a, b) = (seen.clone(), seen.clone());
            gpui_kit::div()
                .child(IconButton::new("reading", AppIcon::Refresh, "Refresh").loading(true).on_click(move |_, _, _| a.set(a.get() + 10)))
                .child(IconButton::new("idle", AppIcon::Refresh, "Refresh").loading(false).on_click(move |_, _, _| b.set(b.get() + 1)))
                .into_any_element()
        });
        harness::act(cx, window, |window, cx| {
            window.click("reading", cx);
            window.click("idle", cx);
        });
        assert_eq!(clicks.get(), 1, "only the idle button was clicked through");
    }

    /// The bar role works the same: a reading bar button ignores clicks.
    #[gpui_kit::test]
    fn a_loading_bar_button_ignores_clicks(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let (a, b) = (seen.clone(), seen.clone());
            gpui_kit::div()
                .child(IconButton::in_bar("bar-reading", AppIcon::Refresh, "Refresh").loading(true).on_click(move |_, _, _| a.set(a.get() + 10)))
                .child(IconButton::in_bar("bar-idle", AppIcon::Refresh, "Refresh").on_click(move |_, _, _| b.set(b.get() + 1)))
                .into_any_element()
        });
        harness::act(cx, window, |window, cx| {
            window.click("bar-reading", cx);
            window.click("bar-idle", cx);
        });
        assert_eq!(clicks.get(), 1, "only the idle bar button was clicked through");
    }

    /// The name is plain words whatever the tooltip says: `named` wins, a
    /// title-and-lines tooltip leaves the label (or why it is off) as the
    /// name, and the bar role follows the same rule.
    #[gpui_kit::test]
    fn the_name_is_plain_words_apart_from_the_tooltip(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(IconButton::new("wrap", AppIcon::WordWrap, "Word wrap").tooltip("Stop wrapping long lines").named("Word wrap"))
                .child(IconButton::new("unnamed", AppIcon::WordWrap, "Word wrap").tooltip("Stop wrapping long lines"))
                .child(IconButton::labelled("cancel-off", AppIcon::Stop, "Cancel").tooltip_lines("Cancel isn't available", [SharedString::from("Shop can't stop statements.")]).disabled_because("unavailable"))
                .child(IconButton::labelled("settings", AppIcon::Settings, "Settings").tooltip_lines("Terminal settings for zsh", []).named("Terminal settings for zsh"))
                .child(IconButton::in_bar("raw", AppIcon::RawText, "Raw").tooltip("Show the raw text").named("Raw results"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("wrap").label(), Some("Word wrap"));
            assert_eq!(window.find("unnamed").label(), Some("Stop wrapping long lines"), "without `named` the tooltip is the name, as before");
            assert_eq!(window.find("cancel-off").label(), Some("Cancel, unavailable"));
            assert_eq!(window.find("settings").label(), Some("Terminal settings for zsh"));
            assert_eq!(window.find("raw").label(), Some("Raw results"));
        });
    }

    /// Board "close-connection": a row's end command is a 24 px square, and
    /// the states a board draws keep its size, name and click; only the
    /// keyboard's has a ring.
    #[gpui_kit::test]
    fn a_row_end_button_is_24px_in_every_state(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let (a, b, c) = (seen.clone(), seen.clone(), seen.clone());
            gpui_kit::component::h_flex()
                .child(IconButton::row_end("rest", AppIcon::Close, "Close Shop").on_click(move |_, _, _| a.set(a.get() + 1)))
                .child(IconButton::row_end("over", AppIcon::Close, "Close Shop").reached_by(Reach::Pointer).on_click(move |_, _, _| b.set(b.get() + 10)))
                .child(IconButton::row_end("keys", AppIcon::Close, "Close Shop").reached_by(Reach::Keyboard).on_click(move |_, _, _| c.set(c.get() + 100)))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let size = window.find("rest").bounds().size;
            assert_eq!((size.width, size.height), (gpui_kit::px(24.), gpui_kit::px(24.)));
            for id in ["rest", "over", "keys"] {
                assert_eq!(window.find(id).label(), Some("Close Shop"));
                assert_eq!(window.find(id).bounds().size, size, "{id}");
            }
            assert_eq!(window.find("keys-ring").bounds().size, size, "the ring is around the button");
        });
        harness::act(cx, window, |window, cx| {
            window.click("rest", cx);
            window.click("over", cx);
            window.click("keys", cx);
        });
        assert_eq!(clicks.get(), 111);
    }

    /// A pressed toggle tells assistive technology whether it is on; a button
    /// that opens a menu, reports `expanded` or is a popover's trigger is not
    /// a toggle, so pressed there says nothing extra.
    #[gpui_kit::test]
    fn pressed_says_whether_a_toggle_is_on(cx: &mut TestAppContext) {
        use gpui_kit::component::Selectable as _;
        let window = harness::mount(cx, |_, _| {
            gpui_kit::div()
                .child(IconButton::new("wrap-on", AppIcon::WordWrap, "Word wrap").pressed(true))
                .child(IconButton::new("wrap-off", AppIcon::WordWrap, "Word wrap").pressed(false))
                .child(IconButton::labelled("raw-on", AppIcon::RawText, "Raw").pressed(true))
                .child(IconButton::in_rail("rail-on", AppIcon::Sidebar, "Sidebar").pressed(true))
                .child(IconButton::new("menu-open", AppIcon::More, "More actions").pressed(true).dropdown_menu(|menu, _, _| menu.label("Open")))
                .child(IconButton::new("disclosure", AppIcon::Answer, "Exact answer").pressed(true).expanded(true))
                .child(IconButton::new("popover", AppIcon::Close, "Remove").selected(true))
                .child(IconButton::new("plain", AppIcon::Close, "Close"))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let on = |id: &'static str| window.find(id).checked();
            assert_eq!((on("wrap-on"), on("wrap-off")), (Some(true), Some(false)));
            assert_eq!((on("raw-on"), on("rail-on")), (Some(true), Some(true)));
            assert_eq!(on("menu-open"), None, "open is not on");
            assert_eq!(on("disclosure"), None, "it says expanded instead");
            assert_eq!(on("popover"), None);
            assert_eq!(on("plain"), None);
        });
    }

    /// A labelled button's count stands after its words, inside it, and none
    /// is drawn at 0.
    #[gpui_kit::test]
    fn a_labelled_button_counts_after_its_words(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            gpui_kit::component::h_flex()
                .child(IconButton::labelled("two", AppIcon::Filter, "Filter").count(2).named("Filter, 2 conditions"))
                .child(IconButton::labelled("none", AppIcon::Filter, "Filter").count(0))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (button, count) = (window.find("two").bounds(), window.find("two-count").bounds());
            assert!(count.size.width > gpui_kit::px(0.) && count.right() <= button.right() && count.left() > button.left(), "{count:?} in {button:?}");
            assert_eq!(window.find("two").label(), Some("Filter, 2 conditions"));
            assert!(window.try_find("none-count").is_none());
        });
    }

    /// The labelled role's extras: a badge after the words stays inside the
    /// button, an outlined one and one the Tab key passes by are still
    /// clickable, and the badge's words are in the tree.
    #[gpui_kit::test]
    fn work_under_way_draws_a_bar_inside_the_labelled_button(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 520., 200., |_, _| {
            gpui_kit::component::h_flex()
                .child(IconButton::labelled("get", AppIcon::Refresh, "Downloading 40%").under_way(Some(0.4)))
                .child(IconButton::labelled("check", AppIcon::Refresh, "Checking update").under_way(None))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            for (id, words) in [("get", "Downloading 40%"), ("check", "Checking update")] {
                let button = window.find(id).bounds();
                let bar = window.find(SharedString::from(format!("{id}-bar")));
                assert_eq!(bar.label(), Some(words));
                let bar = bar.bounds();
                assert!(bar.size.width > gpui_kit::px(0.) && bar.left() >= button.left() && bar.right() <= button.right(), "{bar:?} in {button:?}");
            }
        });
    }

    #[gpui_kit::test]
    fn a_labelled_button_can_carry_a_badge_and_be_outlined(cx: &mut TestAppContext) {
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let window = harness::mount_sized(cx, 520., 200., move |_, _| {
            let seen = seen.clone();
            gpui_kit::component::h_flex()
                .gap(rems(8. / 15.))
                .child(IconButton::labelled("settings", AppIcon::Settings, "Settings").badge("2 changed").pressed(false))
                .child(IconButton::new("settings-narrow", AppIcon::Settings, "Settings").badge("2 changed"))
                .child(IconButton::labelled("find-local", AppIcon::Search, "Find local databases").outline().on_click(move |_, _, _| seen.set(seen.get() + 1)))
                .child(IconButton::labelled("scan-again", AppIcon::Refresh, "Scan again").outline().keep_focus_in_place())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let button = window.find("settings").bounds();
            let badge = window.find("settings-badge").bounds();
            assert!(badge.size.width > gpui_kit::px(0.), "the badge is drawn");
            assert!(badge.left() >= button.left() && badge.right() <= button.right(), "the badge {badge:?} is inside {button:?}");
            assert!(window.find("settings-narrow-badge").bounds().size.width > gpui_kit::px(0.), "the icon-only form draws its badge too");
            assert_eq!(window.find("find-local").bounds().size.height, gpui_kit::px(24.));
            assert_eq!(window.find("scan-again").bounds().size.height, gpui_kit::px(24.));
            assert!(harness::labels(window).iter().any(|l| l == "2 changed"), "the badge's words are drawn");
        });
        harness::act(cx, window, |window, cx| window.click("find-local", cx));
        assert_eq!(clicks.get(), 1);
    }
}
