//! FormField: a label above its control (the UI refactor of 19 Dec 2026,
//! from the connection dialog's field helpers): the label 12 px medium,
//! with an optional muted suffix ("Database (optional)"); under the
//! control, an optional message in a tone (what is wrong with the value)
//! and optional hints (12 px, muted), 6 px apart. Used by the connection
//! dialog's pages and its Start panel.
//!
//! An error with a way out (board "dialog-fields-pages", 20 Dec 2026): `error`
//! gives the title (danger, medium) and what to do (ink), then `fix` (the one
//! button that corrects it and retries) and `quiet_action`s (Copy details)
//! under them. The actions are drawn only while there is an error; the
//! owner decides whether the error or the hints show (an error replaces the
//! "Was: ..." line of an edited value by not passing it).
//!
//! A form on a grid (board "connection-form") sets the label beside the
//! control instead: `beside` in the form's label column, `second` in the
//! narrower label column of a second field on the same row. Both columns have
//! one width each, so every control of a form starts on one of two edges. The
//! row is at least one control tall. `was` marks a changed value with an
//! accent dot after the label, named "Was: ...", taking no row of its own.
//!
//! Not here: a setting with its control on the right (`SettingRow`), the
//! control's own danger border (the owner's input), the connect attempt that
//! produced the error (the dialog's), or a row of several controls under one
//! label (the owner composes it).

use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, ClickEvent, FontWeight, IntoElement, ParentElement as _, RenderOnce, SharedString, Styled as _, Window, phi, rems,
};

use crate::system::{ErrorNote, OnClick, StatusDot, Tone, words};

/// Where the label stands.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Above,
    Beside,
    Second,
}

/// The label columns (rem) and the height of a row beside them: a control's.
const LEAD: f32 = 6.25;
const SECOND: f32 = 4.5;
const ROW: f32 = 2.;

/// One labelled control.
#[derive(IntoElement)]
pub struct FormField {
    label: SharedString,
    suffix: Option<SharedString>,
    control: Option<AnyElement>,
    message: Option<(Tone, SharedString)>,
    error: Option<(SharedString, SharedString)>,
    fix: Option<(SharedString, OnClick)>,
    quiet: Vec<(SharedString, OnClick)>,
    hints: Vec<SharedString>,
    place: Place,
    was: Option<SharedString>,
}

impl FormField {
    /// `label` names the control ("Host"); its words derive the parts' ids
    /// ("{label}-label", "{label}-suffix", "{label}-message",
    /// "{label}-hint-{n}").
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), suffix: None, control: None, message: None, error: None, fix: None, quiet: Vec::new(), hints: Vec::new(), place: Place::Above, was: None }
    }

    /// The label beside the control, in the form's label column.
    pub fn beside(mut self) -> Self {
        self.place = Place::Beside;
        self
    }

    /// A second field on a row: its label beside the control, in the
    /// narrower second column.
    pub fn second(mut self) -> Self {
        self.place = Place::Second;
        self
    }

    /// The value was changed from `old`: an accent dot after the label, named
    /// "Was: {old}" (id "{label}-was"). Empty words draw nothing.
    pub fn was(mut self, old: impl Into<SharedString>) -> Self {
        self.was = Some(old.into()).filter(|t: &SharedString| !t.is_empty());
        self
    }

    /// What went wrong with the value, and what to do about it: `title` in
    /// danger ("Can't reach db.prod.internal:5432."), `body` in ink ("Are you
    /// on the VPN?"; empty draws nothing). An empty title draws no error.
    /// Ids: "{label}-error", "{label}-error-body".
    pub fn error(mut self, title: impl Into<SharedString>, body: impl Into<SharedString>) -> Self {
        self.error = Some((title.into(), body.into())).filter(|(t, _)| !t.is_empty());
        self
    }

    /// The one button that corrects the error and tries again ("Use port
    /// 5433 and retry"). Drawn only with an `error`. Id "{label}-fix".
    pub fn fix(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.fix = Some((label.into(), std::rc::Rc::new(on_click)));
        self
    }

    /// A quiet text button after the fix ("Copy details", then "Copied").
    /// Drawn only with an `error`. Ids "{label}-action-{n}".
    pub fn quiet_action(mut self, label: impl Into<SharedString>, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.quiet.push((label.into(), std::rc::Rc::new(on_click)));
        self
    }

    /// Muted words after the label ("(optional)", "schema").
    pub fn suffix(mut self, text: impl Into<SharedString>) -> Self {
        self.suffix = Some(text.into()).filter(|t: &SharedString| !t.is_empty());
        self
    }

    /// Help under the control. A second hint goes under the first; empty
    /// words draw nothing.
    pub fn hint(mut self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        if !text.is_empty() {
            self.hints.push(text);
        }
        self
    }

    /// What the value means, right under the control (Danger: "Enter the
    /// server's host name or address."); empty words draw nothing.
    pub fn message(mut self, tone: Tone, text: impl Into<SharedString>) -> Self {
        self.message = Some((tone, text.into())).filter(|(_, t)| !t.is_empty());
        self
    }

    /// The control under the label.
    pub fn child(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }
}

