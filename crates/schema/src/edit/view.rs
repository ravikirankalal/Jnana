//! The page laid out: the path row with the draft's status, what is said over
//! the sheets (reading, failed, someone else's changes), the name, the columns
//! over the tabs' sheet, and the keys an open field would take for itself.
//!
//! Not here: the sheets (`sheets`), the statements (`runs`, `panel`), what the
//! keys do (`keys`, `typing`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp, OutdentInline};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, FontWeight, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window,
    div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::alter::{DraftLine, StepState};
use jnana_ui::AppIcon;
use jnana_ui::actions::DRAFT_BOX_CONTEXT;
use jnana_ui::system::{
    BottomLine, Caption, DraftSplit, DraftStatus, EmptyState, ErrorNote, IconButton, LoadingRow, PanelFilterField, Tag, Tone,
};

use super::grid::{self, Sheet, Takes};
use super::refusals::Refusal;
use super::tab::{EditSchemaEvent, EditSchemaTab};
use super::words;

impl EditSchemaTab {
    /// "shop / public", as a table tab's path says it.
    fn path(&self, cx: &App) -> SharedString {
        let mut parts: Vec<String> = Vec::new();
        if let Some(profile) = ConnectionRegistry::global(cx).read(cx).profile(self.connection) {
            let name = profile.display_name();
            let database_is_schema = self.schema.eq_ignore_ascii_case(&profile.database);
            parts.push(name.clone());
            if !profile.database.is_empty() && profile.database != name && !database_is_schema {
                parts.push(profile.database.clone());
            }
        }
        if !self.schema.is_empty() {
            parts.push(self.schema.to_string());
        }
        parts.join(" / ").into()
    }

    /// What waits or runs, said in the path row; `None` while nothing does.
    fn status(&self, refusals: &[Refusal], cx: &mut Context<Self>) -> Option<DraftStatus> {
        const ID: &str = "edit-schema-draft";
        if let Some(run) = &self.applying.run {
            // The open panel says it and has its own Stop.
            if self.panel_shown {
                return None;
            }
            let at = run.states.iter().position(|state| matches!(state, StepState::Running)).map_or(1, |at| at + 1);
            let says = run.refused.as_ref().map_or_else(|| format!("Running {at} of {}", run.states.len()), |refused| refused.to_string());
            return Some(DraftStatus::new(ID, says).on_stop(cx.listener(|this, _, _, cx| this.stop(cx))));
        }
        let changes = self.changes();
        // Told on opening, before the work.
        let no_right = self.no_right(cx);
        if changes == 0 && no_right.is_none() {
            return None;
        }
        let says = match &no_right {
            Some(why) => format!("{why} You can draft and copy the SQL."),
            // Its lines aren't changes to anything yet.
            None if self.is_new_table() => "New table".to_string(),
            None => words::counted(changes, "change", "changes"),
        };
        let mut status = DraftStatus::new(ID, says);
        if let Some(first) = refusals.first() {
            let (at, count) = (first.at, refusals.len());
            status = status.refusal(format!("{count} will be refused"), cx.listener(move |this, _, window, cx| this.go(at, window, cx)));
        }
        if changes > 0 {
            status = status.on_discard(cx.listener(|this, _, window, cx| {
                this.focus.focus(window, cx);
                this.discard(cx);
            }));
            if !self.panel_shown {
                status = status.review("Review SQL", cx.listener(|this, _, _, cx| this.review(cx)));
            }
        }
        Some(status)
    }

    /// The statements come into sight; nothing runs.
    pub(super) fn review(&mut self, cx: &mut Context<Self>) {
        if !self.keep(cx) || (self.changes() == 0 && self.runnable().is_none()) {
            return;
        }
        self.check_again(cx);
        cx.emit(EditSchemaEvent::ShowRuns);
        cx.notify();
    }

