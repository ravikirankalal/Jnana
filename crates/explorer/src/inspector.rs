//! The inspector pane: details of one table or view (Columns, Indexes,
//! Constraints, DDL), shown at the right edge of the window (⌘I).
//!
//! v2 contract (the shell mounts it; the data-side owner fills it in):
//! `Inspector::new`, `Inspector::show`, `Inspector::object`, and
//! `ExplorerEvent::ShowDetails` from the tree.

use gpui_kit::component::ActiveTheme as _;
use gpui_kit::{Context, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div};
use uuid::Uuid;

/// The object the inspector shows: connection, schema, name.
pub type InspectedObject = (Uuid, SharedString, SharedString);

pub struct Inspector {
    object: Option<InspectedObject>,
}

impl Inspector {
    pub fn new(_window: &mut Window, _cx: &mut Context<Self>) -> Self {
        Self { object: None }
    }

    /// Shows `schema.name` of `connection`, loading its details.
    pub fn show(&mut self, connection: Uuid, schema: SharedString, name: SharedString, cx: &mut Context<Self>) {
        self.object = Some((connection, schema, name));
        cx.notify();
    }

    pub fn object(&self) -> Option<&InspectedObject> {
        self.object.as_ref()
    }
}

impl Render for Inspector {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .p_3()
            .text_sm()
            .text_color(cx.theme().muted_foreground)
            .child("Select a table to see its details.")
    }
}
