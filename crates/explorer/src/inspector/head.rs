//! The panel's head (the table, which is the button that chooses another, and
//! its commands) and the foot with the table's size and comment.
//!
//! Not here: the list the name opens (`chooser`), the chosen column
//! (`columns`).

use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div, rems,
};
use jnana_db::fmt;
use jnana_ui::AppIcon;
use jnana_ui::system::{Band, IconButton, MetaLine, ObjectHead, Tone};

use super::Inspector;

impl Inspector {
    pub(super) fn render_head(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((_, schema, name)) = self.object.clone() else {
            return Band::header("inspector-header")
                .child(Label::new("Details").id("inspector-title").flex_1().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD))
                .into_any_element();
        };
        let choose = cx.listener(|this, _, window, cx| match this.chooser.open {
            true => this.close_chooser(window, cx),
            false => this.open_chooser(window, cx),
        });
        // Its rows and Edit schema are in the Database tree's menu, the
        // palette and the tab's menu.
        let head = ObjectHead::new("inspector-header", self.kind, name, choose)
            .within(schema)
            .choosing(self.chooser.open)
            .shortcut(Box::new(jnana_ui::actions::ChooseDetailsTable));
        // Every column's name, once they are read.
        let head = match self.details().is_some_and(|d| !d.columns.is_empty()) {
            true => {
                let copied = self.copied_all();
                head.command(
                    IconButton::in_bar("inspector-copy-names", if copied { AppIcon::Copied } else { AppIcon::Copy }, if copied { "Copied all names" } else { "Copy all column names" })
                        .tone(if copied { Tone::Success } else { Tone::Normal })
                        .on_click(cx.listener(|this, _, _, cx| this.copy(None, cx))),
                )
            }
            false => head,
        };
        head.command(
                IconButton::in_bar("inspector-refresh", AppIcon::Refresh, "Read the details again from the server")
                    .loading(self.reading())
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .into_any_element()
    }

    /// The table's comment, its rows and its size.
    pub(super) fn render_foot(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let d = self.details()?;
        let mut facts = Vec::new();
        if let Some(n) = d.row_estimate {
            facts.push(format!("{} {}", fmt::estimate(n), fmt::noun(n.max(0) as u64, "row")));
        }
        if let Some(b) = d.size_bytes {
            facts.push(fmt::bytes(b));
        }
        let comment = d.comment.clone().filter(|comment| !comment.trim().is_empty());
        if facts.is_empty() && comment.is_none() {
            return None;
        }
        let theme = cx.theme();
        let comment = comment.map(|comment| {
            let whole: SharedString = comment.clone().into();
            div()
                .id("inspector-table-comment")
                .test_support()
                .aria_label(SharedString::from(format!("Comment: {comment}")))
                .w_full()
                .truncate()
                .child(comment.lines().next().unwrap_or_default().to_string())
                .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
        });
        Some(
            v_flex()
                .flex_none()
                .w_full()
                .gap_1()
                .px(rems(0.75))
                .py_1p5()
                .text_xs()
                .text_color(theme.muted_foreground)
                .border_t_1()
                .border_color(theme.border)
                .children(comment)
                .children((!facts.is_empty()).then(|| MetaLine::new("inspector-footer-facts").items(facts)))
                .into_any_element(),
        )
    }
}
