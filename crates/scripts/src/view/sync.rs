//! Keeping the Scripts tree in step with the world: what the Scripts model
//! announces (folders changed, a file written, a rename), changes on disk,
//! the tree's own open and close, and the background reads of folder
//! listings, the filter's search and each script's statements.
//!
//! Not here: turning the model into tree items (`tree`), what a click or a
//! menu command does (`commands`).

use super::*;

impl ScriptsView {
    pub(super) fn on_scripts_event(&mut self, _: Entity<Scripts>, event: &ScriptsEvent, cx: &mut Context<Self>) {
        match event {
            ScriptsEvent::FoldersChanged(conn) => {
                if conn.is_none() || *conn == self.connection {
                    self.rebuild(cx);
                }
            }
            ScriptsEvent::Refresh(conn) => {
                if Some(*conn) == self.connection {
                    self.refresh(cx);
                }
            }
            ScriptsEvent::FileWritten(path) => {
                // A new file (and maybe its folders) appears at once.
                let mut dir = path.parent();
                while let Some(d) = dir {
                    // One still being read may have been read before the write.
                    if self.listings.contains_key(d) || self.loading.contains(d) {
                        self.stale.insert(d.to_path_buf());
                    }
                    dir = d.parent();
                }
                self.searches.clear();
                self.rebuild(cx);
            }
            ScriptsEvent::Renamed { from, to } => self.on_renamed(from, to, cx),
            ScriptsEvent::SaveNewModeChanged => {}
        }
    }

    /// Jnana renamed `from` to `to` (here or from a tab): open branches,
    /// the front tab's file and the selection follow the new name, and both
    /// folders are read again so no stale row stays.
    fn on_renamed(&mut self, from: &Path, to: &Path, cx: &mut Context<Self>) {
        let moved = |path: &Path| -> Option<PathBuf> {
            let rest = path.strip_prefix(from).ok()?;
            Some(if rest.as_os_str().is_empty() { to.to_path_buf() } else { to.join(rest) })
        };
        for state in self.states.values_mut() {
            let expanded: HashSet<PathBuf> = state.expanded.iter().map(|p| moved(p).unwrap_or_else(|| p.clone())).collect();
            state.expanded = expanded;
        }
        if let Some(revealed) = self.revealed.as_deref().and_then(moved) {
            self.revealed = Some(revealed);
        }
        if let Some(selected) = self.selected_path(cx).as_deref().and_then(moved) {
            self.select = Some(selected);
        }
        let dirs: Vec<PathBuf> = [from.parent(), to.parent()].into_iter().flatten().map(Path::to_path_buf).collect();
        for dir in dirs {
            // Its new parent opens to show it, as a new script's does.
            if let Some(conn) = self.connection
                && dir_is_subfolder(&dir, &self.scripts, conn, cx)
                && to.starts_with(&dir)
            {
                self.states.entry(conn).or_default().expanded.insert(dir.clone());
            }
            self.refresh_folder(&dir, cx);
        }
    }

    pub(super) fn on_disk_change(&mut self, changed: HashSet<PathBuf>, cx: &mut Context<Self>) {
        let mut any = false;
        // A changed script, or any script in a changed folder: its query
        // names are read again (an edit elsewhere, a rename on run, a save).
        let touched: HashSet<PathBuf> = changed.iter().map(|p| paths::normalize(p)).collect();
        let stale_scripts: HashSet<PathBuf> = self
            .queries
            .keys()
            .map(|s| paths::normalize(s))
            .filter(|s| touched.contains(s) || s.parent().is_some_and(|d| touched.contains(d)))
            .collect();
        if !stale_scripts.is_empty() || !self.reading_queries.is_empty() || !self.searching.is_empty() {
            self.forget_queries(Some(&stale_scripts));
            any = true;
        }
        if !self.query.is_empty() {
            // The filter's file list may have changed too.
            any = true;
        }
        for path in changed {
            if self.listings.contains_key(&path) {
                self.stale.insert(path);
                any = true;
            }
        }
        if any {
            self.searches.clear();
            self.rebuild(cx);
        }
    }

    pub(super) fn on_tree_event(&mut self, event: &gpui_kit::component::tree::TreeEvent, cx: &mut Context<Self>) {
        use gpui_kit::component::tree::TreeEvent;
        let Some(conn) = self.connection else { return };
        let (id, expanded) = match event {
            TreeEvent::Expanded(id) => (id, true),
            TreeEvent::Collapsed(id) => (id, false),
        };
        // Opened by the person: it may be read from now on.
        if expanded
            && let Some(Node::Root { folder, .. }) = self.nodes.get(id)
        {
            let path = folder.path().to_path_buf();
            self.scripts.update(cx, |s, cx| s.use_folder(&path, cx));
        }
        let state = self.states.entry(conn).or_default();
        match self.nodes.get(id) {
            Some(Node::Root { folder, .. }) => {
                if expanded {
                    state.collapsed_roots.remove(folder.path());
                } else {
                    state.collapsed_roots.insert(folder.path().to_path_buf());
                }
            }
            Some(Node::Folder { path }) => {
                if expanded {
                    state.expanded.insert(path.clone());
                } else {
                    state.expanded.remove(path);
                }
            }
            Some(Node::Script { path, .. }) => {
                if expanded {
                    state.expanded_scripts.insert(path.clone());
                } else {
                    state.expanded_scripts.remove(path);
                }
            }
            _ => return,
        }
        if expanded {
            self.rebuild(cx);
        }
    }

