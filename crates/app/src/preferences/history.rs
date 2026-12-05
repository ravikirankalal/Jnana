//! Preferences › History (phase 7, approved canvas 7.9): what History keeps
//! (runs, result size, all results), how much it holds, Keep results per
//! connection, and Clear history.
//!
//! - A limit applies when its field loses focus, on Enter, or after a pause
//!   in typing: never while a number is half typed, since lower limits prune.
//! - Keep results saves the connection's profile; an open connection follows
//!   from its next statement (the registry applies it).

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariant},
    form::{Field, Form},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
    v_flex,
};
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{ProfileEvent, ProfileStore, StatementLog};
use jnana_db::history::HistoryLimits;
use jnana_db::{Environment, History, fmt};
use jnana_ui::AppPrefs;
use uuid::Uuid;

/// A pause in typing after which a changed limit applies.
const APPLY_AFTER: Duration = Duration::from_millis(1200);
const MB: f64 = 1024.0 * 1024.0;
/// The smallest limits a field accepts: fewer runs, or results under a
/// kilobyte, would make History useless; a lower number is raised to these.
const MIN_RUNS: u64 = 100;
const MIN_RESULT_BYTES: usize = 1024;
const MIN_TOTAL_BYTES: u64 = 1024 * 1024;

/// How much History holds, read off the UI thread.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Usage {
    runs: u64,
    results: u64,
    result_bytes: u64,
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
    rows: Entity<InputState>,
    result_mb: Entity<InputState>,
    total_mb: Entity<InputState>,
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

/// Megabytes as typed: "1", "0.5", "1,024".
pub(crate) fn parse_mb(text: &str) -> Option<f64> {
    let n = text.replace([',', '_', ' ', '\u{a0}'], "").parse::<f64>().ok()?;
    (n.is_finite() && n > 0.0).then_some(n)
}

