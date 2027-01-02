//! Preferences › History (phase 7, approved canvas 7.9): how many runs
//! History keeps, how much it holds, and Clear history. Phase 23 removed
//! Result history and with it the kept-result limits and Keep results per
//! connection: Jnana keeps no results now.
//!
//! - The limit applies when its field loses focus, on Enter, or after a pause
//!   in typing: never while a number is half typed, since a lower limit prunes.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Size, WindowExt as _,
    button::Button,
    form::{Field, Form},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    v_flex,
};
use gpui_kit::{
    App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div,
    rems,
};
use jnana_connections::{ProfileEvent, ProfileStore, StatementLog};
use jnana_db::history::HistoryLimits;
use jnana_db::{History, fmt};
use jnana_ui::AppPrefs;
use jnana_ui::system::{DialogWords, Question as _, YesOrNo, busy};
use uuid::Uuid;

/// A pause in typing after which a changed limit applies.
const APPLY_AFTER: Duration = Duration::from_millis(1200);
/// The fewest runs the field accepts: fewer would make History useless; a
/// lower number is raised to this.
const MIN_RUNS: u64 = 100;

/// How much History holds, read off the UI thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Usage {
    runs: u64,
    file_bytes: u64,
}

/// What Clear history removes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClearScope {
    All,
    Connection(Uuid),
}

pub(super) struct HistoryPane {
    runs: Entity<InputState>,
    usage: Option<Usage>,
    clearing: bool,
    /// Bumped by every edit: a pending apply only runs if no edit came after.
    edits: Rc<Cell<u64>>,
    _subscriptions: Vec<Subscription>,
}

/// A count as typed, with or without separators: "100,000".
pub(crate) fn parse_count(text: &str) -> Option<u64> {
    text.replace([',', '_', ' ', '\u{a0}'], "").parse::<u64>().ok()
}

/// The limits the Runs field says; a field that doesn't read as a number
/// keeps `current`'s value, and it is at least [`MIN_RUNS`]. Phase 23
/// removed Result history, and with it the result limits: whatever else
/// `current` holds is kept as it was.
pub(crate) fn limits_from(runs: &str, current: HistoryLimits) -> HistoryLimits {
    HistoryLimits { max_runs: parse_count(runs).map_or(current.max_runs, |n| n.max(MIN_RUNS)), ..current }
}

/// "38,412 runs · history.db 231 MB".
fn usage_detail(u: &Usage) -> String {
    let runs = if u.runs == 1 { "run" } else { "runs" };
    format!("{} {runs} · history.db {}", fmt::count(u.runs), fmt::bytes(u.file_bytes as i64))
}

/// The confirmation's title and description for `scope` (`name` is the
/// connection's).
pub(crate) fn clear_copy(scope: ClearScope, name: &str) -> (String, String) {
    match scope {
        ClearScope::All => (
            "Clear all history?".into(),
            "Every run of every connection, every kept result and all agent activity are removed from this machine. This can’t be undone.".into(),
        ),
        ClearScope::Connection(_) => (
            format!("Clear the history of {name}?"),
            format!("Every run of {name} is removed, with the results only those runs kept, and its agent activity. Other connections keep theirs. This can’t be undone."),
        ),
    }
}

fn history(cx: &App) -> Option<Arc<History>> {
    StatementLog::global(cx).read(cx).history()
}

/// Saves `limits` in Preferences and hands them to History (which prunes
/// to them in the background). Nothing when they are unchanged.
fn apply(limits: HistoryLimits, cx: &mut App) {
    if AppPrefs::global(cx).prefs().history == limits {
        return;
    }
    AppPrefs::update(cx, |p| p.history = limits);
    if let Some(history) = history(cx) {
        history.set_limits(limits);
    }
}

