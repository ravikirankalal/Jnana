//! ActionCard: a titled card that says what is about to happen and offers it
//! (board "app-update", phase 26): a title, plain lines, what the action
//! would end (each named, with what happens to it), one link out, and at most
//! two buttons, the quiet one first. Two roles fix its width: a popover's
//! body and a confirmation dialog's. In a dialog the quiet button takes the
//! focus when the card appears, so Return never confirms by accident. A card
//! about Jnana itself can lead with its mark, large and centred above the
//! title, with everything under it centred too.
//!
//! Not here: a destructive command's own popover with its trigger
//! (`ConfirmPopover`), opening and closing the popover or dialog (the
//! screen), or a setting with its controls (`SettingRow`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::link::Link;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::BrandMark;
use crate::system::{OnClick, words};

/// Where the card sits.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Popover,
    Dialog,
}

/// One card.
#[derive(IntoElement)]
pub struct ActionCard {
    id: SharedString,
    place: Place,
    title: SharedString,
    app_mark: bool,
    lines: Vec<SharedString>,
    ends: Vec<(SharedString, SharedString)>,
    link: Option<(SharedString, SharedString)>,
    quiet: Option<(SharedString, Option<OnClick>)>,
    primary: Option<(SharedString, Option<OnClick>)>,
}

impl ActionCard {
    fn new(id: impl Into<SharedString>, place: Place, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), place, title: title.into(), app_mark: false, lines: Vec::new(), ends: Vec::new(), link: None, quiet: None, primary: None }
    }

    /// The body of a popover.
    pub fn popover(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self::new(id, Place::Popover, title)
    }

    /// The body of a confirmation dialog; `title` asks the question.
    pub fn dialog(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self::new(id, Place::Dialog, title)
    }

    /// Jnana's mark leading the card: it is about Jnana itself.
    pub fn app_mark(mut self) -> Self {
        self.app_mark = true;
        self
    }

    /// A plain sentence, in order.
    pub fn line(mut self, text: impl Into<SharedString>) -> Self {
        self.lines.push(text.into());
        self
    }

    /// Something the action would end or interrupt: what it is, and what
    /// happens to it.
    pub fn ends(mut self, what: impl Into<SharedString>, happens: impl Into<SharedString>) -> Self {
        self.ends.push((what.into(), happens.into()));
        self
    }

    /// One link to a web page.
    pub fn link(mut self, label: impl Into<SharedString>, url: impl Into<SharedString>) -> Self {
        self.link = Some((label.into(), url.into()));
        self
    }

    /// The button that changes nothing ("Later", "Cancel").
    pub fn quiet(mut self, label: impl Into<SharedString>) -> Self {
        self.quiet = Some((label.into(), None));
        self
    }

    /// The quiet button's click.
    pub fn on_quiet(mut self, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        if let Some((_, on)) = &mut self.quiet {
            *on = Some(std::rc::Rc::new(handler));
        }
        self
    }

    /// The button that does it, named by its verb.
    pub fn primary(mut self, label: impl Into<SharedString>) -> Self {
        self.primary = Some((label.into(), None));
        self
    }

    /// The primary button's click.
    pub fn on_primary(mut self, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        if let Some((_, on)) = &mut self.primary {
            *on = Some(std::rc::Rc::new(handler));
        }
        self
    }

    /// The id of a part: "{id}-quiet", "{id}-primary", "{id}-title",
    /// "{id}-mark".
    pub fn part(id: &str, part: &str) -> SharedString {
        format!("{id}-{part}").into()
    }
}

