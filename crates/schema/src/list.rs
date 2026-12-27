//! The same relations as rows, under "Points to" and "Pointed to by"; and,
//! while a column is looked for, the columns that match, which the list
//! otherwise leaves to Table details.
//!
//! Not here: who is related (`arrange`), when the list shows (`view`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::v_flex;
use gpui_kit::{AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _, StatefulInteractiveElement as _, Styled as _, div};
use jnana_ui::system::{Caption, ListRow, MapRead, MapSide, SectionHeader};

use crate::arrange::Related;
use crate::tab::SchemaTab;

fn keys_said(keys: &[(String, String)]) -> String {
    keys.iter().map(|(from, to)| format!("{from} → {to}")).collect::<Vec<_>>().join(", ")
}

impl SchemaTab {
    /// "2 tables", or that it isn't known yet.
    fn counted(&self, tables: usize) -> String {
        match self.keys_read() {
            MapRead::Reading => "reading keys…".into(),
            MapRead::Failed => "keys not read".into(),
            MapRead::Done if tables == 1 => "1 table".into(),
            MapRead::Done => format!("{tables} tables"),
        }
    }

    fn related_row(&self, id: String, at: usize, related: &Related, cx: &mut Context<Self>) -> AnyElement {
        let table = related.id();
        ListRow::new(id, related.words.clone())
            .meta([keys_said(&related.keys)])
            .selected(self.picked == Some(at))
            .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                this.picked = Some(at);
                cx.notify();
                if event.click_count() == 2 {
                    this.open(&table, cx);
                }
            }))
            .into_any_element()
    }

    pub(crate) fn render_list(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.query(cx).is_some() {
            let matches: Vec<(String, String)> = self.matches(cx).iter().map(|c| (c.name.clone(), c.data_type.clone())).collect();
            if !matches.is_empty() {
                rows.push(SectionHeader::new("schema-list-columns", "Columns").into_any_element());
                for (n, (name, type_name)) in matches.into_iter().enumerate() {
                    rows.push(ListRow::new(format!("schema-column-{n}"), name).meta([type_name]).into_any_element());
                }
            }
        }
        let out_at = rows.len();
        let relations = &self.relations;
        let out_count = relations.out.len() + usize::from(!relations.itself.is_empty());
        rows.push(SectionHeader::new("schema-list-out", "Points to").meta(self.counted(out_count)).into_any_element());
        for (n, related) in relations.out.iter().enumerate() {
            rows.push(self.related_row(format!("schema-out-{n}"), n, related, cx));
        }
        if !relations.itself.is_empty() {
            rows.push(ListRow::new("schema-itself", self.name().clone()).meta([keys_said(&relations.itself)]).into_any_element());
        }
        let in_at = rows.len();
        rows.push(SectionHeader::new("schema-list-in", "Pointed to by").meta(self.counted(relations.into.len())).into_any_element());
        for (n, related) in relations.into.iter().enumerate() {
            rows.push(self.related_row(format!("schema-in-{n}"), relations.out.len() + n, related, cx));
        }
        if self.keys_read() == MapRead::Done && out_count == 0 && relations.into.is_empty() {
            let words = format!("No foreign keys: {} points to no table, and none points to it.", self.name());
            rows.push(div().px_2().child(Caption::new("schema-no-relations", words)).into_any_element());
        }
        if let Some(side) = self.reveal.take() {
            self.scroll.scroll_to_top_of_item(match side {
                MapSide::Out => out_at,
                MapSide::In => in_at,
            });
        }
        // The rows are the scroll's own children: it is brought to a heading.
        v_flex()
            .id("schema-list")
            .test_support()
            .size_full()
            .px_2()
            .pb_3()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows)
            .into_any_element()
    }
}
