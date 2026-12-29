//! The palette's preview pane: reading the selected item into a [`Preview`]
//! (its connection, table details, file or tab text) and drawing it (header,
//! SQL box, facts, columns), plus the debug-build `snapshot` of everything
//! the palette shows for the automation driver.
//!
//! Not here: what a preview says for each kind of item (`preview.rs`), the
//! list rows (`rows.rs`), connection details (`conns.rs`), the footer and
//! the actions panel (the parent `view.rs`).

use super::*;

impl PaletteView {
    pub(super) fn preview(&self, cx: &App) -> Option<Preview> {
        let item = self.selected_item()?;
        let registry = ConnectionRegistry::global(cx).read(cx);
        let conn_id = match item.target {
            Target::Connection(id) => Some(id),
            _ => item.connection,
        };
        let table = match &item.target {
            Target::Table { connection, schema, name, .. } => self.details.get(&(*connection, schema.clone(), name.clone())),
            _ => None,
        };
        let (text, tab_file) = match &item.target {
            Target::File { path, .. } => (self.texts.get(path).cloned(), None),
            Target::Tab { id, .. } => match self.tabs.get(id) {
                Some(tab) => (
                    Some(tab.read(cx).sql(cx)),
                    crate::scripts::tab_file(tab, cx).map(|p| crate::scripts::display_path(&p)),
                ),
                None => (None, None),
            },
            _ => (None, None),
        };
        let pcx = PreviewContext {
            profile: conn_id.and_then(|id| registry.profile(id)),
            table,
            text: text.as_deref(),
            tab_file,
            statement_line: match &item.target {
                target @ Target::Query { sql, .. } => target
                    .live_file()
                    .and_then(|path| self.statement_lines.get(&(path.to_path_buf(), sql.clone())))
                    .map(|spot| spot.as_ref().map(|s| s.line)),
                _ => None,
            },
            now: self.now,
            local_now: chrono::Local::now(),
        };
        Some(preview::preview(item, &pcx))
    }

