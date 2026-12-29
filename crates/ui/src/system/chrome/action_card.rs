//! ActionCard: a titled card that says what is about to happen and offers it
//! (board "app-update", phase 26): a title, plain lines, what the action
//! would end (each named, with what happens to it), one link out, and at most
//! three buttons, the quiet one first, then another way to do it (`other`,
//! board "ssh-new-server": "Connect once"), then the primary. What the answer
//! rests on (a key's fingerprint, a command) is shown between the lines and
//! the buttons (`shows`). Two roles fix its width: a popover's
//! body and a confirmation dialog's. In a dialog the quiet button takes the
//! focus when the card appears, so Return never confirms by accident. A card
//! about Jnana itself can lead with its mark, large and centred above the
//! title, with everything under it centred too. A card that asks or tells
//! one thing leads with a `hero` glyph in the mark's place (board
//! "crash-reports"); a card can also hold a field, a row of `IconTiles` and
//! one quiet button that shows more.
//!
//! Not here: a destructive command's own popover with its trigger
//! (`ConfirmPopover`), opening and closing the popover or dialog (the
//! screen), or a setting with its controls (`SettingRow`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::link::Link;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div, prelude::FluentBuilder as _, rems,
};

use crate::system::{Answers, IconTiles, OnClick, ProgressBar, Tone, busy, words};
use crate::{AppIcon, BrandMark};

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
    hero: Option<(AppIcon, Tone)>,
    shows: Vec<AnyElement>,
    field: Option<AnyElement>,
    tiles: Option<IconTiles>,
    more: Option<(SharedString, Option<OnClick>)>,
    lines: Vec<SharedString>,
    ends: Vec<(SharedString, SharedString)>,
    link: Option<(SharedString, SharedString)>,
    quiet: Option<(SharedString, Option<OnClick>)>,
    other: Option<(SharedString, Option<OnClick>)>,
    primary: Option<(SharedString, Option<OnClick>)>,
    ready: bool,
    working: bool,
    progress: Option<Option<f32>>,
}