impl RenderOnce for ActionCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let focus = window.use_keyed_state(ActionCard::part(&id, "quiet-focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let shown = window.use_keyed_state(ActionCard::part(&id, "shown"), cx, |_, _| false);
        if self.place == Place::Dialog && !*shown.read(cx) {
            let focus = focus.clone();
            window.defer(cx, move |window, cx| focus.focus(window, cx));
            shown.update(cx, |shown, _| *shown = true);
        }
        let theme = cx.theme();
        let (muted, ink) = (theme.muted_foreground, theme.foreground);
        let part = |p: &str| ActionCard::part(&id, p);
        let lines = self.lines.into_iter().enumerate().map(|(i, text)| words(text).id(part(&format!("line-{i}"))).text_xs().text_color(muted));
        let ends = self.ends.into_iter().enumerate().map(|(i, (what, happens))| {
            h_flex()
                .items_start()
                .gap_2()
                .child(div().flex_none().mt(rems(0.4375)).size_1().rounded_full().bg(muted))
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .child(words(what).id(part(&format!("end-{i}"))).text_xs().text_color(ink))
                        .child(words(happens).id(part(&format!("end-{i}-happens"))).text_xs().text_color(muted)),
                )
        });
        let quiet = self.quiet.map(|(label, on)| {
            Button::new(part("quiet"))
                .outline()
                .small()
                .label(label)
                .track_focus(&focus)
                .when_some(on, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
        });
        let primary = self.primary.map(|(label, on)| {
            Button::new(part("primary")).primary().small().label(label).when_some(on, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
        });
        let link = self.link.map(|(label, url)| {
            Link::new(part("link")).href(url.to_string()).text_xs().child(words(label).id(part("link-words")))
        });
        let mark = self.app_mark.then(|| {
            let height = window.rem_size() * if self.place == Place::Dialog { 6. } else { 5. };
            div().id(part("mark")).test_support().flex_none().child(BrandMark::new(part("mark-glyph"), height))
        });
        let hero = self.app_mark;
        let title = words(self.title.clone())
            .id(part("title"))
            .font_weight(FontWeight::SEMIBOLD)
            .map(|t| if hero { t.text_base() } else { t.text_sm() });
        let heading = v_flex()
            .w_full()
            .gap_3()
            .when(hero, |h| h.items_center().text_center())
            .children(mark)
            .child(div().min_w_0().child(title));
        v_flex()
            .id(id.clone())
            .role(Role::Group)
            .aria_label(self.title.clone())
            .test_support()
            .flex_none()
            .map(|d| match self.place {
                Place::Popover => d.w(rems(19.)).p_3().gap_2(),
                Place::Dialog => d.w(rems(28.)).p_4().gap_3(),
            })
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_md()
            .child(heading)
            .children(lines.map(|line| div().w_full().when(hero, |d| d.flex().justify_center().text_center()).child(line)))
            .children(ends)
            .children(link.map(|l| h_flex().when(hero, |d| d.justify_center()).child(l)))
            .child(h_flex().w_full().map(|d| if hero { d.justify_center() } else { d.justify_end() }).gap_2().children(quiet).children(primary))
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

    #[gpui_kit::test]
    fn it_says_what_ends_and_each_button_does_its_own_thing(cx: &mut TestAppContext) {
        let (later, restart) = (Rc::new(Cell::new(0)), Rc::new(Cell::new(0)));
        let (l, r) = (later.clone(), restart.clone());
        let window = harness::mount(cx, move |_, _| {
            let (l, r) = (l.clone(), r.clone());
            ActionCard::dialog("card", "Restart to update?")
                .app_mark()
                .line("Jnana closes and opens again.")
                .ends("A statement is running", "The server may still finish it.")
                .quiet("Cancel")
                .on_quiet(move |_, _, _| l.set(l.get() + 1))
                .primary("Restart to update")
                .on_primary(move |_, _, _| r.set(r.get() + 1))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("card").label(), Some("Restart to update?"));
            let (mark, card) = (window.find("card-mark").bounds(), window.find("card").bounds());
            assert!(mark.size.width > gpui_kit::px(0.) && card.contains(&mark.center()), "the mark is drawn in the card");
            let said = harness::labels(window);
            assert_eq!(&said[..4], ["Restart to update?", "Jnana closes and opens again.", "A statement is running", "The server may still finish it."]);
        });
        harness::act(cx, window, |window, cx| window.click("card-quiet", cx));
        assert_eq!((later.get(), restart.get()), (1, 0));
        harness::act(cx, window, |window, cx| window.click("card-primary", cx));
        assert_eq!((later.get(), restart.get()), (1, 1));
    }
}
