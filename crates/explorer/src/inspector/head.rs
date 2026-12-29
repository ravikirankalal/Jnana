//! The panel's head (the table, which is the button that chooses another, and
//! its commands), the line that says why this table is shown, and the foot
//! with the table's size and comment.
//!
//! Not here: the list the name opens (`chooser`), the chosen column
//! (`columns`).

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::label::Label;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    TestSupportExt as _, div, rems,
};
use jnana_db::{ObjectKind, fmt};
use jnana_ui::AppIcon;
use jnana_ui::intent::{Intent, TabTarget};
use jnana_ui::system::{Band, IconButton, MetaLine, ObjectHead};

use super::{Inspector, TableName};

impl Inspector {
    fn close_button(cx: &mut Context<Self>) -> IconButton {
        IconButton::new("inspector-close", AppIcon::Close, "Close details").on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::HideDetails)))
    }

    pub(super) fn render_head(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((connection, schema, name)) = self.object.clone() else {
            return Band::header("inspector-header")
                .child(Label::new("Details").id("inspector-title").flex_1().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD))
                .child(Self::close_button(cx))
                .into_any_element();
        };
        let choose = cx.listener(|this, _, window, cx| match this.chooser.open {
            true => this.close_chooser(window, cx),
            false => this.open_chooser(window, cx),
        });
        let mut head = ObjectHead::new("inspector-header", self.kind, name.clone(), choose)
            .meta([schema.clone()])
            .choosing(self.chooser.open)
            .shortcut(Box::new(jnana_ui::actions::ChooseDetailsTable));
        // The rows of a table that isn't the tab in front.
        if self.front_table != Some(TableName { schema: schema.clone(), name: name.clone() }) {
            let (schema, name) = (schema.clone(), name.clone());
            head = head.command(
                IconButton::new("inspector-open-rows", AppIcon::Table, "Show rows").on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(Intent::OpenTable { connection, schema: schema.clone(), name: name.clone() })
                })),
            );
        }
        // Tables only: a view is a query.
        if self.kind == ObjectKind::Table {
            head = head.command(
                IconButton::new("inspector-edit-schema", AppIcon::Write, "Edit schema")
                    .on_click(cx.listener(|this, _, _, cx| this.edit_schema(None, cx))),
            );
        }
        head.command(
            IconButton::new("inspector-refresh", AppIcon::Refresh, "Read the details again from the server")
                .loading(self.reading())
                .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
        )
        .command(Self::close_button(cx))
        .into_any_element()
    }

    /// Why this table is shown, while it isn't simply the front tab's.
    pub(super) fn render_why(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (connection, schema, name) = self.object.clone()?;
        let shown = TableName { schema, name: name.clone() };
        let words: SharedString = if self.chosen {
            match &self.front_table {
                Some(front) if *front == shown => return None,
                Some(front) => format!("Stays on {name}. The tab in front is {}.", front.name).into(),
                None => format!("Stays on {name}, whatever tab is in front.").into(),
            }
        } else {
            format!("From tab {}, the last table tab you used", self.from_tab.as_ref()?).into()
        };
        let link = cx.theme().primary;
        let button = match self.chosen {
            true => Button::new("inspector-follow")
                .label("Follow tabs")
                .on_click(cx.listener(move |_, _, _, cx| cx.emit(Intent::FollowTabs { connection }))),
            false => Button::new("inspector-go-to-tab")
                .label("Go to tab")
                .on_click(cx.listener(|_, _, _, cx| cx.emit(Intent::GoToTab(TabTarget::LastTableTab)))),
        };
        let pin = self.chosen.then(|| div().flex_none().child(Icon::new(AppIcon::Pin).xsmall()));
        Some(
            Band::sub_header("inspector-from-tab")
                .filled()
                .child(h_flex().flex_1().min_w_0().gap_1p5().children(pin).child(Label::new(words).id("inspector-why").min_w_0().truncate().text_xs()))
                .child(button.ghost().xsmall().text_color(link))
                .into_any_element(),
        )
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
