//! `EditSchemaTab`: the tab of one table's draft for its whole life: what the
//! window makes, names, keeps over a restart, asks about before closing and
//! hears from.
//!
//! Not here: what the draft holds and what its changes are
//! (`jnana_db::alter`), the tab bar, the closing dialog and the session file
//! (`jnana`).

use gpui_kit::{
    Context, EventEmitter, FocusHandle, Focusable, InteractiveElement as _, IntoElement, Render, SharedString, Styled as _, Window, div,
};
use jnana_db::alter::Draft;
use uuid::Uuid;

/// What the tab asks or tells the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditSchemaEvent {
    /// What [`EditSchemaTab::draft_to_save`], the title or the count of
    /// changes give is different: the window keeps its session.
    DraftChanged,
    /// Something ran, or may have: what shows this table reads it again.
    /// `was`: its name before, empty for a table just created; the tab's
    /// [`EditSchemaTab::name`] is its name now.
    TableChanged { was: SharedString },
    /// This table's schema tab.
    ShowSchema,
    /// This table's table tab, filtered to the rows in the way when a
    /// condition is given.
    ShowRows { filter: Option<String> },
}

pub struct EditSchemaTab {
    connection: Uuid,
    schema: SharedString,
    /// The table's name on the server; empty for one not created yet.
    name: SharedString,
    focus: FocusHandle,
    draft: Option<Draft>,
    /// The column to select once the table is read.
    wanted_column: Option<SharedString>,
}

impl EventEmitter<EditSchemaEvent> for EditSchemaTab {}

impl Focusable for EditSchemaTab {
    fn focus_handle(&self, _: &gpui_kit::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EditSchemaTab {
    /// The tab of a table that exists. Nothing is read before it is drawn.
    pub fn new(connection: Uuid, schema: SharedString, name: SharedString, _window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self { connection, schema, name, focus: cx.focus_handle(), draft: None, wanted_column: None }
    }

    /// The same page for a table to be created in `schema`.
    pub fn new_table(connection: Uuid, schema: SharedString, window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::new(connection, schema, SharedString::default(), window, cx)
    }

    /// Takes back the draft the session file kept, before the first draw. It
    /// is compared with the table when the tab is shown. Text this build
    /// can't read is dropped.
    pub fn set_kept_draft(&mut self, saved: &str, cx: &mut Context<Self>) {
        self.draft = Draft::from_saved(saved);
        cx.notify();
    }

    /// The draft for the session file, one line; `None` when there is nothing
    /// to keep.
    pub fn draft_to_save(&self) -> Option<String> {
        self.draft.as_ref().filter(|draft| worth_keeping(draft)).map(Draft::to_saved)
    }

    pub fn connection(&self) -> Uuid {
        self.connection
    }

    pub fn schema(&self) -> &SharedString {
        &self.schema
    }

    /// Empty for a table not created yet.
    pub fn name(&self) -> &SharedString {
        &self.name
    }

    pub fn is_new_table(&self) -> bool {
        self.name.is_empty()
    }

    /// "orders"; "New table" until a new table has a name.
    pub fn title(&self) -> SharedString {
        let typed = self.draft.as_ref().map(Draft::name).filter(|name| !name.is_empty());
        match (self.is_new_table(), typed) {
            (false, _) => self.name.clone(),
            (true, Some(name)) => name.to_string().into(),
            (true, None) => "New table".into(),
        }
    }

    /// "orders, edit schema".
    pub fn full_title(&self) -> SharedString {
        format!("{}, edit schema", self.title()).into()
    }

    /// How many lines of the table the draft changes.
    pub fn changes(&self) -> usize {
        self.draft.as_ref().map_or(0, |draft| draft.changed_lines().len())
    }

    /// Statements are on their way: the tab is not closed meanwhile.
    pub fn is_applying(&self) -> bool {
        false
    }

    /// What to ask before closing the tab; `None` when it closes at once.
    pub fn close_question(&self) -> Option<SharedString> {
        let draft = self.draft.as_ref().filter(|draft| worth_keeping(draft))?;
        if draft.is_new_table() {
            return Some("Discard the new table?".into());
        }
        Some(format!("Discard {} to {}?", counted(self.changes()), self.name).into())
    }

    /// One line for agents, which only see the tab.
    pub fn agent_line(&self) -> SharedString {
        let waiting = match self.changes() {
            _ if self.is_new_table() => "not created yet".to_string(),
            0 => "no changes waiting".to_string(),
            1 => "1 change waiting for the user".to_string(),
            n => format!("{n} changes waiting for the user"),
        };
        format!("{}, {waiting}", self.full_title()).into()
    }

    /// Opened from one of the table's columns: that line is selected.
    pub fn select_column(&mut self, column: SharedString, cx: &mut Context<Self>) {
        self.wanted_column = Some(column);
        cx.notify();
    }

    /// The window's Refresh: the table is read again and the draft put on it.
    pub fn refresh(&mut self, cx: &mut Context<Self>) {
        cx.notify();
    }
}

/// Whether the draft holds something the user did.
fn worth_keeping(draft: &Draft) -> bool {
    if draft.is_new_table() { *draft != Draft::new_table(draft.base().clone()) } else { !draft.is_unchanged() }
}

fn counted(changes: usize) -> String {
    if changes == 1 { "1 change".to_string() } else { format!("{changes} changes") }
}

impl Render for EditSchemaTab {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().track_focus(&self.focus)
    }
}