impl ActionCard {
    fn new(id: impl Into<SharedString>, place: Place, title: impl Into<SharedString>) -> Self {
        let (id, title) = (id.into(), title.into());
        let (lines, ends) = (Vec::new(), Vec::new());
        Self { id, place, title, app_mark: false, hero: None, shows: Vec::new(), field: None, tiles: None, more: None, lines, ends, link: None, quiet: None, other: None, primary: None, ready: true, working: false, progress: None }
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

    /// A large glyph saying what the card is about, over a centred title.
    pub fn hero(mut self, icon: AppIcon, tone: Tone) -> Self {
        self.hero = Some((icon, tone));
        self
    }

    /// What the answer rests on, to read and not to fill in (facts, a
    /// fingerprint, a command), in order under the lines. The quiet button
    /// keeps the focus.
    pub fn shows(mut self, content: impl IntoElement) -> Self {
        self.shows.push(content.into_any_element());
        self
    }

    /// What the user fills in, under the lines.
    pub fn field(mut self, field: impl IntoElement) -> Self {
        self.field = Some(field.into_any_element());
        self
    }

    /// Things named by glyph, under the field.
    pub fn tiles(mut self, tiles: IconTiles) -> Self {
        self.tiles = Some(tiles);
        self
    }

    /// A quiet button that shows more, without answering the card.
    pub fn more(mut self, label: impl Into<SharedString>) -> Self {
        self.more = Some((label.into(), None));
        self
    }

    /// The more button's click.
    pub fn on_more(mut self, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        if let Some((_, on)) = &mut self.more {
            *on = Some(std::rc::Rc::new(handler));
        }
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

    /// Another way to do it, beside the primary ("Connect once").
    pub fn other(mut self, label: impl Into<SharedString>) -> Self {
        self.other = Some((label.into(), None));
        self
    }

    /// The other button's click.
    pub fn on_other(mut self, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        if let Some((_, on)) = &mut self.other {
            *on = Some(std::rc::Rc::new(handler));
        }
        self
    }

    /// The button that does it, named by its verb.
    pub fn primary(mut self, label: impl Into<SharedString>) -> Self {
        self.primary = Some((label.into(), None));
        self
    }

    /// Whether the primary action can be taken yet (something to send).
    pub fn ready(mut self, ready: bool) -> Self {
        self.ready = ready;
        self
    }

    /// The primary action is under way: it spins and takes no click.
    pub fn working(mut self, working: bool) -> Self {
        self.working = working;
        self
    }

    /// What the card is about is under way: a bar under the title, filled
    /// to `fraction` (0 to 1), or sliding when that is unknown.
    pub fn progress(mut self, fraction: Option<f32>) -> Self {
        self.progress = Some(fraction);
        self
    }

    /// The primary button's click.
    pub fn on_primary(mut self, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        if let Some((_, on)) = &mut self.primary {
            *on = Some(std::rc::Rc::new(handler));
        }
        self
    }

    /// The id of a part: "{id}-quiet", "{id}-other", "{id}-primary", "{id}-title",
    /// "{id}-mark", "{id}-hero", "{id}-more".
    pub fn part(id: &str, part: &str) -> SharedString {
        format!("{id}-{part}").into()
    }
}

impl RenderOnce for ActionCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id;
        let focus = window.use_keyed_state(ActionCard::part(&id, "quiet-focus"), cx, |_, cx| cx.focus_handle()).read(cx).clone();
        let shown = window.use_keyed_state(ActionCard::part(&id, "shown"), cx, |_, _| false);
        // A card with something to fill in leaves the focus to its owner.
        if self.place == Place::Dialog && self.field.is_none() && !*shown.read(cx) {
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
        let other = self.other.map(|(label, on)| {
            Button::new(part("other")).outline().small().label(label).disabled(self.working).when_some(on, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
        });
        let (off, working) = (!self.ready, self.working);
        let primary = self.primary.map(|(label, on)| {
            let button = Button::new(part("primary")).primary().small().accessibility_label(label.clone()).disabled(off || working);
            if working {
                busy(button, Some(label), Size::Small, true)
            } else {
                button.label(label).when_some(on, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
            }
        });
        let link = self.link.map(|(label, url)| {
            Link::new(part("link")).href(url.to_string()).text_xs().child(words(label).id(part("link-words")))
        });
        let size = if self.place == Place::Dialog { 6. } else { 5. };
        let mark = self.app_mark.then(|| {
            let height = window.rem_size() * size;
            div().id(part("mark")).test_support().flex_none().child(BrandMark::new(part("mark-glyph"), height))
        });
        let glyph = self.hero.map(|(icon, tone)| {
            let glyph = Icon::new(icon).size(rems(size / 2.)).text_color(tone.fg(cx));
            h_flex().id(part("hero")).test_support().flex_none().size(rems(size)).justify_center().rounded_full().bg(theme.muted).child(glyph)
        });
        let more = self.more.map(|(label, on)| {
            Button::new(part("more")).ghost().small().label(label).when_some(on, |b, f| b.on_click(move |e, w, cx| f(e, w, cx)))
        });
        let hero = mark.is_some() || glyph.is_some();
        let title = words(self.title.clone())
            .id(part("title"))
            .font_weight(FontWeight::SEMIBOLD)
            .map(|t| if hero { t.text_base() } else { t.text_sm() });
        let heading = v_flex()
            .w_full()
            .gap_3()
            .when(hero, |h| h.items_center().text_center())
            .children(mark)
            .children(glyph)
            .child(div().min_w_0().child(title));
        let progress = self.progress.map(|fraction| {
            let bar = ProgressBar::new(part("progress"), self.title.clone());
            let bar = match fraction {
                Some(fraction) => bar.value(fraction),
                None => bar,
            };
            div().w_full().child(bar)
        });
        let place = self.place;
        let card = v_flex()
            .id(id.clone())
            .role(Role::Group)
            .aria_label(self.title.clone())
            .test_support()
            .flex_none()
            .map(|d| match place {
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
            .children(progress)
            .children(lines.map(|line| div().w_full().when(hero, |d| d.flex().justify_center().text_center()).child(line)))
            .children(self.shows)
            .children(self.field)
            .children(self.tiles)
            .children(ends)
            .children(link.map(|l| h_flex().when(hero, |d| d.justify_center()).child(l)))
            .children(more.map(|m| h_flex().w_full().map(|d| if hero { d.justify_center() } else { d.justify_end() }).child(m)))
            .child(h_flex().w_full().map(|d| if hero { d.justify_center() } else { d.justify_end() }).gap_2().children(quiet).children(other).children(primary));
        match place {
            // The popover's own keys already leave Enter to its buttons.
            Place::Popover => card.into_any_element(),
            Place::Dialog => Answers::new(card).into_any_element(),
        }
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
    fn a_hero_stands_over_the_question_and_more_does_not_answer_it(cx: &mut TestAppContext) {
        let shown = Rc::new(Cell::new(0));
        let s = shown.clone();
        let window = harness::mount(cx, move |_, _| {
            let s = s.clone();
            ActionCard::dialog("ask", "Send crash reports?")
                .hero(AppIcon::Bug, Tone::Normal)
                .tiles(IconTiles::new("never").tile(AppIcon::Query, "SQL").never())
                .more("See a report")
                .on_more(move |_, _, _| s.set(s.get() + 1))
                .quiet("Don't send")
                .primary("Send reports")
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (hero, card) = (window.find("ask-hero").bounds(), window.find("ask").bounds());
            assert!((hero.center().x - card.center().x).abs() < gpui_kit::px(2.), "centred");
            assert_eq!(harness::labels(window), ["Send crash reports?", "SQL"]);
        });
        harness::act(cx, window, |window, cx| window.click("ask-more", cx));
        assert_eq!(shown.get(), 1);
    }

    #[gpui_kit::test]
    fn what_it_shows_stands_over_three_answers_and_return_takes_none(cx: &mut TestAppContext) {
        let taken = Rc::new(Cell::new((0, 0, 0)));
        let t = taken.clone();
        let window = harness::mount_sized(cx, 600., 400., move |_, _| {
            let (quiet, other, primary) = (t.clone(), t.clone(), t.clone());
            let count = |cell: &Cell<(i32, i32, i32)>, which: usize| {
                let (a, b, c) = cell.get();
                cell.set((a + i32::from(which == 0), b + i32::from(which == 1), c + i32::from(which == 2)));
            };
            ActionCard::dialog("trust", "Do you trust it?")
                .line("It is new here.")
                .shows(words("SHA256:abc").id("trust-key"))
                .quiet("Cancel")
                .on_quiet(move |_, _, _| count(&quiet, 0))
                .other("Connect once")
                .on_other(move |_, _, _| count(&other, 1))
                .primary("Trust and remember")
                .on_primary(move |_, _, _| count(&primary, 2))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Do you trust it?", "It is new here.", "SHA256:abc"]);
            let at = |id: &'static str| window.find(id).bounds();
            assert!(at("trust-key").bottom() <= at("trust-quiet").top());
            assert!(at("trust-quiet").right() <= at("trust-other").left() && at("trust-other").right() <= at("trust-primary").left());
        });
        harness::act(cx, window, |window, cx| window.press("enter", cx));
        let (_, other, primary) = taken.get();
        assert_eq!((other, primary), (0, 0), "Return trusts nothing");
        harness::act(cx, window, |window, cx| window.click("trust-other", cx));
        harness::act(cx, window, |window, cx| window.click("trust-primary", cx));
        let (_, other, primary) = taken.get();
        assert_eq!((other, primary), (1, 1));
    }

    #[gpui_kit::test]
    fn work_under_way_draws_a_bar_named_by_the_title(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| ActionCard::popover("get", "Downloading Jnana").progress(Some(0.4)).line("18 of 42 MB").into_any_element());
        harness::look(cx, window, |window, _| {
            let (bar, card) = (window.find("get-progress"), window.find("get").bounds());
            assert_eq!(bar.label(), Some("Downloading Jnana"));
            assert!(bar.bounds().size.width > gpui_kit::px(0.) && card.contains(&bar.bounds().center()));
            assert!(bar.bounds().bottom() <= window.find("get-line-0").bounds().top(), "the bar is over the words");
        });
    }

    #[gpui_kit::test]
    fn the_primary_takes_no_click_until_it_is_ready_or_while_it_works(cx: &mut TestAppContext) {
        for (ready, working, clicks) in [(true, false, 1), (false, false, 0), (true, true, 0)] {
            let taken = Rc::new(Cell::new(0));
            let t = taken.clone();
            // Wider than the card: its button sits at the right edge.
            let window = harness::mount_sized(cx, 600., 400., move |_, _| {
                let t = t.clone();
                ActionCard::dialog("send", "Report a problem").primary("Send").ready(ready).working(working).on_primary(move |_, _, _| t.set(t.get() + 1)).into_any_element()
            });
            harness::act(cx, window, |window, cx| window.click("send-primary", cx));
            assert_eq!(taken.get(), clicks, "ready = {ready}, working = {working}");
        }
    }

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
