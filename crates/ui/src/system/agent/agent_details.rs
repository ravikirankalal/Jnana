//! AgentDetails: who an agent is, one click away (canvas component
//! AgentDetails, phase 17). A kit Popover from the agent's name or its
//! AgentMark (Esc or a click outside closes it): the mark and name; its
//! program and path, and its folder, as Jnana read them from the agent's
//! process; the purpose it gave; when it started; its session id; what it
//! holds; a line saying which facts Jnana read and which the agent gave;
//! and Rename…, which opens a field with the name rule under it. A name
//! that breaks the rule turns the field Danger, with the message under it.

use std::cell::RefCell;
use std::rc::Rc;

use chrono::{DateTime, Local};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::popover::Popover;
use gpui_kit::component::{ActiveTheme as _, Selectable, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    App, AppContext as _, Entity, FocusHandle, Focusable as _, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, SharedString,
    Styled as _, Subscription, Window, prelude::FluentBuilder as _, rems,
};

use crate::PopupTrigger as _;
use crate::system::{AgentMark, FactList, Tone, words};

type OnRenaming = Rc<dyn Fn(bool, &mut Window, &mut App)>;
type OnRename = Rc<dyn Fn(SharedString, &mut Window, &mut App)>;

/// What opens the details.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum AgentTrigger {
    /// The AgentMark alone.
    Mark,
    /// The name alone.
    Name,
    /// The mark, then the name.
    #[default]
    MarkAndName,
}

#[derive(IntoElement)]
pub struct AgentDetails {
    id: SharedString,
    name: SharedString,
    trigger: AgentTrigger,
    program: Option<(SharedString, SharedString)>,
    folder: Option<Option<SharedString>>,
    purpose: Option<SharedString>,
    started: Option<DateTime<Local>>,
    session: Option<SharedString>,
    holds: Option<SharedString>,
    renaming: bool,
    rename_error: Option<SharedString>,
    on_renaming: Option<OnRenaming>,
    on_rename: Option<OnRename>,
}

/// The rule, under the field.
pub const NAME_RULE: &str = "One word ending in Bot: letters and digits, up to 20.";
/// Which facts are whose.
const WHOSE: &str = "Jnana read the program, path and folder from the agent’s process; the agent gave its name and purpose.";

impl AgentDetails {
    /// `name` is the registered name ("RaviBot").
    pub fn new(id: impl Into<SharedString>, name: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            trigger: AgentTrigger::default(),
            program: None,
            folder: None,
            purpose: None,
            started: None,
            session: None,
            holds: None,
            renaming: false,
            rename_error: None,
            on_renaming: None,
            on_rename: None,
        }
    }

    /// What opens it: the mark and name (default), the mark or the name.
    pub fn trigger(mut self, trigger: AgentTrigger) -> Self {
        self.trigger = trigger;
        self
    }

    /// The program and its path, as Jnana checked them.
    pub fn program(mut self, name: impl Into<SharedString>, path: impl Into<SharedString>) -> Self {
        self.program = Some((name.into(), path.into()));
        self
    }

    /// The agent's working folder as Jnana read it; `None`: "Not known".
    pub fn folder(mut self, folder: Option<impl Into<SharedString>>) -> Self {
        self.folder = Some(folder.map(Into::into));
        self
    }

    /// The purpose the agent gave, if any.
    pub fn purpose(mut self, purpose: Option<impl Into<SharedString>>) -> Self {
        self.purpose = purpose.map(Into::into).filter(|p: &SharedString| !p.is_empty());
        self
    }

    pub fn started(mut self, started: DateTime<Local>) -> Self {
        self.started = Some(started);
        self
    }

    /// The session id ("as_7f3a91c2").
    pub fn session(mut self, session: impl Into<SharedString>) -> Self {
        self.session = Some(session.into());
        self
    }

    /// What it holds ("shop-dev, Terminal 1").
    pub fn holds(mut self, holds: impl Into<SharedString>) -> Self {
        self.holds = Some(holds.into()).filter(|h: &SharedString| !h.is_empty());
        self
    }

    /// The rename field is open.
    pub fn renaming(mut self, renaming: bool) -> Self {
        self.renaming = renaming;
        self
    }

    /// Why the typed name isn't taken (it breaks the rule, or is taken).
    pub fn rename_error(mut self, error: Option<impl Into<SharedString>>) -> Self {
        self.rename_error = error.map(Into::into).filter(|e: &SharedString| !e.is_empty());
        self
    }

    /// Rename… (true) or Cancel (false) asks to open or close the field.
    pub fn on_renaming(mut self, handler: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_renaming = Some(Rc::new(handler));
        self
    }

    /// Rename (or Return in the field) with the name typed.
    pub fn on_rename(mut self, handler: impl Fn(SharedString, &mut Window, &mut App) + 'static) -> Self {
        self.on_rename = Some(Rc::new(handler));
        self
    }

    /// The parts' ids: "{id}-trigger", "-rename" (Rename…), "-field",
    /// "-cancel", "-save" (Rename), "-rule".
    pub fn part(id: &str, part: &str) -> SharedString {
        format!("{id}-{part}").into()
    }

    /// "14:31:02 today", or "10 Dec, 14:31:02".
    pub fn started_words(started: DateTime<Local>, now: DateTime<Local>) -> String {
        if started.date_naive() == now.date_naive() { started.format("%H:%M:%S today").to_string() } else { started.format("%-d %b, %H:%M:%S").to_string() }
    }

    /// The facts, in the canvas's order: (label, value, mono).
    fn facts(&self) -> Vec<(SharedString, SharedString, bool)> {
        let mut list: Vec<(SharedString, SharedString, bool)> = Vec::new();
        if let Some((program, path)) = &self.program {
            list.push(("Program".into(), program.clone(), false));
            list.push(("Path".into(), path.clone(), true));
        }
        match &self.folder {
            Some(Some(folder)) => list.push(("Folder".into(), folder.clone(), true)),
            Some(None) => list.push(("Folder".into(), "Not known".into(), false)),
            None => {}
        }
        if let Some(purpose) = &self.purpose {
            list.push(("Purpose".into(), purpose.clone(), false));
        }
        if let Some(started) = self.started {
            list.push(("Started".into(), AgentDetails::started_words(started, Local::now()).into(), false));
        }
        if let Some(session) = &self.session {
            list.push(("Session id".into(), session.clone(), true));
        }
        if let Some(holds) = &self.holds {
            list.push(("Holds".into(), holds.clone(), false));
        }
        list
    }
}

