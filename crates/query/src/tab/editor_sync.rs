//! Keeping the tab in step with its editor and its connection: the title,
//! the statements split from the text and the marks over it (extra keywords,
//! the cursor statement's gutter band), the connection registry's events,
//! the tab's own "Jnana stopped the run" rows and its engine.
//!
//! Not here: the editor's gutter badges ([`super::gutter`]), the file the
//! text saves to ([`super::file_tab`]), the run ([`super::run`]).

use super::*;

impl QueryTab {
    pub(super) fn compute_title(&self, cx: &App) -> SharedString {
        if let Some(title) = &self.custom_title {
            return title.clone();
        }
        // A table tab is named after its table (and the one its trail shows);
        // the schema is in the path bar.
        if let Some(title) = self.trail_title() {
            return title;
        }
        // A query tab with one named statement takes its name (phase 12).
        if let Some(name) = self.title_from_name() {
            return name;
        }
        // A script is named after its file, unless the name is only the one
        // Jnana gave it (`Query 6.sql`). Such a tab is named as it was before
        // there was a file, so that closing it and opening it again, which
        // may be what makes the file, changes nothing.
        let file_name = self.file.as_ref().and_then(|f| f.file_name());
        if !self.needs_name()
            && let Some(name) = file_name.clone()
        {
            return name;
        }
        // The text's own name: its first statement's, else its comment.
        if let Some(name) = self.statements.get(0).and_then(|s| s.name()) {
            return SharedString::from(name.to_string());
        }
        if let Some(comment) = derive_title(&self.editor.read(cx).value()) {
            return comment.into();
        }
        match file_name {
            Some(file) => file.strip_suffix(".sql").map_or_else(|| file.clone(), |stem| SharedString::from(stem.to_string())),
            None => format!("Query {}", self.number).into(),
        }
    }

    pub(super) fn update_title(&mut self, cx: &mut Context<Self>) {
        let title = self.compute_title(cx);
        if title != self.title {
            self.title = title;
            cx.emit(QueryTabEvent::TitleChanged);
        }
    }