    /// Drops the cached statements of `files` (all when `None`), so they are
    /// read again, and drops reads already under way.
    pub(super) fn forget_queries(&mut self, files: Option<&HashSet<PathBuf>>) {
        self.index_gen += 1;
        match files {
            None => self.queries.clear(),
            Some(files) => self.queries.retain(|script, _| !files.contains(&paths::normalize(script))),
        }
    }

    /// The engine of the connection shown, for splitting scripts into
    /// statements.
    fn engine(&self, cx: &App) -> Option<jnana_db::Engine> {
        let conn = self.connection?;
        jnana_connections::ConnectionRegistry::global(cx).read(cx).profile(conn).map(|p| p.engine)
    }

    /// Reads the statements of `scripts` in the background, then shows them.
    pub(super) fn read_queries(&mut self, scripts: Vec<PathBuf>, cx: &mut Context<Self>) {
        let Some(engine) = self.engine(cx) else { return };
        let scripts: Vec<PathBuf> = scripts.into_iter().filter(|s| self.reading_queries.insert(s.clone())).collect();
        if scripts.is_empty() {
            return;
        }
        let generation = self.index_gen;
        let read = cx.background_spawn(async move { scripts.into_iter().map(|s| { let q = scan::read_queries(&s, engine); (s, q) }).collect::<Vec<_>>() });
        cx.spawn(async move |this, cx| {
            let results = read.await;
            _ = this.update(cx, |this, cx| {
                // Read before a change: dropped, and read again by the rebuild.
                let current = generation == this.index_gen;
                for (script, queries) in results {
                    this.reading_queries.remove(&script);
                    if current {
                        this.queries.insert(script, queries);
                    }
                }
                this.rebuild(cx);
            });
        })
        .detach();
    }

    /// Reads `dirs` in the background, then shows them.
    pub(super) fn load(&mut self, dirs: Vec<PathBuf>, cx: &mut Context<Self>) {
        let dirs: Vec<PathBuf> = dirs.into_iter().filter(|d| self.loading.insert(d.clone())).collect();
        if dirs.is_empty() {
            return;
        }
        for d in &dirs {
            self.stale.remove(d);
        }
        let read = cx.background_spawn(async move {
            dirs.into_iter().map(|d| {
                let listing = scan::list_folder(&d);
                (d, listing)
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = read.await;
            _ = this.update(cx, |this, cx| {
                let reveal = this.revealed.as_ref().is_some_and(|p| results.iter().any(|(d, _)| p.parent() == Some(d.as_path())));
                for (dir, listing) in results {
                    this.loading.remove(&dir);
                    this.listings.insert(dir, listing);
                }
                this.settle_refresh();
                this.rebuild(cx);
                if reveal {
                    this.scroll_to_revealed(cx);
                }
            });
        })
        .detach();
    }

    /// Collects every script under `roots` in the background, for the filter.
    pub(super) fn search(&mut self, roots: Vec<PathBuf>, cx: &mut Context<Self>) {
        let roots: Vec<PathBuf> = roots.into_iter().filter(|r| self.searching.insert(r.clone())).collect();
        if roots.is_empty() {
            return;
        }
        let engine = self.engine(cx);
        let generation = self.index_gen;
        let found = cx.background_spawn(async move {
            roots.into_iter().map(|r| {
                let found = scan::search_scripts(&r);
                // The filter matches query names inside the files too.
                let queries: Vec<(PathBuf, Vec<QueryEntry>)> = match engine {
                    Some(engine) => found.iter().filter(|e| e.kind == EntryKind::Script).map(|e| (e.path.clone(), scan::read_queries(&e.path, engine))).collect(),
                    None => Vec::new(),
                };
                (r, found, queries)
            }).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let results = found.await;
            _ = this.update(cx, |this, cx| {
                let current = generation == this.index_gen;
                for (root, found, queries) in results {
                    this.searching.remove(&root);
                    // Searched before a change: searched again by the rebuild.
                    if current {
                        this.searches.insert(root, found);
                        this.queries.extend(queries);
                    }
                }
                this.settle_refresh();
                this.rebuild(cx);
            });
        })
        .detach();
    }

    fn settle_refresh(&mut self) {
        if self.loading.is_empty() && self.searching.is_empty() {
            self.refreshing = false;
        }
    }

    /// Marks `dir` and every listed folder under it as out of date.
    pub(super) fn refresh_folder(&mut self, dir: &Path, cx: &mut Context<Self>) {
        let under: Vec<PathBuf> = self.listings.keys().filter(|d| d.starts_with(dir)).cloned().collect();
        self.stale.extend(under);
        self.stale.insert(dir.to_path_buf());
        self.searches.clear();
        self.rebuild(cx);
    }
}
