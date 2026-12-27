//! The page around the two sides: the path row, what is said over the sheets
//! (reading, failed, someone else's changes), the narrow window, and the keys
//! an open field would take for itself.
//!
//! Not here: the sheets (`sheets`), the statements (`runs`), what the keys do
//! (`keys`, `typing`).

use gpui_kit::base::ElementExt as _;
use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Enter, Escape, IndentInline, MoveDown, MoveUp, OutdentInline};
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, Context, Focusable as _, InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, rems,
};
use jnana_connections::ConnectionRegistry;
use jnana_db::alter::DraftLine;
use jnana_ui::AppIcon;
use jnana_ui::actions::DRAFT_BOX_CONTEXT;
use jnana_ui::system::{
    Caption, EmptyState, ErrorNote, IconButton, LoadingRow, PanelFilterField, SegmentedChoice, Tag, Tone,
};

use super::grid::{self, Sheet, Takes};
use super::panel;
use super::tab::{EditSchemaEvent, EditSchemaTab};

/// Below this the table and what runs take turns.
const NARROW: f32 = 62.5;

impl EditSchemaTab {
    /// "shop / public /", as a table tab's path says it.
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
        format!("{} /", parts.join(" / ")).into()
    }

    fn path_row(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let (border, muted) = (theme.border, theme.muted_foreground);
        let finding = self.find.read(cx).is_open(cx);
        let exists = !self.is_new_table();
        h_flex()
            .flex_none()
            .w_full()
            .h(jnana_ui::BAR_HEIGHT)
            .px_3()
            .gap_1()
            .items_center()
            .border_b_1()
            .border_color(border)
            .text_xs()
            .child(Label::new(self.path(cx)).id("edit-schema-path").text_color(muted))
            .child(Label::new(self.title()).id("edit-schema-path-table"))
            .children(self.is_production(cx).then(|| Tag::new("Production").tone(Tone::Danger)))
            .child(div().flex_1())
            .children(finding.then(|| div().w(rems(16.)).child(PanelFilterField::new("edit-schema-find-field", &self.find))))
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
            })
            .into_any_element()
    }

    /// What has to be said over the sheets: they are never passed off for the
    /// table as it is when they aren't.
    fn notes(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut notes: Vec<AnyElement> = Vec::new();
        let lost = ConnectionRegistry::global(cx).read(cx).is_lost(self.connection);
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
            notes.push(note.fix("Retry", cx.listener(|this, _, _, cx| this.refresh(cx))).into_any_element());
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
                        .fix("Retry", cx.listener(|this, _, _, cx| this.refresh(cx))),
                )
                .into_any_element()
        } else if ConnectionRegistry::global(cx).read(cx).is_lost(self.connection) {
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
        ConnectionRegistry::global(cx).update(cx, |registry, cx| registry.connect(connection, cx));
    }

    /// The lines of a statement the server refused.
    fn refused_lines(&self) -> Vec<DraftLine> {
        let Some((plan, report)) = &self.applying.last else { return Vec::new() };
        let failed = plan.steps.iter().zip(&report.steps).filter(|(_, state)| matches!(state, jnana_db::alter::StepState::Failed { .. }));
        failed.flat_map(|(step, _)| step.lines.clone()).collect()
    }

    fn body(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let narrow = self.width.is_some_and(|width| width < rems(NARROW).to_pixels(window.rem_size()));
        let refused = self.refused_lines();
        if panel::IN_PANEL {
            return div().flex().flex_1().min_h_0().w_full().child(self.sheets(&refused, cx)).into_any_element();
        }
        if !narrow {
            let sheets = self.sheets(&refused, cx);
            return h_flex().flex_1().min_h_0().w_full().items_stretch().child(sheets).child(self.right(cx)).into_any_element();
        }
        let (_, bar, plan) = self.runs(true, cx);
        let statements = self.plan.as_ref().and_then(|plan| plan.as_ref().ok()).map_or(0, |plan| plan.steps.len());
        let this = cx.weak_entity();
        let views = SegmentedChoice::new("edit-schema-views", usize::from(self.show_runs), move |view, _, cx| {
            _ = this.update(cx, |this, cx| {
                this.keep(cx);
                this.show_runs = view == 1;
                cx.notify();
            })
        })
        .option("Table")
        .option(format!("What runs ({statements})"));
        let shown = match self.show_runs {
            true => div().flex_1().min_h_0().w_full().child(plan).into_any_element(),
            false => div().flex().flex_1().min_h_0().w_full().child(self.sheets(&refused, cx)).into_any_element(),
        };
        v_flex()
            .flex_1()
            .min_h_0()
            .w_full()
            .child(h_flex().flex_none().w_full().px_3().pt_2().child(views))
            .child(bar)
            .child(shown)
            .into_any_element()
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
        let path = self.path_row(cx);
        let (notes, body) = match self.instead(cx) {
            Some(state) => (Vec::new(), state),
            None => (self.notes(cx), self.body(window, cx)),
        };
        let typing = self.cursor.field.is_some();
        // A box is turned, not typed into: there Tab is the page's, not the
        // window's "next control".
        let on_box = !typing && self.focus.is_focused(window) && self.on_box();
        let (view, known) = (cx.weak_entity(), self.width);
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
            .children((!notes.is_empty()).then(|| v_flex().flex_none().w_full().px_3().py_1().gap_1().children(notes)))
            .child(body)
            // Draws again only when the width changed.
            .on_prepaint(move |bounds, window, cx| {
                let width = bounds.size.width;
                if known != Some(width) {
                    let view = view.clone();
                    window.defer(cx, move |_, cx| {
                        _ = view.update(cx, |this, cx| {
                            this.width = Some(width);
                            cx.notify();
                        });
                    });
                }
            })
    }
}
