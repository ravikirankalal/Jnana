//! Model → tree: turning the connection's folders, their listings, the
//! filter's matches and each script's statements into the tree's items and
//! the node each row stands for, and noting what still has to be read.
//!
//! Not here: reading folders and statements in the background (`sync`),
//! drawing a row (`rows`), the node and id types ([`super`]).

use super::*;

impl ScriptsView {
    pub(super) fn rebuild(&mut self, cx: &mut Context<Self>) {
        let selected = self.tree.read(cx).selected_item().map(|i| i.id.clone());
        let mut nodes = HashMap::new();
        let mut items = Vec::new();
        let mut needed = Vec::new();
        let mut needed_queries = Vec::new();
        let mut search = Vec::new();
        let mut watched = HashSet::new();
        let mut shown = 0;
        if let Some(conn) = self.connection {
            let scripts = self.scripts.read(cx);
            let folders = scripts.folders(conn);
            let state = self.states.entry(conn).or_default();
            let filtering = !self.query.is_empty();
            for folder in folders {
                let path = folder.path().to_path_buf();
                let rid = root_id(&path);
                // Phase 21b: every folder group, Jnana's own included, by its
                // folder name, its parent path as meta (the connection header
                // names the connection).
                let (label, meta): (SharedString, SharedString) = {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path.display().to_string());
                    let parent = path.parent().map(paths::display_path).unwrap_or_default();
                    (name.into(), paths::middle_ellipsis(&parent, ROOT_META_CHARS).into())
                };
                // A folder not to be read unasked shows closed: opening it
                // reads it (see `Scripts::may_read`).
                let readable = scripts.may_read(&path);
                if readable {
                    watched.insert(path.clone());
                }
                let expanded = readable && (filtering || !state.collapsed_roots.contains(&path));
                let children = if !expanded {
                    vec![placeholder(&rid)]
                } else if filtering {
                    match self.searches.get(&path) {
                        Some(found) => {
                            // A script matches by its file name or by the
                            // names of its queries (Phase 12); matching
                            // queries show under it, open.
                            let query = self.query.as_str();
                            let queries = &self.queries;
                            let hits: Vec<(&Entry, Vec<&QueryEntry>)> = found
                                .iter()
                                .filter_map(|e| {
                                    if e.kind == EntryKind::Script && !queries.contains_key(&e.path) {
                                        needed_queries.push(e.path.clone());
                                    }
                                    let named: Vec<&QueryEntry> = queries.get(&e.path).map(|q| q.iter().filter(|q| q.matches(query)).collect()).unwrap_or_default();
                                    (e.name.to_lowercase().contains(query) || !named.is_empty()).then_some((e, named))
                                })
                                .collect();
                            // Watch the folders the matches come from, so an
                            // edit there re-reads their names.
                            watched.extend(found.iter().filter_map(|e| e.path.parent().map(Path::to_path_buf)).take(MAX_FILTER_WATCHED));
                            if hits.is_empty() {
                                // Folders without a match drop out while filtering.
                                continue;
                            }
                            shown += hits.len();
                            hits.into_iter()
                                .map(|(e, named)| {
                                    let rel = e
                                        .path
                                        .parent()
                                        .and_then(|p| p.strip_prefix(&path).ok())
                                        .map(|p| p.display().to_string())
                                        .unwrap_or_default();
                                    let item = script_item(e, rel.into(), &mut nodes);
                                    if named.is_empty() {
                                        item
                                    } else {
                                        let children = named.into_iter().map(|q| query_item(&e.path, q, &mut nodes)).collect::<Vec<_>>();
                                        item.expanded(true).children(children)
                                    }
                                })
                                .collect()
                        }
                        None => {
                            search.push(path.clone());
                            shown += 1;
                            vec![note_item(&rid, "Searching…", false, &mut nodes)]
                        }
                    }
                } else {
                    shown += 1;
                    let mut ctx = Build {
                        listings: &self.listings,
                        stale: &self.stale,
                        expanded: &state.expanded,
                        expanded_scripts: &state.expanded_scripts,
                        queries: &self.queries,
                        needed_queries: &mut needed_queries,
                        needed: &mut needed,
                        watched: &mut watched,
                        nodes: &mut nodes,
                    };
                    ctx.children(&path, &rid, Some(folder.is_jnana()))
                };
                nodes.insert(rid.clone(), Node::Root { folder, meta });
                items.push(TreeItem::new(rid, label).expanded(expanded).children(children));
            }
        }
        self.nodes = nodes;
        self.shown = shown;
        self.watcher.set_folders(&watched);
        let revealed = self.revealed.as_ref().map(|p| script_id(p));
        let pending = self.select.as_ref().map(|p| [script_id(p), folder_id(p)]);
        let listed = self.tree.update(cx, |tree, cx| {
            tree.set_items(items, cx);
            let pending = pending.and_then(|ids| ids.into_iter().find(|id| tree.index_of(id).is_some()));
            let listed = pending.is_some();
            // The front tab's file wins; then a renamed row once its folder
            // lists it; else keep the user's selection.
            let id = revealed.filter(|id| tree.index_of(id).is_some()).or(pending).or(selected);
            let ix = id.and_then(|id| tree.index_of(&id));
            tree.set_selected_index(ix, cx);
            listed
        });
        if listed {
            self.select = None;
        }
        self.load(needed, cx);
        self.search(search, cx);
        self.read_queries(needed_queries, cx);
        cx.notify();
    }

    pub(super) fn scroll_to_revealed(&mut self, cx: &mut Context<Self>) {
        let Some(path) = &self.revealed else { return };
        let id = script_id(path);
        self.tree.update(cx, |tree, cx| {
            if let Some(ix) = tree.index_of(&id) {
                tree.scroll_to_item(ix, gpui_kit::ScrollStrategy::Center);
                cx.notify();
            }
        });
    }
}