fn fact_list(id: SharedString, facts: &[(SharedString, SharedString, bool)]) -> FactList {
    facts.iter().fold(FactList::new(id), |list, (label, value, mono)| if *mono { list.fact_mono(label.clone(), value.clone()) } else { list.fact(label.clone(), value.clone()) })
}

/// The trigger: the mark and/or the name, as one button.
#[derive(IntoElement)]
struct Trigger {
    id: SharedString,
    name: SharedString,
    kind: AgentTrigger,
    open: bool,
}

impl Selectable for Trigger {
    fn selected(mut self, selected: bool) -> Self {
        self.open = selected;
        self
    }

    fn is_selected(&self) -> bool {
        self.open
    }
}

impl RenderOnce for Trigger {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover = cx.theme().list_hover;
        let mark = matches!(self.kind, AgentTrigger::Mark | AgentTrigger::MarkAndName).then(|| AgentMark::new(format!("{}-mark", self.id), self.name.clone()));
        let name = matches!(self.kind, AgentTrigger::Name | AgentTrigger::MarkAndName)
            .then(|| words(self.name.clone()).id(SharedString::from(format!("{}-name", self.id))).text_xs().font_weight(FontWeight::SEMIBOLD).text_color(Tone::Agent.fg(cx)));
        gpui_kit::base::Button::new(self.id.clone())
            .opens_a_popup()
            .accessibility_label(format!("About {}", self.name))
            .selected(self.open)
            .flex()
            .items_center()
            .gap_1()
            .rounded(cx.theme().radius * 0.5)
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .when(self.open, |b| b.bg(Tone::Agent.tint(cx)))
            .children(mark)
            .children(name)
    }
}

/// The rename field, kept across frames.
struct Field {
    input: Entity<InputState>,
    on_enter: Rc<RefCell<Option<OnRename>>>,
    _enter: Subscription,
}

/// The popover's own keyboard stop, kept across frames: the content holds
/// it, so Esc reaches the popover (and only the popover) even after the
/// rename field that had the keyboard is gone.
struct Keys {
    content: FocusHandle,
    field: Option<FocusHandle>,
}

