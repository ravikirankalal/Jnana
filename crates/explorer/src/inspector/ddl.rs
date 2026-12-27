//! The DDL place: the server's definition (or the one built from the
//! catalog), to copy or to open in a query tab, not run.
//!
//! Not here: reading it (the parent).

use gpui_kit::component::input::Editor;
use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, h_flex, v_flex};
use gpui_kit::{AnyElement, ClipboardItem, Context, IntoElement, ParentElement as _, Styled as _, Window, div, relative, rems};
use jnana_db::{DetailsPart, TableDetails};
use jnana_ui::AppIcon;
use jnana_ui::intent::Intent;
use jnana_ui::system::{IconButton, LoadingRow};

use super::Inspector;

impl Inspector {
    fn ddl_text(&self) -> Option<String> {
        self.has(DetailsPart::Ddl).then(|| self.details().and_then(|d| d.ddl.clone().ok())).flatten()
    }

    /// The editor holds what is shown (setting it needs the window).
    pub(super) fn fill_ddl(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.ddl_text().unwrap_or_default();
        if self.ddl_in_editor.as_deref() != Some(text.as_str()) {
            self.ddl.update(cx, |editor, cx| editor.set_value(text.clone(), window, cx));
            self.ddl_in_editor = Some(text);
        }
    }

    pub(super) fn render_ddl(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let reading = !self.has(DetailsPart::Ddl);
        let composed = self
            .object
            .as_ref()
            .and_then(|o| self.connections.read(cx).profile(o.0))
            .is_some_and(|p| p.engine.capabilities().ddl_source == jnana_db::DdlSource::Composed);
        let theme = cx.theme();
        let from = match d.ddl {
            _ if reading => "Reading the server’s definition…",
            // PostgreSQL has no DDL function: Jnana composes it.
            Ok(_) if composed => "Built from the catalog",
            Ok(_) => "The server’s own definition",
            Err(_) => "Definition unavailable",
        };
        let mut bar = h_flex()
            .flex_none()
            .w_full()
            .h(rems(2.4))
            .pl(rems(0.75))
            .pr(rems(0.375))
            .gap_1()
            .border_b_1()
            .border_color(theme.border)
            .child(Label::new(from).id("inspector-ddl-from").flex_1().min_w_0().truncate().text_xs().text_color(theme.muted_foreground));
        if !reading && d.ddl.is_ok() {
            bar = bar
                .child(IconButton::in_bar("inspector-copy-ddl", AppIcon::Copy, "Copy the DDL").on_click(cx.listener(|this, _, _, cx| {
                    if let Some(text) = this.ddl_text() {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                })))
                .child(IconButton::in_bar("inspector-open-ddl", AppIcon::Query, "Open in a query tab, not run").on_click(cx.listener(|this, _, _, cx| {
                    if let (Some(sql), Some((connection, _, _))) = (this.ddl_text(), this.object.clone()) {
                        cx.emit(Intent::OpenSql { connection, sql, run: false });
                    }
                })));
        }
        let body = match &d.ddl {
            _ if reading => LoadingRow::new("Loading DDL…").id("inspector-ddl-loading").into_any_element(),
            Ok(_) => div()
                .flex_1()
                .min_h_0()
                .bg(theme.background)
                .child(Editor::new(&self.ddl).readonly(true).bordered(false).h(relative(1.)))
                .into_any_element(),
            Err(e) => div().p_3().text_xs().text_color(theme.danger).child(e.clone()).into_any_element(),
        };
        v_flex().flex_1().min_h_0().w_full().child(bar).child(body).into_any_element()
    }
}
