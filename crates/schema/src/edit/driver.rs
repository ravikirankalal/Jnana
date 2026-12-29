//! What the automation driver asks of an Edit schema tab (debug builds): the
//! calls its sheets and buttons make, and what the page then says. Apply is
//! ⌘↵ and no more: it reviews first, and a question it asks is left to the
//! user's buttons.
//!
//! Not here: drafting itself (`change`), running (`apply`), anything that
//! answers a question or skips Review.

use gpui_kit::Context;
use jnana_db::alter::{LineId, NewKey};

use super::tab::EditSchemaTab;

/// One thing done to the draft, or the Apply key.
pub enum DriverEdit {
    AddColumn { name: String, type_sql: String },
    ChangeColumn { column: String, name: Option<String>, type_sql: Option<String>, nullable: Option<bool> },
    DropColumn { column: String },
    /// `kind`: primary, unique, index or check (`columns` then holds nothing,
    /// `condition` the check).
    AddKey { kind: String, columns: Vec<String>, name: Option<String>, condition: Option<String> },
    DropKey { name: String },
    /// The Discard button: the draft is the table again.
    Discard,
    Apply,
}

/// What the page holds now.
pub struct DriverState {
    pub changes: usize,
    /// The statements, as "What runs" holds them.
    pub script: Option<String>,
    /// Asked at the Apply button, and unanswered.
    pub question: Option<String>,
    pub blocked: Option<String>,
    pub applying: bool,
    /// The last run's words.
    pub said: Option<String>,
    /// "What runs" is in sight, so Apply would send.
    pub reviewed: bool,
}

impl EditSchemaTab {
    pub fn driver_edit(&mut self, edit: DriverEdit, cx: &mut Context<Self>) -> Result<(), String> {
        if matches!(edit, DriverEdit::Apply) {
            self.press_apply(cx);
            return Ok(());
        }
        if matches!(edit, DriverEdit::Discard) {
            self.discard(cx);
            return Ok(());
        }
        if !self.editable() {
            return Err("the table is still being read, or is being applied".into());
        }
        let draft = self.draft.as_ref().ok_or("no draft")?;
        let column = |name: &str| -> Result<LineId, String> {
            draft.columns().iter().find(|c| c.value.name.eq_ignore_ascii_case(name)).map(|c| c.id).ok_or_else(|| format!("no column {name}"))
        };
        match edit {
            DriverEdit::AddColumn { name, type_sql } => self.change(cx, |draft| {
                let id = draft.add_column();
                draft.set_column_name(id, &name);
                draft.set_column_type(id, &type_sql);
            }),
            DriverEdit::ChangeColumn { column: of, name, type_sql, nullable } => {
                let id = column(&of)?;
                self.change(cx, |draft| {
                    if let Some(name) = name {
                        draft.set_column_name(id, &name);
                    }
                    if let Some(type_sql) = type_sql {
                        draft.set_column_type(id, &type_sql);
                    }
                    if let Some(nullable) = nullable {
                        draft.set_nullable(id, nullable);
                    }
                });
            }
            DriverEdit::DropColumn { column: of } => {
                let id = column(&of)?;
                self.change(cx, |draft| draft.drop_column(id));
            }
            DriverEdit::AddKey { kind, columns, name, condition } => {
                let what = match kind.as_str() {
                    "primary" => NewKey::Primary,
                    "unique" => NewKey::Unique,
                    "index" => NewKey::Index,
                    "check" => NewKey::Check,
                    other => return Err(format!("kind {other}: primary, unique, index or check")),
                };
                let on: Vec<(LineId, bool)> = columns.iter().map(|c| column(c).map(|id| (id, false))).collect::<Result<_, _>>()?;
                self.change(cx, |draft| {
                    let id = draft.add_key(what);
                    if !on.is_empty() {
                        draft.set_key_columns(id, &on);
                    }
                    if let Some(condition) = condition {
                        draft.set_check(id, &condition);
                    }
                    if let Some(name) = name {
                        draft.set_key_name(id, &name);
                    }
                });
            }
            DriverEdit::DropKey { name } => {
                let id = draft
                    .keys()
                    .iter()
                    .map(|k| k.id)
                    .find(|id| draft.key_name(*id).eq_ignore_ascii_case(&name))
                    .ok_or_else(|| format!("no key or index {name}"))?;
                self.change(cx, |draft| draft.drop_key(id));
            }
            DriverEdit::Discard | DriverEdit::Apply => {}
        }
        Ok(())
    }

    pub fn driver_state(&self, cx: &Context<Self>) -> DriverState {
        DriverState {
            changes: self.changes(),
            script: self.shown_plan().filter(|plan| !plan.is_empty()).map(|plan| plan.script()),
            question: self.applying.guard_open.then(|| self.question(cx).map(|q| q.question.to_string())).flatten(),
            blocked: self.blocked(cx),
            applying: self.is_applying(),
            said: self.applying.said.as_ref().map(|(_, words)| words.to_string()),
            reviewed: self.panel_shown,
        }
    }
}
