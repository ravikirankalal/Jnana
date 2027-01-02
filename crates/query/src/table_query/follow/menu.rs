//! The follow menu (board `foreign-keys`, "Where a row leads"): where a row
//! points, the rows that point to it, what is still being read or couldn't be,
//! and "Count rows": one count at a time, in Activity, stopped by Esc and by
//! closing the menu.
//!
//! Not here: going where a line says (`super`), reading the keys
//! (`jnana_connections::keys`), the rows' look (`jnana_ui::system`).

use gpui_kit::{DismissEvent, FocusHandle, KeyDownEvent, Point};
use jnana_connections::{ForeignKeys, Known};
use jnana_ui::system::{EmptyState, ErrorNote, LoadingRow, MenuRow, SectionHeader, divider};

use super::*;

/// The open menu, where it is, and its dismissal.
pub(in crate::table_query) type OpenFollowMenu = (Entity<FollowMenu>, Point<Pixels>, Subscription);

/// How far a line's count has come.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Count {
    Waiting,
    Counting,
    Rows(u64),
    /// The server's words.
    Failed(String),
}

/// A line that goes somewhere.
struct Line {
    label: String,
    hint: String,
    to: Dest,
}

/// What the menu says of a row, as things stand.
#[derive(Default)]
struct Said {
    out: Vec<Line>,
    incoming: Vec<Line>,
    /// What is being read ("Looking in other schemas…").
    reading: Option<&'static str>,
    /// Why keys couldn't be read: the server's words.
    failed: Option<SharedString>,
    /// Both ways are read and there are none.
    none: Option<String>,
    /// There are keys, but this row's hold NULL.
    nowhere: bool,
}

impl ResultsControls {
    fn said_of(&self, row: usize, cx: &App) -> Said {
        let mut said = Said::default();
        let (Some(table), Some(connection), Some(grid)) = (self.table.as_ref(), self.connection, self.grid()) else { return said };
        let grid = grid.read(cx).delegate();
        let (schema, name) = (table.target.schema.as_str(), table.target.name.as_str());
        let keys = ForeignKeys::global(cx).read(cx);
        let out = keys.out_of(connection, schema, name);
        let into = keys.into(connection, schema, name);
        // Its own schema's until every schema's are in.
        let pointing = match &into {
            Known::Known(_) => into.clone(),
            _ => keys.into_so_far(connection, schema, name),
        };
        for read in [&out, &into] {
            match read {
                Known::Failed(why) => said.failed = Some(why.clone()),
                // A read that failed has said why; that stands.
                Known::NotAsked => said.failed = said.failed.or_else(|| Some("Not connected: the keys weren’t read.".into())),
                _ => {}
            }
        }
        said.reading = match (&out, &into) {
            (Known::Reading, _) => Some("Reading the keys…"),
            (_, Known::Reading) => Some("Looking in other schemas…"),
            _ => None,
        };
        if let Known::Known(out) = &out {
            said.out = out
                .iter()
                .filter_map(|key| {
                    let dest = out_dest(key, values(grid, row, &key.from_cols)?);
                    let label = format!("{} {}", label(schema, &key.to), super::said(&dest.filters));
                    Some(Line { label, hint: key.from_cols.join(", "), to: dest })
                })
                .collect();
        }
        if let Known::Known(pointing) = &pointing {
            said.incoming = pointing
                .iter()
                .filter_map(|key| {
                    let filters = equal(&key.from_cols, values(grid, row, &key.to_cols)?);
                    let to = Dest { target: TableTarget::new(key.from.0.clone(), key.from.1.clone()), filters, outgoing: false };
                    Some(Line { label: format!("{} by {}", label(schema, &key.from), key.from_cols.join(", ")), hint: String::new(), to })
                })
                .collect();
        }
        if let (Known::Known(out), Known::Known(into)) = (&out, &into) {
            if out.is_empty() && into.is_empty() {
                let mut words = format!("The database declares none on {name}, and none that point to it.");
                if table.engine == Engine::Postgres {
                    words.push_str(" A partition’s keys are on the whole table: partitions’ copies aren’t read.");
                }
                said.none = Some(words);
            } else {
                said.nowhere = said.out.is_empty() && said.incoming.is_empty();
            }
        }
        said
    }

