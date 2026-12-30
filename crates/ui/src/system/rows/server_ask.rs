//! ServerAsk: what a server asks while signing in, in the server's own words,
//! each question with the place to answer under it (board "ssh-server-asks"):
//! a verification code, Duo's choices, several questions at once. A frame with
//! the server's name on it keeps its words apart from Jnana's: a server can
//! write anything here, also a question that looks like one of Jnana's own.
//!
//! The text is shown whole and as it came, line by line, in the code face.
//! When the server asks the same again, `again` says so over the questions.
//!
//! Not here: the card around it with its buttons (`ActionCard`), the box that
//! is typed into and whether it hides what is typed (the owner's), or a
//! password Jnana itself asks for (a `FormField` in Jnana's words).

use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, App, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, Window, div,
};

use crate::system::{Tone, words};

/// What one server asks.
#[derive(IntoElement)]
pub struct ServerAsk {
    id: SharedString,
    server: SharedString,
    says: SharedString,
    again: SharedString,
    questions: Vec<(SharedString, AnyElement)>,
    note: SharedString,
}

impl ServerAsk {
    /// `server` as the user knows it ("bastion.example.com"). A line of what
    /// it says is `{id}-says-{n}`, a line of a question `{id}-{q}-{n}`.
    pub fn new(id: impl Into<SharedString>, server: impl Into<SharedString>) -> Self {
        Self { id: id.into(), server: server.into(), says: SharedString::default(), again: SharedString::default(), questions: Vec::new(), note: SharedString::default() }
    }

    /// What it says before it asks, as it came.
    pub fn says(mut self, text: impl Into<SharedString>) -> Self {
        self.says = text.into();
        self
    }

    /// It asked the same before: what Jnana makes of that, in Jnana's words
    /// (`{id}-again`, an alert).
    pub fn again(mut self, words: impl Into<SharedString>) -> Self {
        self.again = words.into();
        self
    }

    /// Jnana's own quiet line at the frame's foot (`{id}-note`), outside
    /// what scrolls.
    pub fn note(mut self, words: impl Into<SharedString>) -> Self {
        self.note = words.into();
        self
    }

    /// One question as it came, and where it is answered.
    pub fn question(mut self, text: impl Into<SharedString>, answer: impl IntoElement) -> Self {
        self.questions.push((text.into(), answer.into_any_element()));
        self
    }
}

impl RenderOnce for ServerAsk {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Long words and many questions scroll in the frame, so that what
        // answers them stays in the window.
        let tallest = window.viewport_size().height * 0.4;
        let id = self.id;
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let ink = theme.foreground;
        let exact = |part: String, text: &str| {
            let lines = text.lines().enumerate().map(|(n, line)| words(line.to_string()).id(SharedString::from(format!("{id}-{part}-{n}"))).text_xs().text_color(ink)).collect::<Vec<_>>();
            v_flex().w_full().min_w_0().font_family(mono.clone()).children(lines)
        };
        let named = SharedString::from(format!("{} asks", self.server));
        let head = div()
            .w_full()
            .px_3()
            .py_1()
            .bg(theme.muted)
            .border_b_1()
            .border_color(theme.border)
            .child(words(named.clone()).id(SharedString::from(format!("{id}-server"))).text_xs().font_weight(FontWeight::MEDIUM).text_color(ink));
        let says = (!self.says.trim().is_empty()).then(|| exact("says".into(), self.says.trim_end()));
        let again = (!self.again.is_empty()).then(|| {
            div()
                .id(SharedString::from(format!("{id}-again")))
                .test_support()
                .role(Role::Alert)
                .aria_label(self.again.clone())
                .w_full()
                .child(words(self.again.clone()).id(SharedString::from(format!("{id}-again-words"))).text_xs().text_color(Tone::Danger.fg(cx)))
        });
        let questions = self
            .questions
            .into_iter()
            .enumerate()
            .map(|(q, (text, answer))| v_flex().w_full().gap_1().child(exact(q.to_string(), &text)).child(answer))
            .collect::<Vec<_>>();
        v_flex()
            .id(id.clone())
            .test_support()
            .role(Role::Group)
            .aria_label(named)
            .w_full()
            .min_w_0()
            .rounded(theme.radius)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .child(head)
            .child(
                v_flex()
                    .id(SharedString::from(format!("{id}-body")))
                    .test_support()
                    .w_full()
                    .max_h(tallest)
                    .overflow_y_scroll()
                    .p_3()
                    .gap_3()
                    .children(says)
                    .children(again)
                    .children(questions),
            )
            .children((!self.note.is_empty()).then(|| {
                div()
                    .w_full()
                    .px_3()
                    .pb_2()
                    .child(words(self.note.clone()).id(SharedString::from(format!("{id}-note"))).text_xs().text_color(theme.muted_foreground))
            }))
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn the_servers_words_are_whole_and_under_its_name(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| {
            ServerAsk::new("ask", "bastion")
                .says("Two-factor login\n1. Push")
                .again("It asks again.")
                .question("Passcode or option:", div().id("ask-box-1").test_support().w_full().h_8())
                .question("PIN:", div().id("ask-box-2").test_support().w_full().h_8())
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["bastion asks", "Two-factor login", "1. Push", "It asks again.", "Passcode or option:", "PIN:"]);
            assert_eq!(window.find("ask").label(), Some("bastion asks"));
            let at = |id: &'static str| window.find(id).bounds();
            assert!(at("ask-server").bottom() <= at("ask-says-0").top());
            assert!(at("ask-0-0").bottom() <= at("ask-box-1").top() && at("ask-box-1").bottom() <= at("ask-1-0").top(), "each question over its own answer");
        });
    }

    /// Many questions scroll inside the frame; the note stays under them.
    #[gpui_kit::test]
    fn a_long_frame_scrolls_and_keeps_its_note(cx: &mut TestAppContext) {
        let window = harness::mount_sized(cx, 370., 400., |_, _| {
            let many = (0..30).fold(ServerAsk::new("ask", "bastion"), |ask, n| ask.question(format!("Question {n}:"), div()));
            many.note("A line of Jnana's.").into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert!(window.find("ask-body").bounds().size.height <= gpui_kit::px(161.), "no taller than two fifths of the window");
            assert!(window.find("ask").bounds().bottom() <= gpui_kit::px(400.));
        });
    }

    #[gpui_kit::test]
    fn one_plain_question_draws_nothing_else(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| ServerAsk::new("ask", "bastion").question("Verification code:", div()).into_any_element());
        harness::look(cx, window, |window, _| {
            assert_eq!(harness::labels(window), ["bastion asks", "Verification code:"]);
            assert!(window.try_find("ask-again").is_none());
        });
    }
}
