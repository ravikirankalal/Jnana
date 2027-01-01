//! "Keys & indexes": where the table's keys lead, what points here, the
//! indexes and the checks, two lines each.
//!
//! Not here: reading the keys that point here
//! (`jnana_connections::ForeignKeys`), the line's look (`ListRow`, `LeadsTo`).

use gpui_kit::component::label::Label;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, v_flex};
use gpui_kit::{AnyElement, App, Context, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, div};
use jnana_connections::{ForeignKeys, Known};
use jnana_db::{ConstraintKind, TableDetails, fmt};
use jnana_ui::intent::Intent;
use jnana_ui::system::{ColumnsHeading, ErrorNote, LeadsTo, ListRow, LoadingRow, MarkColumn, Tone};
use jnana_ui::{Accent, AppIcon};

use super::columns::referenced;
use super::{Inspector, TableName};

/// One line: what it is over, what is said of it, where it leads, its size.
struct Key {
    over: String,
    said: String,
    table: Option<TableName>,
    size: Option<String>,
    icon: AppIcon,
    ink: gpui_kit::Hsla,
}

fn rule(name: &str, on_delete: Option<&str>) -> String {
    match on_delete {
        Some(rule) => format!("{name} · on delete {}", rule.to_lowercase()),
        None => name.to_string(),
    }
}

impl Inspector {
    fn leads(&self, d: &TableDetails, cx: &App) -> Vec<Key> {
        let ink = Accent::ForeignKey.color(cx);
        d.constraints
            .iter()
            .filter(|c| c.kind == ConstraintKind::ForeignKey)
            .map(|c| Key {
                over: c.columns.join(", "),
                said: rule(&c.name, c.on_delete.as_deref()),
                table: c.references.as_deref().and_then(|r| referenced(r, &d.schema)).map(|(table, _)| table),
                size: None,
                icon: AppIcon::ForeignKey,
                ink,
            })
            .collect()
    }

    fn points_here(&self, cx: &App) -> Known<Vec<Key>> {
        let Some((connection, schema, name)) = &self.object else { return Known::NotAsked };
        let ink = Accent::ForeignKey.color(cx);
        match ForeignKeys::global(cx).read(cx).into(*connection, schema, name) {
            Known::Known(into) => Known::Known(
                into.iter()
                    .map(|key| Key {
                        over: key.from_cols.join(", "),
                        said: rule(&key.name, key.on_delete.as_deref()),
                        table: Some(TableName { schema: key.from.0.clone().into(), name: key.from.1.clone().into() }),
                        size: None,
                        icon: AppIcon::ForeignKey,
                        ink,
                    })
                    .collect(),
            ),
            Known::NotAsked => Known::NotAsked,
            Known::Reading => Known::Reading,
            Known::Failed(why) => Known::Failed(why),
        }
    }

    fn indexes(&self, d: &TableDetails, cx: &App) -> Vec<Key> {
        let muted = cx.theme().muted_foreground;
        let primary = Accent::PrimaryKey.color(cx);
        d.indexes
            .iter()
            .map(|index| {
                let what = if index.primary {
                    " · primary key"
                } else if index.unique {
                    " · unique"
                } else {
                    ""
                };
                let method = index.method.as_deref().map(|method| format!(" · {method}")).unwrap_or_default();
                Key {
                    over: index.columns.clone(),
                    said: format!("{}{what}{method}", index.name),
                    table: None,
                    size: index.size_bytes.map(fmt::bytes),
                    icon: if index.primary { AppIcon::PrimaryKey } else { AppIcon::Index },
                    ink: if index.primary { primary } else { muted },
                }
            })
            .collect()
    }

    /// Checks, and what else the engine holds the rows to.
    fn checks(&self, d: &TableDetails, cx: &App) -> Vec<Key> {
        let muted = cx.theme().muted_foreground;
        d.constraints
            .iter()
            .filter(|c| matches!(c.kind, ConstraintKind::Check | ConstraintKind::Other))
            .map(|c| Key {
                over: c.definition.strip_prefix("CHECK ").unwrap_or(&c.definition).replace('\n', " "),
                said: c.name.clone(),
                table: None,
                size: None,
                icon: AppIcon::Checks,
                ink: muted,
            })
            .collect()
    }