    /// What the palette shows, as plain data (debug builds: the automation
    /// driver's palette_read): the scope and text, each row (selectable rows
    /// numbered from 0 in `index`), the preview, the actions panel.
    #[cfg(debug_assertions)]
    pub(crate) fn snapshot(&self, cx: &App) -> serde_json::Value {
        use serde_json::json;
        let selected_row = self.selectable.get(self.selected).copied();
        let rows: Vec<serde_json::Value> = self
            .rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                let index = self.selectable.iter().position(|s| *s == r);
                let selected = selected_row == Some(r);
                match row {
                    Row::Header { label, conn, show_all } => {
                        json!({ "row": "header", "label": label, "connection": conn, "show_all": show_all.map(|(n, s)| json!({ "count": n, "scope": s.label() })) })
                    }
                    Row::Top { item, .. } | Row::Item { item, .. } => {
                        let i = &self.items[*item];
                        json!({
                            "row": if matches!(row, Row::Top { .. }) { "top" } else { "item" },
                            "index": index,
                            "selected": selected,
                            "kind": kind_word(i),
                            "label": i.label,
                            "detail": i.detail,
                            "sub": i.sub,
                            "meta": i.meta,
                            "connection": i.conn_name,
                            "open": i.open,
                            "current": i.current,
                            "favorite": i.favorite,
                            "status": i.conn.as_ref().and_then(super::super::conns::status_of).map(|s| s.text),
                            "open_conn": i.conn.as_ref().is_some_and(|c| c.group == super::super::conns::ConnGroup::Open),
                            "group": i.conn.as_ref().and_then(|c| c.folder.clone()),
                            "fresh": i.conn.as_ref().is_some_and(|c| c.fresh),
                            "query": i.q.as_ref().map(|q| json!({
                                "name": q.name.as_ref().map(|n| n.name.clone()),
                                "note": q.name.as_ref().and_then(|n| n.note()),
                                "comment": q.comment,
                                "place": q.place,
                                "write": q.write,
                                "runs": q.ticks.len(),
                                "open": q.open,
                            })),
                        })
                    }
                    Row::Prefix(scope) => json!({ "row": "prefix", "index": index, "selected": selected, "scope": scope.label() }),
                    Row::Group { label, meta } => json!({ "row": "group", "label": label, "meta": meta }),
                    Row::Section { label, after } => json!({ "row": "section", "label": label, "meta": after }),
                    Row::Folder { path, count, folded } => json!({ "row": "folder", "path": path, "count": count, "folded": folded }),
                    Row::NewConn { item } => {
                        json!({ "row": "new_connection", "index": index, "selected": selected, "label": self.items[*item].label })
                    }
                    Row::More { shown, total } => json!({ "row": "more", "shown": shown, "total": total }),
                    Row::Note { title, help } => json!({ "row": "note", "label": title, "detail": help }),
                    Row::Hint { text, meta } => json!({ "row": "hint", "label": text, "meta": meta }),
                    Row::Address { shown } => json!({ "row": "address", "index": index, "selected": selected, "label": index::ADDRESS_ROW, "detail": shown }),
                }
            })
            .collect();
        let preview = self.scope.has_preview().then(|| self.preview(cx)).flatten().map(|p| {
            json!({
                "title": p.title,
                "connection": p.conn.as_ref().map(|(name, _)| name.clone()),
                "place": p.place,
                "sql": p.sql,
                "facts": p.facts.iter().map(|(k, v)| json!([k, v])).collect::<Vec<_>>(),
                "columns": p.columns.as_ref().map(|cs| cs.iter().map(|c| json!({ "key": c.key, "name": c.name, "type": c.data_type, "nullable": c.nullable })).collect::<Vec<_>>()),
                "columns_note": p.columns_note,
                "query_actions": p.query_actions.then(|| {
                    self.selected_item().map(|i| actions_for(i).iter().map(|e| e.label.clone()).collect::<Vec<_>>())
                }),
            })
        });
        let panel = self.panel.and_then(|selected| {
            let item = self.selected_item()?;
            let entries: Vec<serde_json::Value> = actions_for(item)
                .iter()
                .enumerate()
                .map(|(ix, e)| json!({ "index": ix, "label": e.label, "key": e.key, "selected": ix == selected }))
                .collect();
            Some(entries)
        });
        let strip = (self.scope == Scope::Connections).then(|| {
            let (lead, rest) = self.strip(cx).text();
            json!([lead, rest])
        });
        json!({
            "strip": strip,
            "scope": self.scope.label(),
            "query": self.query_shown(cx),
            "text": self.query_shown(cx),
            "selected": self.selected,
            "selectable": self.selectable.len(),
            "rows": rows,
            "preview": preview,
            "actions_panel": panel,
        })
    }

    pub(super) fn render_preview(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.scope.has_preview() || self.selectable.is_empty() {
            return None;
        }
        if let Some(item) = self.selected_item().filter(|i| i.kind == Kind::Conn) {
            return Some(self.render_conn_details(item, cx));
        }
        let theme = cx.theme().clone();
        let p = self.preview(cx)?;
        let item = self.selected_item()?;
        let shortcut = match &item.target {
            Target::Command(c) => self.commands.get(*c).and_then(|c| shortcut(c, window)),
            _ => None,
        };
        let mono = theme.mono_font_family.clone();
        let header = v_flex()
            .flex_none()
            .gap(rems(0.4))
            .pt(rems(0.9333))
            .px(rems(1.0667))
            .pb(rems(0.8))
            .border_b_1()
            .border_color(theme.border)
            .child(
                h_flex()
                    .min_w_0()
                    .gap_2()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    // The title of what is shown, in the front strength.
                    .child(row_mark("palette-preview-mark", p.icon, p.tab, true, rems(0.875), Icon::new(p.icon).small().text_color(theme.muted_foreground), cx))
                    .child(div().min_w_0().truncate().child(p.title.clone())),
            )
            .child(
                h_flex()
                    .min_w_0()
                    .gap(rems(0.4))
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .when_some(p.conn.clone(), |this, (name, env)| {
                        let color = env.map(|e| environment_color(e, &theme));
                        this.when_some(env, |this, e| this.child(StatusDot::environment(e)))
                            .child(div().flex_none().text_color(theme.foreground).child(name))
                            .when_some(env.zip(color), |this, (e, c)| this.child(div().flex_none().text_color(c).child(e.label())))
                            .when(!p.place.is_empty(), |this| this.child("·"))
                    })
                    .child(div().min_w_0().truncate().child(p.place.clone())),
            );
        let hl = self.query_hl(item, true, cx);
        // Tabs, scratch and .sql files: the shown lines in the editor's
        // colours too.
        let text_hl = if hl.is_none() { self.text_hl(item, &p.sql, cx) } else { None };
        // A long line wraps inside the box, so the whole statement shows
        // (board 7.11: the full SQL); the line cap counts source lines.
        let line_el = |line: &PreviewLine| {
            let styles = sql_hl::resolve(&line.toks, false, theme.muted_foreground);
            div()
                .w_full()
                .min_w_0()
                .text_color(if line.more { theme.muted_foreground } else { theme.foreground })
                .child(if line.text.is_empty() {
                    StyledText::new(" ")
                } else {
                    StyledText::new(line.text.clone()).with_highlights(styles)
                })
        };
        // A new selection starts its preview at the top.
        let key = Some(item.key.clone());
        if *self.preview_for.borrow() != key {
            self.preview_scroll.set_offset(Default::default());
            *self.preview_for.borrow_mut() = key;
        }
        // A query's `-- jnana:` (or other comment) line, which the
        // highlighted SQL doesn't have.
        let comment_line: Option<SharedString> = item
            .q
            .as_ref()
            .filter(|q| q.name.is_some() || q.comment.is_some())
            .and_then(|_| p.sql.first().cloned())
            .filter(|l| l.starts_with("--"));
        let sql = (!p.sql.is_empty()).then(|| {
            let lines = v_flex()
                .font_family(mono.clone())
                .text_xs()
                .map(|this| match (&hl, &text_hl) {
                    // A recent query: the whole statement in the editor's
                    // colours (board 7.11).
                    // Its name's comment line first, muted (phase 12).
                    (Some(hl), _) => this
                        .when_some(comment_line.clone(), |this, line| {
                            this.child(div().w_full().min_w_0().text_color(theme.muted_foreground).child(line))
                        })
                        .children(hl.lines.iter().map(|l| line_el(l))),
                    (None, Some(lines)) => this.children(lines.iter().map(|l| line_el(l))),
                    // Not SQL, or the highlighter is still being made.
                    (None, None) => this.children(p.sql.iter().map(|line| {
                        let comment = line.trim_start().starts_with("--") || line.starts_with('…');
                        div()
                            .w_full()
                            .min_w_0()
                            .text_color(if comment { theme.muted_foreground } else { theme.foreground })
                            .child(if line.is_empty() { SharedString::from(" ") } else { line.clone() })
                    })),
                });
            sql_box(lines, &self.preview_scroll, &theme)
        });
        let facts = v_flex()
            .gap(rems(0.4))
            .px(rems(1.0667))
            .py(rems(0.8))
            .text_xs()
            // The Runs fact with its tick strip is not text: it stays this
            // screen's, under the list; every other fact is the list's.
            .child(p.facts.iter().filter(|(k, _)| !(k.as_ref() == "Runs" && !p.ticks.is_empty())).fold(
                FactList::new("palette-preview-facts"),
                |list, (k, v)| if k.as_ref() == "File" { list.fact_mono(k.clone(), v.clone()) } else { list.fact(k.clone(), v.clone()) },
            ))
            .children(p.facts.iter().filter(|(k, _)| k.as_ref() == "Runs" && !p.ticks.is_empty()).map(|(k, v)| {
                h_flex()
                    .gap(rems(0.8))
                    .items_start()
                    .child(div().w(rems(6.)).flex_none().text_color(theme.muted_foreground).child(k.clone()))
                    .child(run_strip(&p.ticks, &theme))
                    .child(div().flex_1().min_w_0().truncate().text_color(theme.foreground).child(v.clone()))
            }))
            .when_some(shortcut.filter(|_| item.kind == Kind::Action), |this, kbd| {
                this.child(
                    h_flex()
                        .gap(rems(0.8))
                        .child(div().w(rems(6.)).flex_none().text_color(theme.muted_foreground).child("Shortcut"))
                        .child(kbd),
                )
            })
            // A query's actions as buttons, as drawn (phase 12).
            .when(p.query_actions, |this| this.child(self.render_query_actions(item, cx)));
        let columns = (item.kind == Kind::Table).then(|| {
            let count = p.columns.as_ref().map(|c| c.len().to_string()).unwrap_or_default();
            v_flex()
                .child(
                    h_flex()
                        .justify_between()
                        .px(rems(1.0667))
                        .pt(rems(0.6667))
                        .pb(rems(0.2667))
                        .border_t_1()
                        .border_color(theme.border)
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme.muted_foreground)
                        .child("Columns")
                        .child(count),
                )
                .when_some(p.columns_note.clone(), |this, note| {
                    this.child(div().px(rems(1.0667)).py(rems(0.4)).text_xs().text_color(theme.muted_foreground).child(note))
                })
                .children(p.columns.clone().unwrap_or_default().into_iter().map(|c| {
                    h_flex()
                        // 26px, as drawn.
                        .h(rems(1.7333))
                        .flex_none()
                        .px(rems(1.0667))
                        .gap(rems(0.5333))
                        .text_sm()
                        .child(
                            div()
                                .w(rems(1.2))
                                .flex_none()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.warning)
                                .child(c.key),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(c.name))
                        .child(div().flex_none().font_family(mono.clone()).text_xs().text_color(theme.muted_foreground).child(c.data_type))
                        .child(
                            div()
                                .w(rems(3.3333))
                                .flex_none()
                                .text_right()
                                .text_xs()
                                .text_color(theme.muted_foreground)
                                .child(if c.nullable { "null" } else { "not null" }),
                        )
                }))
        });
        Some(
            v_flex()
                .id("palette-preview")
                .test_support()
                .aria_label(SharedString::from(format!("Preview: {}", p.title)))
                .flex_1()
                .min_w_0()
                // The pane's full height, so what overflows it scrolls.
                .h_full()
                .bg(theme.sidebar)
                .border_l_1()
                .border_color(theme.border)
                .map(|this| {
                    if columns.is_some() {
                        // A table: the whole pane scrolls (its columns).
                        this.overflow_y_scroll().child(header).child(facts).children(columns)
                    } else {
                        // SQL: its box scrolls between the header and the
                        // facts, which stay in view.
                        this.overflow_hidden()
                            .child(header.flex_none())
                            .children(sql)
                            .child(facts.flex_none())
                    }
                })
                .into_any_element(),
        )
    }
}