    /// Opens the menu of data row `row` at `at`. Every schema's keys are
    /// read now, if they weren't, for the rows that point here.
    pub(super) fn open_follow_menu(&mut self, row: usize, new_tab: bool, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(table), Some(connection)) = (self.table.as_ref(), self.connection) else { return };
        let schema = table.target.schema.clone();
        ForeignKeys::global(cx).update(cx, |k, cx| {
            k.want(connection, &schema, cx);
            k.want_all(connection, cx);
        });
        self.show_follow_menu(row, new_tab, at, window, cx);
    }

    /// Shows the menu with what is held of the keys, reading nothing.
    pub(super) fn show_follow_menu(&mut self, row: usize, new_tab: bool, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity();
        let menu = cx.new(|cx| FollowMenu::new(&me, row, new_tab, cx));
        menu.read(cx).focus.clone().focus(window, cx);
        let subscription = cx.subscribe_in(&menu, window, |this, _, _: &DismissEvent, window, cx| {
            this.follow_menu = None;
            if let Some(grid) = this.grid() {
                grid.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        self.follow_menu = Some((menu, at, subscription));
        cx.notify();
    }

    /// The open follow menu, drawn over everything.
    pub(in crate::table_query) fn render_follow_menu(&self) -> Option<AnyElement> {
        let (menu, at, _) = self.follow_menu.as_ref()?;
        Some(gpui_kit::deferred(gpui_kit::anchored().position(*at).snap_to_window().child(menu.clone())).with_priority(1).into_any_element())
    }
}

pub(in crate::table_query) struct FollowMenu {
    controls: WeakEntity<ResultsControls>,
    row: usize,
    new_tab: bool,
    selected: usize,
    focus: FocusHandle,
    /// Each incoming line's count, by its words.
    counts: std::collections::HashMap<String, Count>,
    /// The counting under way; dropping it cancels the statement.
    counting: Option<Task<()>>,
    _subscriptions: [Subscription; 2],
}

impl gpui_kit::EventEmitter<DismissEvent> for FollowMenu {}

impl FollowMenu {
    fn new(controls: &Entity<ResultsControls>, row: usize, new_tab: bool, cx: &mut Context<Self>) -> Self {
        let subscriptions = [cx.observe(controls, |_, _, cx| cx.notify()), cx.observe(&ForeignKeys::global(cx), |_, _, cx| cx.notify())];
        Self {
            controls: controls.downgrade(),
            row,
            new_tab,
            selected: 0,
            focus: cx.focus_handle(),
            counts: Default::default(),
            counting: None,
            _subscriptions: subscriptions,
        }
    }

    fn said(&self, cx: &App) -> Said {
        self.controls.upgrade().map_or_else(Said::default, |c| c.read(cx).said_of(self.row, cx))
    }

    /// Lines the keyboard walks: each place, then Count rows.
    fn len(said: &Said) -> usize {
        said.out.len() + said.incoming.len() + usize::from(!said.incoming.is_empty())
    }

    fn activate(&mut self, ix: usize, window: &mut Window, cx: &mut Context<Self>) {
        let said = self.said(cx);
        let places = said.out.len() + said.incoming.len();
        if ix >= places {
            if ix < Self::len(&said) {
                match self.counting {
                    Some(_) => self.stop_counting(cx),
                    None => self.count(said.incoming, window, cx),
                }
            }
            return;
        }
        let Some(to) = said.out.into_iter().chain(said.incoming).nth(ix).map(|line| line.to) else { return };
        let (controls, new_tab) = (self.controls.clone(), self.new_tab);
        self.stop_counting(cx);
        cx.emit(DismissEvent);
        window.defer(cx, move |window, cx| {
            _ = controls.update(cx, |this, cx| this.go(to, new_tab, window, cx));
        });
    }

    fn stop_counting(&mut self, cx: &mut Context<Self>) {
        self.counting = None;
        self.counts.retain(|_, count| matches!(count, Count::Rows(_) | Count::Failed(_)));
        cx.notify();
    }

    /// Counts the rows of each line, one statement at a time.
    fn count(&mut self, lines: Vec<Line>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(controls) = self.controls.upgrade() else { return };
        if let Some(why) = controls.update(cx, |c, cx| c.held(cx)) {
            for line in lines {
                self.counts.insert(line.label.clone(), Count::Failed(format!("Not run: {why}.")));
            }
            cx.notify();
            return;
        }
        let (engine, tab, style, acquire) = {
            let this = controls.read(cx);
            let Some(engine) = this.table.as_ref().map(|t| t.engine) else { return };
            let tab = this.tab.clone();
            let style = this.literal_style(cx);
            (engine, tab.entity_id().as_u64(), style, controls.update(cx, |c, cx| c.acquire(cx)))
        };
        let mut work = Vec::new();
        for line in lines {
            let target = TableRef::new(line.to.target.schema().to_string(), line.to.target.name().to_string());
            let query = TableQuery { filters: line.to.filters, style, ..TableQuery::default() };
            let sql = jnana_db::sql::table_count_query(engine, &target, &query);
            self.counts.insert(line.label.clone(), Count::Waiting);
            work.push((line.label, sql));
        }
        let Some(Ok(acquire)) = acquire else {
            for count in self.counts.values_mut() {
                *count = Count::Failed("The connection is closed.".into());
            }
            cx.notify();
            return;
        };
        controls.update(cx, |c, cx| c.ran_on_server(cx));
        self.counting = Some(cx.spawn_in(window, async move |this, cx| {
            let lease = acquire.await;
            for (label, sql) in work {
                if this.update(cx, |this, cx| this.set_count(&label, Count::Counting, cx)).is_err() {
                    return;
                }
                let count = match &lease {
                    Ok(lease) => {
                        let connection: std::sync::Arc<jnana_db::UserSession> = (**lease).clone();
                        let request = RunRequest { tab: Some(tab), ..RunRequest::of(jnana_db::Who::Jnana(None)) };
                        // Jnana's own SQL: in Activity, not in History. The
                        // handle lives as long as this task.
                        let (_handle, done) = connection.start_script_unrecorded(&sql, 1, request);
                        match done.await {
                            Ok(Gated::Ran(results)) => match results.into_iter().next().map(|r| r.outcome) {
                                Some(Outcome::Rows(rs)) => match rs.cell(0, 0).and_then(|v| v.parse().ok()) {
                                    Some(n) => Count::Rows(n),
                                    None => Count::Failed("The server returned no count.".into()),
                                },
                                Some(Outcome::Error(e) | Outcome::Unknown(e)) => Count::Failed(e),
                                _ => Count::Failed("The server returned no count.".into()),
                            },
                            Ok(Gated::Refused(refusal)) => Count::Failed(refusal.message),
                            Ok(Gated::NeedsConfirmation(_)) => Count::Failed("The count needs a confirmation it can’t ask for.".into()),
                            Err(e) => Count::Failed(e.to_string()),
                        }
                    }
                    Err(e) => Count::Failed(e.to_string()),
                };
                if this.update(cx, |this, cx| this.set_count(&label, count, cx)).is_err() {
                    return;
                }
            }
            _ = this.update(cx, |this, cx| {
                this.counting = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn set_count(&mut self, label: &str, count: Count, cx: &mut Context<Self>) {
        self.counts.insert(label.to_string(), count);
        cx.notify();
    }

    fn on_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let count = Self::len(&self.said(cx));
        match event.keystroke.key.as_str() {
            "up" => self.selected = self.selected.checked_sub(1).unwrap_or(count.saturating_sub(1)),
            "down" => self.selected = if self.selected + 1 >= count { 0 } else { self.selected + 1 },
            "enter" | "space" => self.activate(self.selected, window, cx),
            "escape" => self.escape(cx),
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    /// Esc: the counts left are stopped; with none, the menu closes.
    fn escape(&mut self, cx: &mut Context<Self>) {
        match self.counting {
            Some(_) => self.stop_counting(cx),
            None => cx.emit(DismissEvent),
        }
    }

    fn row(&self, ix: usize, label: String, cx: &mut Context<Self>) -> MenuRow {
        MenuRow::new(format!("follow-line-{ix}"), label)
            .highlighted(ix == self.selected)
            .on_click(cx.listener(move |this, _, window, cx| this.activate(ix, window, cx)))
    }
}

impl gpui_kit::Render for FollowMenu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let said = self.said(cx);
        let theme = cx.theme().clone();
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut ix = 0;
        let places = said.out.len();
        if places > 0 {
            rows.push(SectionHeader::new("follow-out", "This row points to").into_any_element());
        }
        for line in &said.out {
            rows.push(self.row(ix, line.label.clone(), cx).hint(line.hint.clone()).into_any_element());
            ix += 1;
        }
        if !said.incoming.is_empty() {
            if places > 0 {
                rows.push(divider("").into_any_element());
            }
            rows.push(SectionHeader::new("follow-in", "Rows that point to it").into_any_element());
        }
        for line in &said.incoming {
            let row = self.row(ix, line.label.clone(), cx);
            let row = match self.counts.get(&line.label) {
                None => row,
                Some(Count::Waiting) => row.hint("waiting"),
                Some(Count::Counting) => row.hint("counting…"),
                Some(Count::Rows(1)) => row.hint("1 row"),
                Some(Count::Rows(n)) => row.hint(format!("{} rows", jnana_db::fmt::count(*n))),
                Some(Count::Failed(why)) => row.hint("couldn’t count").note(why.clone()),
            };
            rows.push(row.into_any_element());
            ix += 1;
        }
        if let Some(reading) = said.reading {
            rows.push(LoadingRow::new(reading).id("follow-reading").into_any_element());
        }
        if let Some(why) = said.failed {
            rows.push(ErrorNote::new("follow-failed", "Couldn’t read the keys").body(why).into_any_element());
        }
        if said.nowhere {
            rows.push(MenuRow::new("follow-nowhere", "NULL points to no row").disabled(true).into_any_element());
        }
        if let Some(words) = said.none {
            rows.push(EmptyState::new("follow-none", AppIcon::Follow, "No foreign keys found").description(words).inline().into_any_element());
        }
        if !said.incoming.is_empty() {
            rows.push(divider("").into_any_element());
            let words = if self.counting.is_some() { "Stop counting" } else { "Count rows" };
            rows.push(self.row(ix, words.to_string(), cx).into_any_element());
        }
        v_flex()
            .id("follow-menu")
            .test_support()
            .key_context("FollowMenu")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            // Esc is the menu's, never the tab's run behind it.
            .on_action(cx.listener(|this, _: &jnana_ui::actions::CancelRun, _, cx| this.escape(cx)))
            .on_mouse_down_out(cx.listener(|_, _, _, cx| cx.emit(DismissEvent)))
            .w(rems(18.))
            .max_h(rems(28.))
            .overflow_y_scroll()
            .p_1()
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .border_1()
            .border_color(theme.border)
            .rounded(theme.radius_lg)
            .shadow_md()
            .children(rows)
    }
}