impl HistoryPane {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let limits = AppPrefs::global(cx).prefs().history;
        let field = |text: String, window: &mut Window, cx: &mut Context<Self>| {
            cx.new(|cx| InputState::new(window, cx).default_value(text))
        };
        let runs = field(fmt::count(limits.max_runs), window, cx);
        let subscriptions: Vec<Subscription> = vec![
            cx.subscribe_in(&runs, window, |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => this.schedule_apply(cx),
                InputEvent::Blur | InputEvent::PressEnter { .. } => this.apply_now(window, cx),
                InputEvent::Focus => {}
            }),
            // A connection added or renamed elsewhere shows in Clear history.
            cx.subscribe(&ProfileStore::global(cx), |_, _, _: &ProfileEvent, cx| cx.notify()),
        ];
        let mut this = Self { runs, usage: None, clearing: false, edits: Rc::default(), _subscriptions: subscriptions };
        this.refresh_usage(cx);
        this
    }

    fn typed_limits(&self, cx: &App) -> HistoryLimits {
        limits_from(&self.runs.read(cx).value(), AppPrefs::global(cx).prefs().history)
    }

    /// Applies what is typed after a pause; a later edit replaces it. The
    /// task outlives the dialog, so closing it right after typing still saves.
    fn schedule_apply(&mut self, cx: &mut Context<Self>) {
        let limits = self.typed_limits(cx);
        let edit = self.edits.get() + 1;
        self.edits.set(edit);
        let edits = self.edits.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(APPLY_AFTER).await;
            if edits.get() != edit {
                return;
            }
            cx.update(|cx| apply(limits, cx));
            _ = this.update(cx, |this, cx| this.refresh_usage(cx));
        })
        .detach();
    }

    /// Applies what is typed now (focus left the field, Enter) and shows
    /// the field as it was taken: a raised minimum, separators.
    fn apply_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let limits = self.typed_limits(cx);
        self.edits.set(self.edits.get() + 1);
        apply(limits, cx);
        let text = fmt::count(limits.max_runs);
        if self.runs.read(cx).value().as_ref() != text.as_str() {
            self.runs.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        self.refresh_usage(cx);
    }

    /// Reads the runs and the file's size off the UI thread.
    fn refresh_usage(&mut self, cx: &mut Context<Self>) {
        let Some(history) = history(cx) else {
            self.usage = None;
            return;
        };
        let read = cx.background_spawn(async move {
            let path = history.path();
            let size = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let mut wal = path.clone().into_os_string();
            wal.push("-wal");
            Usage { runs: history.len() as u64, file_bytes: size(&path) + size(std::path::Path::new(&wal)) }
        });
        cx.spawn(async move |this, cx| {
            let usage = read.await;
            _ = this.update(cx, |this, cx| {
                this.usage = Some(usage);
                cx.notify();
            });
        })
        .detach();
    }

    /// Asks, then clears `scope`'s history off the UI thread.
    fn confirm_clear(&mut self, scope: ClearScope, window: &mut Window, cx: &mut Context<Self>) {
        let name = match scope {
            ClearScope::All => String::new(),
            ClearScope::Connection(id) => match ProfileStore::global(cx).read(cx).profile(id) {
                Some(p) => p.display_name(),
                None => return,
            },
        };
        let (title, description) = clear_copy(scope, &name);
        let (title, description): (SharedString, SharedString) = (title.into(), description.into());
        let pane = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |dialog, _, _| {
            let pane = pane.clone();
            dialog
                .title(DialogWords::new("clear-history-title", title.clone()))
                .description(DialogWords::new("clear-history-text", description.clone()))
                .question(YesOrNo::new("Clear history").dangerous().on_yes(move |_, _, cx| {
                    _ = pane.update(cx, |pane, cx| pane.clear(scope, cx));
                }))
        });
    }

    fn clear(&mut self, scope: ClearScope, cx: &mut Context<Self>) {
        let Some(history) = history(cx) else { return };
        self.clearing = true;
        cx.notify();
        // Waits until the store has committed it, off the UI thread.
        let task = cx.background_spawn(async move {
            match scope {
                ClearScope::All => history.clear_all(),
                ClearScope::Connection(id) => history.clear_connection(id),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            _ = this.update(cx, |this, cx| {
                this.clearing = false;
                match result {
                    // What shows history (suggestions, a terminal's
                    // recall) reloads: it observes this.
                    Ok(()) => jnana_ui::HistoryCleared::notify(
                        match scope {
                            ClearScope::All => None,
                            ClearScope::Connection(id) => Some(id),
                        },
                        cx,
                    ),
                    Err(e) => log::warn!("couldn’t clear history: {e:#}"),
                }
                this.refresh_usage(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// How much History holds, and where: the runs and history.db's size,
    /// with the button that shows the file. (Phase 23: the kept results' meter went with
    /// Result history.)
    fn render_usage(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let path = history(cx).map(|h| h.path());
        h_flex()
            .gap_4()
            .px_3p5()
            .py_3()
            .rounded(theme.radius_lg)
            .bg(theme.sidebar)
            .border_1()
            .border_color(theme.border)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .children(self.usage.map(|u| usage_detail(&u))),
            )
            .children(path.map(|path| {
                Button::new("history-show-in-folder")
                    .outline()
                    .small()
                    .label(jnana_ui::reveal_label())
                    .on_click(move |_, _, cx| cx.reveal_path(&path))
            }))
    }

    fn render_clear(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let connections: Vec<(Uuid, String)> =
            ProfileStore::global(cx).read(cx).profiles().iter().map(|p| (p.id, p.display_name())).collect();
        let pane = cx.entity().downgrade();
        let has_history = history(cx).is_some();
        h_flex()
            .justify_between()
            .items_start()
            .gap_4()
            .child(
                v_flex()
                    .flex_1()
                    .gap_1()
                    .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Clear history"))
                    .child(
                        div()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child("Removes run records and kept results, for every connection or for one."),
                    ),
            )
            .child({
                let button = Button::new("history-clear")
                    .outline()
                    .small()
                    .accessibility_label("Clear history…")
                    .disabled(!has_history || self.clearing);
                let button = if self.clearing { busy(button, Some("Clear history…".into()), Size::Small, true) } else { button.label("Clear history…") };
                button.dropdown_menu(move |mut menu, _, _| {
                        let item = |label: String, scope: ClearScope| {
                            let pane = pane.clone();
                            PopupMenuItem::new(label).on_click(move |_, window, cx| {
                                _ = pane.update(cx, |pane, cx| pane.confirm_clear(scope, window, cx));
                            })
                        };
                        menu = menu.item(item("All connections…".into(), ClearScope::All));
                        if !connections.is_empty() {
                            menu = menu.separator();
                        }
                        for (id, name) in &connections {
                            menu = menu.item(item(format!("{name}…"), ClearScope::Connection(*id)));
                        }
                        menu
                    })
            })
    }
}

impl Render for HistoryPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let input = |state: &Entity<InputState>, id: &'static str, width: f32, label: &'static str| {
            div().w(rems(width)).child(Input::new(state).id(id).small().text_right().font_family(theme.mono_font_family.clone()).aria_label(label))
        };
        let label_width = rems(10.5).to_pixels(window.rem_size());
        v_flex()
            .gap_4()
            .child(
                v_flex()
                    .gap_1()
                    .child(jnana_ui::system::SectionHeader::new("prefs-history", "History").large())
                    .child(div().text_xs().text_color(muted).child(
                        "Every run of every query is kept: its SQL, when it ran and how it ended. Nothing leaves this machine; history.db is readable only by you.",
                    )),
            )
            .child(
                Form::horizontal()
                    .label_width(label_width)
                    .child(
                        Field::new()
                            .label("Runs to keep")
                            .description("The oldest runs are removed first.")
                            .child(input(&self.runs, "history-runs", 8., "Runs to keep")),
                    ),
            )
            .child(self.render_usage(cx))
            .child(self.render_clear(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_read_with_or_without_separators() {
        assert_eq!(parse_count("100,000"), Some(100_000));
        assert_eq!(parse_count(" 2 500 "), Some(2_500));
        assert_eq!(parse_count("many"), None);
    }

    #[test]
    fn the_default_round_trips_through_the_field() {
        let d = HistoryLimits::default();
        assert_eq!(limits_from(&fmt::count(d.max_runs), d), d);
    }

    #[test]
    fn an_unreadable_field_keeps_the_current_limit_and_a_low_one_is_raised() {
        let d = HistoryLimits::default();
        assert_eq!(limits_from("1", d).max_runs, MIN_RUNS, "a half-typed 1 never prunes to one run");
        assert_eq!(limits_from("many", d), d);
    }

    #[test]
    fn the_usage_line_counts_runs_and_the_file() {
        let u = Usage { runs: 38_412, file_bytes: 231 * 1024 * 1024 };
        assert_eq!(usage_detail(&u), "38,412 runs · history.db 231 MB");
        assert_eq!(usage_detail(&Usage { runs: 1, file_bytes: 0 }), "1 run · history.db 0 B");
    }

    #[test]
    fn clearing_names_what_goes() {
        let (title, body) = clear_copy(ClearScope::Connection(Uuid::nil()), "shop-prod");
        assert_eq!(title, "Clear the history of shop-prod?");
        assert!(body.contains("Other connections keep theirs"));
        let (title, _) = clear_copy(ClearScope::All, "");
        assert_eq!(title, "Clear all history?");
    }
}