    pub(super) fn on_connections_event(&mut self, _: &Entity<ConnectionRegistry>, event: &RegistryEvent, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(event, RegistryEvent::ActiveChanged(_)) {
            self.refresh_text_marks(cx);
        }
        let RegistryEvent::StatusChanged(id) = event else { return };
        self.settle_reconnecting(*id, cx);
        self.on_session_status(*id, window, cx);
        let Some(kind) = self.pending else { return };
        if self.connection(cx) != Some(*id) {
            return;
        }
        match ConnectionRegistry::global(cx).read(cx).status(*id) {
            ConnStatus::Connected => {
                self.pending = None;
                self.resume(kind, window, cx);
            }
            ConnStatus::Failed(e) => {
                self.pending = None;
                // That run is over: its agent's reason goes with it.
                self.next_run_reason = None;
                // Named, as board q23-not-sent shows: with several
                // connections open, "Couldn't connect" alone doesn't say
                // which one wouldn't (QA 24).
                let title = match ConnectionRegistry::global(cx).read(cx).profile(*id).map(|p| p.display_name()) {
                    Some(name) if !name.is_empty() => format!("Couldn’t connect to {name}"),
                    _ => "Couldn’t connect".to_string(),
                };
                // The statement the run would have sent first, under the
                // row: the summary row stands for statement 1, so without
                // it the user is told a statement wasn't sent and never
                // shown which (QA 24).
                let sql = match kind {
                    RunKind::Numbered(n) => self.statement_sql(n, cx),
                    RunKind::Range(first, _) => self.statement_sql(first, cx),
                    RunKind::Script => self.statement_sql(0, cx),
                    RunKind::Statement | RunKind::Table => None,
                };
                let by = ConnectionRegistry::global(cx).read(cx).failed_by(*id);
                self.show_driver_problem(&title, by, e, sql, cx);
            }
            // The user cancelled the connect: the run that waited for it is
            // not sent, now or when the connection is opened later.
            ConnStatus::Idle => {
                self.pending = None;
                self.next_run_reason = None;
                self.show_problem("Not connected", Some("Connecting was cancelled: nothing was sent.".into()), cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Jnana itself stopped the run, in Jnana's own words ("Choose a
    /// connection first"). Nothing was sent, so there is no run row to read
    /// it under: the tab says it in its own Activity (phase 23).
    pub(super) fn show_problem(&mut self, title: &str, body: Option<String>, cx: &mut Context<Self>) {
        self.messages = vec![Message::new(Tone::Error, title, body.clone()).with_problem(messages::Problem::Connect)];
        self.push_not_sent(not_sent::jnana_problem(title, body.as_deref()), cx);
        self.give_rows_keyboard_back_if_idle(cx);
        cx.notify();
    }

    /// A connect that failed: the driver's own text, quoted as the
    /// driver's, with Reconnect and run again (phase 23). `sql`: the
    /// statement that never went, under the row as board `q23-not-sent`
    /// shows and as a refusal's row already does (QA 24).
    pub(super) fn show_driver_problem(&mut self, title: &str, by: jnana_db::Speaker, error: String, sql: Option<String>, cx: &mut Context<Self>) {
        self.messages = vec![Message::new(Tone::Error, title, Some(error.clone())).with_problem(messages::Problem::Connect)];
        self.push_not_sent(not_sent::from_driver(title, by, &error).statement(sql), cx);
        self.give_rows_keyboard_back_if_idle(cx);
        cx.notify();
    }

    /// The engine the tab's SQL is written for: its connection's; `None`
    /// without one (no dialect-specific behaviour).
    pub(super) fn engine(&self, cx: &App) -> Option<Engine> {
        self.connection(cx).and_then(|id| ConnectionRegistry::global(cx).read(cx).profile(id).map(|p| p.engine))
    }

    /// The text changed by an edit (typing, paste, Format SQL, an insert):
    /// what was run is stale, the gutter's ✓ and ✗ go, and the file saves.
    pub(super) fn on_text_edited(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ran_range.clear(cx);
        if self.agent_text.as_deref() != Some(self.editor.read(cx).value().as_ref()) {
            self.agent_range.clear(cx);
            self.agent_text = None;
            // Not the agent's own edit: the user's (typing, paste, Format).
            self.last_user_edit = Some(std::time::Instant::now());
        }
        self.file_marks = false;
        // Splitting again also updates the title (a query's name).
        self.refresh_text_marks(cx);
        self.schedule_save(window, cx);
    }

    /// Splits the text into statements again and recolours what the grammar
    /// misses: after an edit, a reload or a change of engine.
    pub(super) fn refresh_text_marks(&mut self, cx: &mut Context<Self>) {
        self.text_revision += 1;
        let engine = self.engine(cx);
        let settings = self.server_settings(cx);
        self.statements = {
            let text = self.editor.read(cx).value();
            Statements::parse_in(&text, engine, settings)
        };
        self.mark_extra_keywords(cx);
        self.cursor_statement = None;
        self.sync_cursor_statement(cx);
        // A one-statement tab's title is its query's name (phase 12).
        self.update_title(cx);
        cx.notify();
    }

    /// Follows the cursor to its statement and tints that statement's
    /// stretch of the gutter.
    pub(super) fn sync_cursor_statement(&mut self, cx: &mut Context<Self>) {
        let cursor = self.editor.read(cx).cursor();
        let current = self.statements.at_cursor(cursor);
        let range = current.and_then(|ix| self.statements.get(ix)).map(|s| s.range().clone());
        // Compared with what was set last, never with what the editor holds:
        // it clips a range to its text, and setting notifies the editor,
        // which calls this again, for ever where the two can't match.
        if current == self.cursor_statement && range == self.band_set {
            return;
        }
        self.cursor_statement = current;
        self.band_set = range.clone();
        let color = gutter::band_color(cx);
        self.gutter_band.set(range.into_iter().map(|r| GutterDecoration::new(r).with_color(color)).collect(), cx);
        cx.notify();
    }

    /// Colours multi-word clauses the grammar does not know, for the tab's
    /// engine, and puts double-quoted identifiers back in ink: the grammar
    /// (tree-sitter-sequel) parses `"Quoted"` as a literal, so the theme
    /// gives it the string colour. Single-quoted strings keep it, and so do
    /// MySQL's double-quoted strings (the tokenizer reads them as strings).
    pub(super) fn mark_extra_keywords(&self, cx: &mut Context<Self>) {
        const MAX_BYTES: usize = 256 * 1024;
        let engine = self.engine(cx);
        let text = self.editor.read(cx).value();
        let Some(style) = cx.theme().highlight_theme.style("keyword") else { return };
        let ink = gpui_kit::HighlightStyle { color: Some(cx.theme().foreground), ..Default::default() };
        let (marks, quoted) = if text.len() <= MAX_BYTES {
            let marks = engine.map(|e| extra_keyword_ranges(&text, e)).unwrap_or_default();
            // Without a connection, SQL's standard: "x" is an identifier.
            (marks, quoted_ident_ranges(&text, engine.unwrap_or(Engine::Postgres)))
        } else {
            (Vec::new(), Vec::new())
        };
        let decorations = marks
            .into_iter()
            .map(|r| TextDecoration::new(r, style))
            .chain(quoted.into_iter().map(|r| TextDecoration::new(r, ink)))
            .collect();
        self.keyword_marks.set(decorations, cx);
    }

    /// The editor lost focus: its completion overlay and the suggestions go.
    pub(super) fn on_editor_focus_out(&mut self, cx: &mut Context<Self>) {
        self.dismiss_completions(cx);
        self.clear_suggestions(cx);
    }

    pub(super) fn dismiss_completions(&self, cx: &mut Context<Self>) {
        self.editor.update(cx, |editor, cx| editor.dismiss_completion_overlay(cx));
    }
}