impl RenderOnce for FormField {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        let key = self.label.clone();
        let part = |name: &str| SharedString::from(format!("{key}-{name}"));
        // The field's words keep the line height text inherits (the
        // window's default), so a field draws as the dialog's plain text
        // did; a Label would otherwise set its own.
        let label = words(self.label).id(part("label")).text_xs().line_height(phi()).font_weight(FontWeight::MEDIUM);
        let dot = self.was.map(|old| StatusDot::accent().label(format!("Was: {old}")).id(part("was")));
        let suffix = self.suffix.map(|suffix| words(suffix).id(part("suffix")).text_xs().line_height(phi()).font_weight(FontWeight::NORMAL).text_color(muted));
        let head = if suffix.is_none() && dot.is_none() {
            label.into_any_element()
        } else {
            h_flex().gap_1().items_center().child(label).children(suffix).children(dot).into_any_element()
        };
        let message = self.message.map(|(tone, text)| words(text).id(part("message")).text_xs().line_height(phi()).text_color(tone.fg(cx)));
        let hints = self
            .hints
            .into_iter()
            .enumerate()
            .map(|(n, hint)| words(hint).id(part(&format!("hint-{n}"))).text_xs().line_height(phi()).text_color(muted));
        let error = self.error.map(|(title, body)| {
            let mut note = ErrorNote::new(key.clone(), title).body(body);
            if let Some((text, on_click)) = self.fix {
                note = note.fix(text, move |e, w, cx| on_click(e, w, cx));
            }
            for (text, on_click) in self.quiet {
                note = note.quiet_action(text, move |e, w, cx| on_click(e, w, cx));
            }
            note
        });
        let column = match self.place {
            Place::Above => return v_flex().gap(rems(6. / 15.)).min_w_0().child(head).children(self.control).children(message).children(error).children(hints).into_any_element(),
            Place::Beside => LEAD,
            Place::Second => SECOND,
        };
        let control = self.control.map(|control| v_flex().min_h(rems(ROW)).justify_center().child(control));
        h_flex()
            .w_full()
            .min_w_0()
            .items_start()
            .gap(rems(8. / 15.))
            .child(h_flex().flex_none().w(rems(column)).h(rems(ROW)).items_center().child(head))
            .child(v_flex().flex_1().min_w_0().gap(rems(6. / 15.)).children(control).children(message).children(error).children(hints))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn a_field_draws_its_label_suffix_message_and_hints_in_order(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            v_flex()
                .child(
                    FormField::new("Database")
                        .suffix("(optional)")
                        .child(gpui_kit::div().child("control"))
                        .message(Tone::Danger, "No such database.")
                        .hint("From the host.")
                        .hint("Was: shop"),
                )
                .child(FormField::new("User").hint("").message(Tone::Danger, ""))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["Database", "(optional)", "No such database.", "From the host.", "Was: shop", "User"], "empty words draw nothing");
        });
    }

    #[gpui_kit::test]
    fn an_error_draws_its_words_then_its_actions_and_a_click_reaches_the_owner(cx: &mut TestAppContext) {
        use std::cell::Cell;
        use std::rc::Rc;

        use gpui_kit::test::TestWindowExt as _;

        let clicks = Rc::new(Cell::new((0, 0)));
        let seen = clicks.clone();
        let window = harness::mount(cx, move |_, _| {
            let (fix, copy) = (seen.clone(), seen.clone());
            v_flex()
                .child(
                    FormField::new("Host")
                        .child(gpui_kit::div().child("control"))
                        .error("Can't reach db:5432.", "Are you on the VPN?")
                        .fix("Use port 5433 and retry", move |_, _, _| fix.set((fix.get().0 + 1, fix.get().1)))
                        .quiet_action("Copy details", move |_, _, _| copy.set((copy.get().0, copy.get().1 + 1)))
                        .hint("Was: localhost"),
                )
                .child(FormField::new("User").fix("Retry", |_, _, _| {}).quiet_action("Copy details", |_, _, _| {}))
                .child(FormField::new("Port").error("", "ignored").fix("Retry", |_, _, _| {}))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(
                harness::labels(window),
                ["Host", "Can't reach db:5432.", "Are you on the VPN?", "Was: localhost", "User", "Port"],
                "the error sits above the hints; actions without an error, and an error without a title, draw nothing"
            );
            assert!(window.try_find("Host-fix").is_some() && window.try_find("Host-action-0").is_some(), "both actions are drawn under the error");
            assert!(window.try_find("User-fix").is_none() && window.try_find("User-action-0").is_none(), "no error, no actions");
            assert!(window.try_find("Port-fix").is_none(), "an empty title is no error");
        });
        harness::act(cx, window, |window, cx| {
            window.click("Host-fix", cx);
            window.click("Host-action-0", cx);
            window.click("Host-action-0", cx);
        });
        assert_eq!(clicks.get(), (1, 2));
    }

    #[gpui_kit::test]
    fn labels_beside_their_controls_share_two_edges_and_a_changed_one_says_what_it_was(cx: &mut TestAppContext) {
        use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
        use gpui_kit::{InteractiveElement as _, TestSupportExt as _};

        let window = harness::mount(cx, |_, _| {
            let control = |id: &'static str| gpui_kit::div().id(id).test_support().child("control");
            v_flex()
                .child(FormField::new("Host").beside().was("db-old.example.com").child(control("beside-host")))
                .child(FormField::new("Database").beside().child(control("beside-database")))
                .child(FormField::new("Port").second().was("").child(control("second-port")))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            let (host, database, port) = (window.find("beside-host").bounds(), window.find("beside-database").bounds(), window.find("second-port").bounds());
            assert_eq!(host.left(), database.left(), "one label column: the controls start on one edge");
            assert!(port.left() < host.left(), "the second column is narrower");
            let label = window.find_all_by_role(gpui_kit::Role::Label).into_iter().find(|e| e.value() == Some("Host")).expect("the label").bounds();
            assert!(label.right() <= host.left(), "the control stands after its label");
            assert!(database.top() > host.bottom(), "one row under the other");
            assert_eq!(window.find("Host-was").label(), Some("Was: db-old.example.com"));
            assert!(window.try_find("Port-was").is_none(), "nothing to say, no dot");
        });
    }

    #[gpui_kit::test]
    fn the_suffix_follows_the_label_on_its_line(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| FormField::new("Opens in").suffix("schema").into_any_element());
        harness::look(cx, window, |window, _| {
            assert!(harness::left_of(window, "Opens in-label", "schema"));
        });
    }
}