/// Megabytes for a field: "1", "0.5", "500".
pub(crate) fn mb_text(bytes: u64) -> String {
    let mb = bytes as f64 / MB;
    let text = format!("{mb:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// The limits the four fields say; a field that doesn't read as a number
/// keeps `current`'s value, and each is at least its minimum.
pub(crate) fn limits_from(runs: &str, rows: &str, result_mb: &str, total_mb: &str, current: HistoryLimits) -> HistoryLimits {
    HistoryLimits {
        max_runs: parse_count(runs).map_or(current.max_runs, |n| n.max(MIN_RUNS)),
        max_result_rows: parse_count(rows).map_or(current.max_result_rows, |n| (n as usize).max(1)),
        max_result_bytes: parse_mb(result_mb).map_or(current.max_result_bytes, |mb| ((mb * MB) as usize).max(MIN_RESULT_BYTES)),
        max_total_result_bytes: parse_mb(total_mb)
            .map_or(current.max_total_result_bytes, |mb| ((mb * MB) as u64).max(MIN_TOTAL_BYTES)),
    }
}

/// "212 MB of 500 MB used by results".
fn usage_line(used: u64, budget: u64) -> String {
    format!("{} of {} used by results", fmt::bytes(used as i64), fmt::bytes(budget as i64))
}

/// "38,412 runs · 1,904 results · history.db 231 MB".
fn usage_detail(u: &Usage) -> String {
    let plural = |n: u64, one: &str, many: &str| format!("{} {}", fmt::count(n), if n == 1 { one } else { many });
    format!("{} · {} · history.db {}", plural(u.runs, "run", "runs"), plural(u.results, "result", "results"), fmt::bytes(u.file_bytes as i64))
}

/// The share of the budget in use, 0–100, for the meter.
fn usage_percent(used: u64, budget: u64) -> f32 {
    if budget == 0 { 0.0 } else { (used as f64 / budget as f64 * 100.0).clamp(0.0, 100.0) as f32 }
}

/// The confirmation's title and description for `scope` (`name` is the
/// connection's).
pub(crate) fn clear_copy(scope: ClearScope, name: &str) -> (String, String) {
    match scope {
        ClearScope::All => (
            "Clear all history?".into(),
            "Every run of every connection and every kept result are removed from this machine. This can’t be undone.".into(),
        ),
        ClearScope::Connection(_) => (
            format!("Clear the history of {name}?"),
            format!("Every run of {name} is removed, with the results only those runs kept. Other connections keep theirs. This can’t be undone."),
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
        let rows = field(fmt::count(limits.max_result_rows as u64), window, cx);
        let result_mb = field(mb_text(limits.max_result_bytes as u64), window, cx);
        let total_mb = field(mb_text(limits.max_total_result_bytes), window, cx);
        let mut subscriptions: Vec<Subscription> = [&runs, &rows, &result_mb, &total_mb]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.schedule_apply(cx),
                    InputEvent::Blur | InputEvent::PressEnter { .. } => this.apply_now(window, cx),
                    InputEvent::Focus => {}
                })
            })
            .collect();
        // A connection added, renamed or switched elsewhere shows here too.
        subscriptions.push(cx.subscribe(&ProfileStore::global(cx), |_, _, _: &ProfileEvent, cx| cx.notify()));
        let mut this =
            Self { runs, rows, result_mb, total_mb, usage: None, clearing: false, edits: Rc::default(), _subscriptions: subscriptions };
        this.refresh_usage(cx);
        this
    }

    fn typed_limits(&self, cx: &App) -> HistoryLimits {
        let text = |input: &Entity<InputState>| input.read(cx).value().to_string();
        limits_from(
            &text(&self.runs),
            &text(&self.rows),
            &text(&self.result_mb),
            &text(&self.total_mb),
            AppPrefs::global(cx).prefs().history,
        )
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
    /// each field as it was taken: a raised minimum, separators.
    fn apply_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let limits = self.typed_limits(cx);
        self.edits.set(self.edits.get() + 1);
        apply(limits, cx);
        let shown = [
            (&self.runs, fmt::count(limits.max_runs)),
            (&self.rows, fmt::count(limits.max_result_rows as u64)),
            (&self.result_mb, mb_text(limits.max_result_bytes as u64)),
            (&self.total_mb, mb_text(limits.max_total_result_bytes)),
        ];
        for (input, text) in shown {
            if input.read(cx).value().as_ref() != text.as_str() {
                input.update(cx, |input, cx| input.set_value(text, window, cx));
            }
        }
        self.refresh_usage(cx);
    }

    /// Reads runs, results and the file's size off the UI thread.
    fn refresh_usage(&mut self, cx: &mut Context<Self>) {
        let Some(history) = history(cx) else {
            self.usage = None;
            return;
        };
        let read = cx.background_spawn(async move {
            let (results, result_bytes) = history.result_usage().unwrap_or_default();
            let path = history.path();
            let size = |p: &std::path::Path| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0);
            let mut wal = path.clone().into_os_string();
            wal.push("-wal");
            Usage { runs: history.len() as u64, results, result_bytes, file_bytes: size(&path) + size(std::path::Path::new(&wal)) }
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
                .confirm()
                .title(title.clone())
                .description(description.clone())
                .ok_text("Clear history")
                .ok_variant(ButtonVariant::Danger)
                .cancel_text("Cancel")
                .on_ok(move |_, _, cx| {
                    _ = pane.update(cx, |pane, cx| pane.clear(scope, cx));
                    true
                })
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
                    // Open result history tabs reload (they observe it).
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

    fn render_usage(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let budget = AppPrefs::global(cx).prefs().history.max_total_result_bytes;
        let usage = self.usage.unwrap_or_default();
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
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .justify_between()
                            .gap_3()
                            .text_xs()
                            .child(usage_line(usage.result_bytes, budget))
                            .when(self.usage.is_some(), |row| {
                                row.child(div().truncate().text_color(theme.muted_foreground).child(usage_detail(&usage)))
                            }),
                    )
                    // Our own meter: the kit's Progress tints its track with
                    // the bar's colour, so 419 B of 500 MB read as nearly
                    // full (module sweep). A neutral track, the used share
                    // in the accent; 6px like the kit's small bar.
                    .child({
                        let percent = usage_percent(usage.result_bytes, budget);
                        div()
                            .id("history-usage-meter")
                            .test_support()
                            .aria_label(SharedString::from(format!("Kept results, {percent:.0}% of the limit")))
                            .relative()
                            .w_full()
                            .h(rems(0.4))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(theme.muted)
                            .child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .h_full()
                                    .w(gpui_kit::relative(percent / 100.))
                                    .rounded_full()
                                    .bg(theme.primary),
                            )
                    }),
            )
            .children(path.map(|path| {
                Button::new("history-show-in-folder")
                    .outline()
                    .small()
                    .label("Show in folder")
                    .on_click(move |_, _, cx| cx.reveal_path(&path))
            }))
    }

    fn render_connections(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let profiles = ProfileStore::global(cx).read(cx).profiles().to_vec();
        let last = profiles.len().saturating_sub(1);
        v_flex()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .overflow_hidden()
            .when(profiles.is_empty(), |list| {
                list.child(div().px_3p5().py_2p5().text_sm().text_color(theme.muted_foreground).child("No connections yet."))
            })
            .children(profiles.into_iter().enumerate().map(|(ix, p)| {
                let id = p.id;
                let name = p.display_name();
                let on = p.keep_results;
                let env = p.environment.map(|env| {
                    let (color, weight) = match env {
                        Environment::Production => (theme.danger, gpui_kit::FontWeight::MEDIUM),
                        Environment::Staging => (theme.warning, gpui_kit::FontWeight::MEDIUM),
                        _ => (theme.muted_foreground, gpui_kit::FontWeight::NORMAL),
                    };
                    div().text_xs().font_weight(weight).text_color(color).child(env.label())
                });
                h_flex()
                    .h(rems(2.5))
                    .px_3p5()
                    .justify_between()
                    .gap_3()
                    .when(ix < last, |row| row.border_b_1().border_color(theme.border))
                    .child(
                        h_flex()
                            .min_w_0()
                            .items_baseline()
                            .gap_2()
                            .child(div().truncate().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child(name.clone()))
                            .children(env),
                    )
                    .child(
                        h_flex()
                            .flex_none()
                            .gap_2()
                            .child(div().text_xs().text_color(theme.muted_foreground).child(if on { "On" } else { "Off" }))
                            .child(
                                Switch::new(SharedString::from(format!("keep-results-{id}")))
                                    .checked(on)
                                    .accessibility_label(SharedString::from(format!("Keep results for {name}")))
                                    .on_change(move |on: &bool, _, cx| {
                                        ProfileStore::global(cx).update(cx, |s, cx| s.set_keep_results(id, *on, cx));
                                    }),
                            ),
                    )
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
            .child(
                Button::new("history-clear")
                    .outline()
                    .small()
                    .label("Clear history…")
                    .disabled(!has_history || self.clearing)
                    .loading(self.clearing)
                    .dropdown_menu(move |mut menu, _, _| {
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
                    }),
            )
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
                    .child(div().text_base().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("History"))
                    .child(div().text_xs().text_color(muted).child(
                        "Every run of every query is kept, with small read results. Nothing leaves this machine; history.db is readable only by you.",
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
                    )
                    .child(
                        Field::new()
                            .label("Keep a result up to")
                            .description("A larger result keeps its run record only: “Result too large to keep”.")
                            .child(
                                h_flex()
                                    .gap_2()
                                    .text_sm()
                                    .child(input(&self.rows, "history-rows", 4.8, "Rows per result"))
                                    .child("rows and")
                                    .child(input(&self.result_mb, "history-result-mb", 3.75, "Megabytes per result"))
                                    .child("MB"),
                            ),
                    )
                    .child(
                        Field::new()
                            .label("All kept results")
                            .description("The oldest results are removed first. A result shared by many runs is stored once.")
                            .child(
                                h_flex()
                                    .gap_2()
                                    .text_sm()
                                    .child(input(&self.total_mb, "history-total-mb", 4.8, "Megabytes for all results"))
                                    .child("MB"),
                            ),
                    ),
            )
            .child(self.render_usage(cx))
            .child(
                v_flex()
                    .gap_1()
                    .mt_1()
                    .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Keep results"))
                    .child(div().text_xs().text_color(muted).child(
                        "Per connection. Run records are kept for every connection either way. Turning it off keeps no new rows; results kept before stay until they are removed by the limits above.",
                    )),
            )
            .child(self.render_connections(cx))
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
        assert_eq!(parse_mb("0.5"), Some(0.5));
        assert_eq!(parse_mb("0"), None);
        assert_eq!(parse_mb("-3"), None);
    }

    #[test]
    fn megabytes_show_without_trailing_zeros() {
        assert_eq!(mb_text(1024 * 1024), "1");
        assert_eq!(mb_text(500 * 1024 * 1024), "500");
        assert_eq!(mb_text(512 * 1024), "0.5");
    }

    #[test]
    fn the_defaults_round_trip_through_the_fields() {
        let d = HistoryLimits::default();
        let back = limits_from(&fmt::count(d.max_runs), "100", &mb_text(d.max_result_bytes as u64), &mb_text(d.max_total_result_bytes), d);
        assert_eq!(back, d);
    }

    #[test]
    fn unreadable_fields_keep_the_current_limit_and_low_ones_are_raised() {
        let d = HistoryLimits::default();
        let l = limits_from("1", "", "x", "0.0001", d);
        assert_eq!(l.max_runs, MIN_RUNS, "a half-typed 1 never prunes to one run");
        assert_eq!(l.max_result_rows, d.max_result_rows);
        assert_eq!(l.max_result_bytes, d.max_result_bytes);
        assert_eq!(l.max_total_result_bytes, MIN_TOTAL_BYTES);
    }

    #[test]
    fn the_meter_reads_as_the_canvas() {
        assert_eq!(usage_line(212 * 1024 * 1024, 500 * 1024 * 1024), "212 MB of 500 MB used by results");
        let u = Usage { runs: 38_412, results: 1_904, result_bytes: 0, file_bytes: 231 * 1024 * 1024 };
        assert_eq!(usage_detail(&u), "38,412 runs · 1,904 results · history.db 231 MB");
        assert!((usage_percent(212, 500) - 42.4).abs() < 0.01);
        assert_eq!(usage_percent(1, 0), 0.0);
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