    fn path_row(&self, refusals: &[Refusal], cx: &mut Context<Self>) -> AnyElement {
        let status = self.status(refusals, cx);
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let finding = self.find.read(cx).is_open(cx);
        let exists = !self.is_new_table();
        h_flex()
            .flex_none()
            .w_full()
            .h(jnana_ui::BAR_HEIGHT)
            .px_5()
            .gap_2()
            .items_center()
            .border_b_1()
            .border_color(border)
            .text_xs()
            .child(div().flex_none().child(Label::new(self.path(cx)).id("edit-schema-path").text_color(muted)))
            .children(self.is_production(cx).then(|| Tag::new("Production").tone(Tone::Danger)))
            .child(div().flex_1())
            .children(status)
            .children(finding.then(|| div().w(rems(16.)).child(PanelFilterField::new("edit-schema-find-field", &self.find))))
            .child(
                h_flex()
                    .flex_none()
                    .gap_1()
                    .child(
                        IconButton::in_bar("edit-schema-find", AppIcon::Search, "Find a column")
                            .on_click(cx.listener(|this, _, window, cx| this.open_find(window, cx))),
                    )
                    .when(exists, |row| {
                        row.child(
                            IconButton::in_bar("edit-schema-map", AppIcon::SchemaMap, "Show schema")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(EditSchemaEvent::ShowSchema))),
                        )
                        .child(
                            IconButton::in_bar("edit-schema-rows", AppIcon::Table, "Show rows")
                                .on_click(cx.listener(|_, _, _, cx| cx.emit(EditSchemaEvent::ShowRows { filter: None }))),
                        )
                    }),
            )
            .into_any_element()
    }

    /// What has to be said over the sheets: they are never passed off for the
    /// table as it is when they aren't.
    fn notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes: Vec<AnyElement> = Vec::new();
        let lost = ConnectionRegistry::global(cx).read(cx).connection_lost(self.connection);
        if lost {
            notes.push(Caption::new("edit-schema-lost", "The connection was lost: shown as last read. Your draft stays.").into_any_element());
        } else if !self.server.connected(self.connection, cx) {
            notes.push(Caption::new("edit-schema-offline", "Not connected: shown as last read. Your draft stays.").into_any_element());
        } else if self.is_reading() {
            notes.push(LoadingRow::new(format!("Reading {} again…", self.title())).id("edit-schema-reading-again").into_any_element());
        }
        if let Some(name) = self.taken.as_ref().filter(|name| self.draft.as_ref().is_some_and(|draft| draft.name() == name.as_str())) {
            let words = format!("{}.{name} exists now. A run that was cut off may have created it.", self.schema);
            let open = IconButton::labelled("edit-schema-open-it", AppIcon::Table, "Open it").on_click(cx.listener(|this, _, _, cx| this.open_taken(cx)));
            notes.push(h_flex().gap_2().items_center().child(Caption::new("edit-schema-taken", words)).child(open).into_any_element());
        }
        if self.unfinished {
            let words = format!("A change to {} was running when Jnana closed. It is read and compared before anything else.", self.title());
            notes.push(Caption::new("edit-schema-unfinished", words).into_any_element());
        }
        if let Some(why) = &self.reading.error {
            let title = format!("Couldn’t read {} again: shown as last read", self.title());
            let note = ErrorNote::new("edit-schema-stale", title).body(why.clone());
            notes.push(note.fix("Try again", cx.listener(|this, _, _, cx| this.refresh(cx))).into_any_element());
        }
        for (n, words) in self.reading.notes.iter().enumerate() {
            notes.push(Caption::new(SharedString::from(format!("edit-schema-note-{n}")), words.clone()).into_any_element());
        }
        for (n, words) in self.applying.differs.iter().enumerate() {
            notes.push(Caption::new(SharedString::from(format!("edit-schema-differs-{n}")), words.clone()).into_any_element());
        }
        notes
    }

    /// Whether the selected cell is one that is turned (Key, Not null).
    fn on_box(&self) -> bool {
        let (Some(draft), Some(offer)) = (&self.draft, &self.reading.offer) else { return false };
        grid::takes(draft, offer, self.cursor.at) == Takes::Toggle
    }

    /// A new table opens with its name open to be typed, unless the keyboard
    /// is somewhere else (a dialog, another field).
    fn offer_the_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if window.focused(cx).is_some() && !self.focus.contains_focused(window, cx) {
            return;
        }
        self.cursor.at = grid::at(Sheet::Table, 0, grid::TABLE_NAME);
        self.open(None, window, cx);
    }

    /// What stands in place of the page while there is no table to show.
    fn instead(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.draft.is_some() && self.reading.offer.is_some() {
            return None;
        }
        let name = self.title();
        let connection = self.connection_name(cx);
        let kept = self.draft.is_some();
        let kept_words = if kept { " Your draft is kept." } else { "" };
        let state = if let Some(why) = &self.reading.error {
            div()
                .max_w(rems(48.))
                .child(
                    ErrorNote::new("edit-schema-failed", format!("Couldn’t read {name}"))
                        .body(format!("{why}{kept_words}"))
                        .fix("Try again", cx.listener(|this, _, _, cx| this.refresh(cx))),
                )
                .into_any_element()
        } else if ConnectionRegistry::global(cx).read(cx).connection_lost(self.connection) {
            EmptyState::new("edit-schema-unreadable", AppIcon::Write, "The connection was lost")
                .description(format!("{name} is read when {connection} is back.{kept_words}"))
                .into_any_element()
        } else if !self.server.connected(self.connection, cx) {
            EmptyState::new("edit-schema-unreadable", AppIcon::Write, format!("{connection} isn’t connected"))
                .description(format!("Connect to read {name}.{kept_words}"))
                .action("edit-schema-connect", "Connect", cx.listener(|this, _, _, cx| this.connect(cx)))
                .into_any_element()
        } else {
            LoadingRow::new(format!("Reading {name}…")).id("edit-schema-reading").into_any_element()
        };
        Some(v_flex().size_full().items_center().justify_center().p_4().child(state).into_any_element())
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        let connection = self.connection;
        ConnectionRegistry::global(cx).update(cx, |registry, cx| {
            registry.connect(connection, jnana_connections::Asked::ByPerson, cx)
        });
    }

    /// The lines of a statement the server refused.
    pub(super) fn refused_lines(&self) -> Vec<DraftLine> {
        let Some((plan, report)) = &self.applying.last else { return Vec::new() };
        let failed = plan.steps.iter().zip(&report.steps).filter(|(_, state)| matches!(state, StepState::Failed { .. }));
        failed.flat_map(|(step, _)| step.lines.clone()).collect()
    }

    /// The name, the columns over the tabs' sheet, and the line under them.
    fn body(&self, refusals: &[Refusal], cx: &mut Context<Self>) -> (AnyElement, AnyElement) {
        let refused = self.refused_lines();
        let title = self.title_line(cx);
        let count = self.draft.as_ref().map_or(0, |draft| draft.columns().len());
        let columns = self.columns_sheet(refusals, &refused, cx);
        let tabs = self.key_tabs(refusals, cx);
        let keys = self.keys_sheet(refusals, &refused, cx);
        let muted = cx.theme().muted_foreground;
        let heading = h_flex()
            .flex_none()
            .h(rems(1.9))
            .gap_2()
            .items_center()
            .child(Label::new("Columns").id("edit-schema-columns-title").text_base().font_weight(FontWeight::SEMIBOLD))
            .child(Label::new(count.to_string()).id("edit-schema-columns-count").text_sm().text_color(muted));
        let upper = v_flex().size_full().min_h_0().gap_1p5().pb_1().child(heading).child(columns);
        let lower = v_flex().size_full().min_h_0().gap_1p5().child(tabs).child(keys);
        let page = v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .px_5()
            .pt_3()
            .pb_3()
            .gap_2()
            // The name's own padding, so it starts where the table does.
            .child(div().flex_none().w_full().ml(rems(-0.5)).child(title))
            .child(div().flex_1().min_h_0().w_full().child(DraftSplit::new("edit-schema-split", upper, lower, &self.share)));
        let bottom = BottomLine::new().hint(Some(self.hint(refusals, cx)));
        (page.into_any_element(), bottom.into_any_element())
    }
}