/// Builds the children of shown folders, noting folders to read.
struct Build<'a> {
    listings: &'a HashMap<PathBuf, Listing>,
    stale: &'a HashSet<PathBuf>,
    expanded: &'a HashSet<PathBuf>,
    expanded_scripts: &'a HashSet<PathBuf>,
    queries: &'a HashMap<PathBuf, Vec<QueryEntry>>,
    needed_queries: &'a mut Vec<PathBuf>,
    needed: &'a mut Vec<PathBuf>,
    watched: &'a mut HashSet<PathBuf>,
    nodes: &'a mut HashMap<SharedString, Node>,
}

impl Build<'_> {
    /// `jnana`: `Some` for a connection folder (whether it is the Jnana
    /// folder), `None` for a subfolder.
    fn children(&mut self, dir: &Path, parent: &SharedString, jnana: Option<bool>) -> Vec<TreeItem> {
        if self.stale.contains(dir) || !self.listings.contains_key(dir) {
            self.needed.push(dir.to_path_buf());
        }
        self.watched.insert(dir.to_path_buf());
        let listings: &HashMap<PathBuf, Listing> = self.listings;
        let Some(listing) = listings.get(dir) else {
            return vec![note_item(parent, "Loading…", false, self.nodes)];
        };
        match listing {
            Listing::TooLarge => vec![note_item(parent, "Too many files to list", false, self.nodes)],
            Listing::Failed(_) => vec![note_item(parent, "Couldn’t read this folder", true, self.nodes)],
            Listing::Entries(entries) if !entries.is_empty() => entries
                .iter()
                .map(|e| {
                    if e.is_folder() {
                        let id = folder_id(&e.path);
                        let expanded = self.expanded.contains(&e.path);
                        let children = if expanded { self.children(&e.path, &id, None) } else { vec![placeholder(&id)] };
                        self.nodes.insert(id.clone(), Node::Folder { path: e.path.clone() });
                        TreeItem::new(id, e.name.clone()).expanded(expanded).children(children)
                    } else {
                        self.script(e)
                    }
                })
                .collect(),
            Listing::Missing | Listing::Entries(_) => {
                let missing = *listing == Listing::Missing;
                let text = match jnana {
                    Some(true) => "Scripts you save appear here",
                    Some(false) if missing => "Folder not found",
                    Some(false) => "No .sql files",
                    None => "No scripts",
                };
                vec![note_item(parent, text, jnana == Some(false) && missing, self.nodes)]
            }
        }
    }
}

impl Build<'_> {
    /// A script, open to its queries when the user opened it (Phase 12):
    /// each by name, or "Query N" by its place, with its line. A table
    /// tab's script has none.
    fn script(&mut self, e: &Entry) -> TreeItem {
        let item = script_item(e, SharedString::default(), self.nodes);
        if e.kind != EntryKind::Script {
            return item;
        }
        let id = script_id(&e.path);
        if !self.expanded_scripts.contains(&e.path) {
            return item.children(vec![placeholder(&id)]);
        }
        let children = match self.queries.get(&e.path) {
            Some(queries) if queries.is_empty() => vec![note_item(&id, "No queries", false, self.nodes)],
            Some(queries) => queries.iter().map(|q| query_item(&e.path, q, self.nodes)).collect(),
            None => {
                self.needed_queries.push(e.path.clone());
                vec![note_item(&id, "Loading…", false, self.nodes)]
            }
        };
        item.expanded(true).children(children)
    }
}

/// A query row under its script.
fn query_item(path: &Path, q: &QueryEntry, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let id = query_id(path, q.number);
    nodes.insert(id.clone(), Node::Query { path: path.to_path_buf(), line: q.line, sql: q.sql.clone().into() });
    TreeItem::new(id, q.label())
}

fn script_item(e: &Entry, meta: SharedString, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let id = script_id(&e.path);
    let header = match &e.kind {
        EntryKind::TableScript(h) => Some(h.clone()),
        _ => None,
    };
    nodes.insert(id.clone(), Node::Script { path: e.path.clone(), header, meta });
    TreeItem::new(id, e.name.clone())
}

fn note_item(parent: &SharedString, text: &'static str, error: bool, nodes: &mut HashMap<SharedString, Node>) -> TreeItem {
    let id = note_id(parent);
    nodes.insert(id.clone(), Node::Note { error });
    TreeItem::new(id, text).disabled(true)
}

/// A closed branch needs one child to be expandable; its real children are
/// read when it opens.
fn placeholder(parent: &SharedString) -> TreeItem {
    TreeItem::new(note_id(parent), "").disabled(true)
}