impl RenderOnce for AgentDetails {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.id.clone();
        let keys = window.use_keyed_state(AgentDetails::part(&id, "keys"), cx, |_, cx| Keys { content: cx.focus_handle(), field: None });
        let content_focus = keys.read(cx).content.clone();
        let trigger = Trigger { id: AgentDetails::part(&id, "trigger"), name: self.name.clone(), kind: self.trigger, open: false };
        let facts = Rc::new(self.facts());
        let name = self.name.clone();
        let (renaming, error) = (self.renaming, self.rename_error.clone());
        let (on_renaming, on_rename) = (self.on_renaming.clone(), self.on_rename.clone());
        Popover::new(AgentDetails::part(&id, "popover")).trigger(trigger).track_focus(&content_focus).content(move |_, window, cx| {
            let theme = cx.theme().clone();
            let part = |p: &str| AgentDetails::part(&id, p);
            // The field closed (renamed, or Cancel) while it had the
            // keyboard: the keyboard comes back to the popover, never to
            // whatever is under it (a card's Esc there would answer it).
            if !renaming {
                let lost = keys.update(cx, |k, _| k.field.take()).filter(|f| f.is_focused(window));
                if lost.is_some() {
                    let content = keys.read(cx).content.clone();
                    window.defer(cx, move |window, cx| content.focus(window, cx));
                }
            }
            let facts = fact_list(part("facts"), &facts);
            let rename = renaming.then(|| {
                let initial = name.clone();
                let field = window.use_keyed_state(part("field-state"), cx, |window, cx| {
                    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial));
                    let on_enter: Rc<RefCell<Option<OnRename>>> = Rc::new(RefCell::new(None));
                    let enter = on_enter.clone();
                    let sub = window.subscribe(&input, cx, move |input, event: &InputEvent, window, cx| {
                        if matches!(event, InputEvent::PressEnter { .. }) {
                            let handler = enter.borrow().clone();
                            if let Some(rename) = handler {
                                rename(input.read(cx).value(), window, cx);
                            }
                        }
                    });
                    Field { input, on_enter, _enter: sub }
                });
                let (input, enter) = {
                    let f = field.read(cx);
                    (f.input.clone(), f.on_enter.clone())
                };
                *enter.borrow_mut() = on_rename.clone();
                let field_focus = input.read(cx).focus_handle(cx);
                keys.update(cx, |k, _| k.field = Some(field_focus));
                let bad = error.is_some();
                let rule: SharedString = error.clone().unwrap_or_else(|| NAME_RULE.into());
                let (cancel, save) = (on_renaming.clone(), on_rename.clone());
                let typed = input.clone();
                v_flex()
                    .gap_1p5()
                    .pt_2()
                    .border_t_1()
                    .border_color(theme.border)
                    .child(words("New name").id(part("field-label")).text_xs().font_weight(FontWeight::MEDIUM))
                    .child(
                        Input::new(&input)
                            .id(part("field"))
                            .small()
                            .aria_label(if bad { format!("New name, {rule}") } else { "New name".to_string() })
                            .when(bad, |f| f.border_color(Tone::Danger.fg(cx))),
                    )
                    .child(words(rule).id(part("rule")).text_xs().text_color(if bad { Tone::Danger.fg(cx) } else { theme.muted_foreground }))
                    .child(
                        h_flex()
                            .justify_end()
                            .gap_2()
                            .child(Button::new(part("cancel")).outline().xsmall().label("Cancel").on_click(move |_, window, cx| {
                                if let Some(f) = &cancel {
                                    f(false, window, cx);
                                }
                            }))
                            .child(Button::new(part("save")).primary().xsmall().label("Rename").on_click(move |_, window, cx| {
                                if let Some(f) = &save {
                                    f(typed.read(cx).value(), window, cx);
                                }
                            })),
                    )
            });
            let start = on_renaming.clone();
            v_flex()
                .id(part("body"))
                .track_focus(&content_focus)
                .w(rems(20.))
                .gap_2()
                .child(
                    h_flex()
                        .gap_2()
                        .child(AgentMark::new(part("head-mark"), name.clone()))
                        .child(words(name.clone()).id(part("name")).text_sm().font_weight(FontWeight::SEMIBOLD))
                        .child(words("agent").id(part("kind")).text_xs().text_color(theme.muted_foreground)),
                )
                .child(facts)
                .child(words(WHOSE).id(part("whose")).text_xs().text_color(theme.muted_foreground))
                .map(|d| match rename {
                    Some(rename) => d.child(rename),
                    None => d.child(h_flex().child(Button::new(part("rename")).outline().xsmall().label("Rename…").on_click(move |_, window, cx| {
                        if let Some(f) = &start {
                            f(true, window, cx);
                        }
                    }))),
                })
                .into_any_element()
        })
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use chrono::TimeZone as _;
    use gpui_kit::TestAppContext;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    fn started() -> DateTime<Local> {
        Local.with_ymd_and_hms(2026, 12, 10, 14, 31, 2).unwrap()
    }

    #[test]
    fn started_reads_today_or_the_date() {
        assert_eq!(AgentDetails::started_words(started(), started()), "14:31:02 today");
        assert_eq!(AgentDetails::started_words(started(), Local.with_ymd_and_hms(2026, 12, 11, 9, 0, 0).unwrap()), "10 Dec, 14:31:02");
    }

    #[gpui_kit::test]
    fn it_opens_from_the_name_with_its_facts_and_renames(cx: &mut TestAppContext) {
        let renaming = Rc::new(Cell::new(false));
        let renamed = Rc::new(RefCell::new(None::<String>));
        let (state, got) = (renaming.clone(), renamed.clone());
        let window = harness::mount(cx, move |_, _| {
            let (set, got) = (state.clone(), got.clone());
            AgentDetails::new("ravi", "RaviBot")
                .program("Claude Code", "/usr/local/bin/claude")
                .folder(None::<&str>)
                .purpose(Some("Tidy up stale orders"))
                .started(started())
                .session("as_7f3a91c2")
                .holds("shop-dev, Terminal 1")
                .renaming(state.get())
                .rename_error(state.get().then_some("A name is one word ending in Bot: letters and digits, up to 20 characters"))
                .on_renaming(move |to, _, _| set.set(to))
                .on_rename(move |name, _, _| *got.borrow_mut() = Some(name.to_string()))
                .into_any_element()
        });
        harness::look(cx, window, |window, _| {
            assert_eq!(window.find("ravi-trigger").label(), Some("About RaviBot"));
            assert!(window.try_find("ravi-facts-label-0").is_none(), "closed");
        });
        harness::act(cx, window, |window, cx| window.click("ravi-trigger", cx));
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            for want in ["Program", "Claude Code", "/usr/local/bin/claude", "Folder", "Not known", "Purpose", "Session id", "as_7f3a91c2", "Holds", WHOSE] {
                assert!(labels.iter().any(|l| l == want), "{want} in {labels:?}");
            }
        });
        harness::act(cx, window, |window, cx| window.click("ravi-rename", cx));
        assert!(renaming.get(), "Rename… asks to open the field");
        harness::look(cx, window, |window, _| {
            let labels = harness::labels(window);
            assert!(labels.iter().any(|l| l.starts_with("A name is one word")), "the error under the field: {labels:?}");
        });
        harness::act(cx, window, |window, cx| window.click("ravi-save", cx));
        assert_eq!(renamed.borrow().as_deref(), Some("RaviBot"), "Rename sends the typed name");
        harness::act(cx, window, |window, cx| window.click("ravi-cancel", cx));
        assert!(!renaming.get(), "Cancel closes the field");
    }

    /// QA 17-59: after a rename from the field, the keyboard stays in the
    /// popover, so Esc closes it and goes nowhere else (a delete card under
    /// it once took that Esc as Don't delete).
    #[gpui_kit::test]
    fn esc_after_a_rename_closes_only_the_popover(cx: &mut TestAppContext) {
        let renaming = Rc::new(Cell::new(false));
        let state = renaming.clone();
        let window = harness::mount(cx, move |_, _| {
            let (open, done) = (state.clone(), state.clone());
            AgentDetails::new("ravi", "RaviBot")
                .session("as_7f3a91c2")
                .renaming(state.get())
                .on_renaming(move |to, _, cx| {
                    open.set(to);
                    cx.refresh_windows();
                })
                .on_rename(move |_, _, cx| {
                    done.set(false);
                    cx.refresh_windows();
                })
                .into_any_element()
        });
        harness::act(cx, window, |window, cx| window.click("ravi-trigger", cx));
        harness::act(cx, window, |window, cx| window.click("ravi-rename", cx));
        harness::act(cx, window, |window, cx| window.click("ravi-field", cx));
        harness::act(cx, window, |window, cx| window.press("enter", cx));
        assert!(!renaming.get(), "Return renames and closes the field");
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("ravi-rename").is_some(), "still open after the rename");
        });
        harness::act(cx, window, |window, cx| window.press("escape", cx));
        harness::look(cx, window, |window, _| {
            assert!(window.try_find("ravi-rename").is_none(), "Esc closed the popover: the keyboard was in it");
        });
    }
}
