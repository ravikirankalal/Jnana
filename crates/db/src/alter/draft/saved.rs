//! The form a draft is kept in over a restart: one line of versioned JSON.
//! Unknown fields are ignored and missing ones take their defaults; another
//! version, or a variant this build doesn't know, reads as no draft.
//!
//! Not here: where it is kept (the app's session file).

use serde::{Deserialize, Serialize};

use super::Draft;

/// The version [`Draft::to_saved`] writes.
pub const DRAFT_VERSION: u32 = 1;

#[derive(Serialize)]
struct Out<'a> {
    v: u32,
    draft: &'a Draft,
}

#[derive(Deserialize)]
struct Version {
    v: u32,
}

#[derive(Deserialize)]
struct In {
    draft: Draft,
}

impl Draft {
    /// One line of text (JSON holds no raw newline or tab).
    pub fn to_saved(&self) -> String {
        serde_json::to_string(&Out { v: DRAFT_VERSION, draft: self }).unwrap_or_default()
    }

    /// [`Draft::to_saved`] read back.
    pub fn from_saved(text: &str) -> Option<Draft> {
        let version: Version = serde_json::from_str(text).ok()?;
        if version.v != DRAFT_VERSION {
            return None;
        }
        let mut draft = serde_json::from_str::<In>(text).ok()?.draft;
        draft.reorder();
        Some(draft)
    }
}