impl Render for EditSchemaTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Read on the first draw: a tab restored behind another costs nothing.
        if !self.drawn {
            self.drawn = true;
            cx.defer_in(window, |this, _, cx| this.read(cx));
        }
        let unnamed = self.draft.as_ref().is_some_and(|draft| draft.name().is_empty());
        if !self.name_offered && self.reading.done && self.is_new_table() && unnamed {
            self.name_offered = true;
            cx.defer_in(window, |this, window, cx| this.offer_the_name(window, cx));
        }
        let instead = self.instead(cx);
        let refusals = if instead.is_none() { self.refusals(cx) } else { Vec::new() };
        let path = self.path_row(&refusals, cx);
        let (notes, body, bottom) = match instead {
            Some(state) => (Vec::new(), state, None),
            None => {
                let (page, bottom) = self.body(&refusals, cx);
                (self.notes(cx), page, Some(bottom))
            }
        };
        let typing = self.cursor.field.is_some();
        // A box is turned, not typed into: there Tab is the page's, not the
        // window's "next control".
        let on_box = !typing && self.focus.is_focused(window) && self.on_box();
        v_flex()
            .id("edit-schema-tab")
            .test_support()
            .key_context(if on_box { DRAFT_BOX_CONTEXT } else { "EditSchemaTab" })
            // The same two actions a field has for Tab.
            .when(on_box || typing, |page| {
                page.capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
                    cx.stop_propagation();
                    this.aside(false, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &OutdentInline, window, cx| {
                    cx.stop_propagation();
                    this.aside(true, window, cx);
                }))
            })
            .track_focus(&self.focus_handle(cx))
            .size_full()
            .bg(cx.theme().background)
            .on_key_down(cx.listener(|this, event, window, cx| this.on_key(event, window, cx)))
            .when(typing, |page| {
                page.capture_action(cx.listener(|this, action: &Enter, window, cx| {
                    cx.stop_propagation();
                    if action.secondary {
                        this.focus.focus(window, cx);
                        this.press_apply(cx);
                    } else {
                        this.enter(window, cx);
                    }
                }))
                .capture_action(cx.listener(|this, _: &MoveDown, window, cx| {
                    cx.stop_propagation();
                    this.arrow(true, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &MoveUp, window, cx| {
                    cx.stop_propagation();
                    this.arrow(false, window, cx);
                }))
                .capture_action(cx.listener(|this, _: &Escape, window, cx| {
                    cx.stop_propagation();
                    this.escape(window, cx);
                }))
            })
            .child(path)
            .children((!notes.is_empty()).then(|| v_flex().flex_none().w_full().px_5().py_1().gap_1().children(notes)))
            .child(body)
            .children(bottom)
    }
}