    /// How many lines the place has, once it is read.
    pub(super) fn key_count(&self, cx: &App) -> Option<usize> {
        let d = self.details()?;
        if !self.place_shown().parts().iter().chain(super::Place::Keys.parts()).all(|part| self.has(*part)) {
            return None;
        }
        let here = match self.points_here(cx) {
            Known::Known(keys) => keys.len(),
            _ => 0,
        };
        Some(self.leads(d, cx).len() + here + self.indexes(d, cx).len() + self.checks(d, cx).len()).filter(|n| *n > 0)
    }

    fn key_line(&self, group: &str, n: usize, key: Key, cx: &mut Context<Self>) -> AnyElement {
        let id = SharedString::from(format!("inspector-key-{group}-{n}"));
        let mut row = ListRow::new(id.clone(), key.over)
            .mono()
            .leading(MarkColumn::new(Icon::new(key.icon).xsmall().text_color(key.ink)))
            .summary(Tone::Muted, key.said);
        if let (Some(table), Some((connection, _, _))) = (key.table, self.object.as_ref()) {
            let connection = *connection;
            row = row.after_title(LeadsTo::new(
                SharedString::from(format!("{id}-leads")),
                table.name.clone(),
                cx.listener(move |_, _, _, cx| cx.emit(Intent::ChooseDetails { connection, schema: table.schema.clone(), name: table.name.clone() })),
            ));
        }
        if let Some(size) = key.size {
            row = row.trailing(Label::new(size).id(SharedString::from(format!("{id}-size"))).text_xs().text_color(cx.theme().muted_foreground));
        }
        div().w_full().px_1().child(row).into_any_element()
    }

    pub(super) fn render_keys(&self, d: &TableDetails, cx: &mut Context<Self>) -> AnyElement {
        let heading = |title: &str| ColumnsHeading::new(SharedString::from(format!("inspector-keys-{title}")), title.to_string()).into_any_element();
        let mut out: Vec<AnyElement> = Vec::new();
        let leads = self.leads(d, cx);
        let here = self.points_here(cx);
        let groups = [("leads", "Leads to", leads), ("here", "Points here", Vec::new()), ("index", "Indexes", self.indexes(d, cx)), ("check", "Checks", self.checks(d, cx))];
        let mut said = false;
        let mut here = Some(here);
        for (group, title, mut keys) in groups {
            if group == "here" {
                match here.take() {
                    Some(Known::Known(found)) => keys = found,
                    Some(Known::Failed(why)) => {
                        let note = ErrorNote::new("inspector-points-failed", "Couldn’t read what points here")
                            .body(why)
                            .fix("Try again", cx.listener(|this, _, _, cx| {
                                if let Some((connection, _, _)) = this.object.clone() {
                                    ForeignKeys::global(cx).update(cx, |keys, cx| keys.want_all(connection, cx));
                                }
                            }));
                        out.extend([heading(title), div().px_3().child(note).into_any_element()]);
                        said = true;
                        continue;
                    }
                    _ => {
                        out.extend([heading(title), LoadingRow::new("Reading what points here…").id("inspector-points-reading").into_any_element()]);
                        said = true;
                        continue;
                    }
                }
            }
            if keys.is_empty() {
                continue;
            }
            said = true;
            out.push(heading(title));
            for (n, key) in keys.into_iter().enumerate() {
                out.push(self.key_line(group, n, key, cx));
            }
        }
        if !said {
            let muted = cx.theme().muted_foreground;
            out.push(Label::new("No keys and no indexes.").id("inspector-no-keys").p_3().text_xs().text_color(muted).into_any_element());
        }
        div().id("inspector-keys").size_full().overflow_y_scroll().child(v_flex().w_full().py_1().children(out)).into_any_element()
    }
}
