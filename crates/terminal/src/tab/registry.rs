//! The tab's two-way view of the connection registry: events coming in (a
//! status change, a transaction that ended and how its blocks are marked,
//! the link following the connection) and the facts the prompt and header
//! read back (server info, the open transaction, the prompt's pills).
//!
//! Not here: opening, closing and attaching the session (`connect.rs`),
//! the offline words (`offline.rs`), and drawing (`view.rs`).

use super::*;

impl TerminalTab {
    pub(super) fn on_registry(&mut self, e: &RegistryEvent, cx: &mut Context<Self>) {
        let mine = match e {
            RegistryEvent::StatusChanged(id) | RegistryEvent::SessionsChanged(id) | RegistryEvent::SessionSchemaChanged(id) => {
                *id == self.connection
            }
            RegistryEvent::TxnChanged(key) | RegistryEvent::TxnEnded(key, _) => key.connection == self.connection,
            _ => false,
        };
        if !mine {
            return;
        }
        // Board CS6: the time of the loss itself, stamped by the event that
        // carries it (shown or not), never when the header next draws.
        self.lost_since();
        // Phase 23: the session ended with its COMMIT on the wire, so the
        // transaction may or may not be committed. It is gone from the
        // session, but its blocks get no ending: never "Committed" nor
        // "Rolled back". Showing "outcome unknown" is a later phase
        // (docs/PHASE23.md, Deferred).
        if let RegistryEvent::TxnEnded(key, ending) = e
            && Some(*key) == self.session_key()
        {
            self.console.txn_ended();
            // Every block of the transaction keeps how it ended: the rail
            // and each write say saved or rolled back, and by whom. An
            // unknown outcome marks no ending (see above).
            let marks = match ending {
                jnana_connections::TxnEnding::Committed(_) => Some((true, false)),
                jnana_connections::TxnEnding::RolledBack { cause, .. } => Some((false, *cause != jnana_db::RollbackCause::User)),
                jnana_connections::TxnEnding::Unknown { .. } => None,
            };
            if let Some((committed, auto)) = marks {
                self.mark_txn_end(ending, committed, auto, cx);
            }
            self.txn_block = None;
        }
        // The registry can learn of the transaction after the block ends.
        if let RegistryEvent::TxnChanged(key) = e
            && Some(*key) == self.session_key()
            && self.txn_block.is_none()
            && self.txn(cx).is_some()
        {
            self.txn_block = self.blocks.last().map(|b| b.id);
        }
        // While the user and an agent are both in it: who ended what of whom
        // is said from this once it is gone.
        if self.txn(cx).is_some() {
            self.shared_seen = self.shared_parts(cx);
        }
        self.after_registry(cx);
    }

    /// The user is closing (or deleting) the connection: a rollback from
    /// here on is theirs.
    pub fn note_closed_by_user(&mut self) {
        self.closed_by_user = true;
    }

    /// Marks the ended transaction's blocks with how it ended (`committed`;
    /// `auto`: not by the user), by whom, and after an automatic rollback
    /// the visible line where the Commit bar was.
    pub(super) fn mark_txn_end(&mut self, ending: &jnana_connections::TxnEnding, committed: bool, auto: bool, cx: &mut Context<Self>) {
        {
            let span = block::txn_span(&self.blocks);
            let by = if auto {
                None
            } else if self.closed_by_user && !committed {
                Some("you, closing the connection".to_string())
            } else {
                // Jnana's automatic COMMIT for the agent credits Jnana.
                // Phase 19 (live QA, 13 Dec): the COMMIT Jnana added after
                // an allowed write credits Jnana and your Allow, and an agent
                // is named as the margin names it (Qa19Bot, not its client).
                let added_commit = |b: &Block| b.agent.as_ref().is_some_and(|a| a.added.iter().any(|s| collab::sql_key(s) == collab::sql_key("COMMIT;")));
                // Run 7 (B2): its registered name, never "the agent".
                let some_agent = self.held_write_agent();
                let agent_of = |b: &Block| b.agent.as_ref().map(|a| self.shown_agent_name(&a.name)).unwrap_or_else(|| some_agent.clone());
                self.blocks.last().map(|b| match b.run_by {
                    _ if b.sent_by().is_some() => b.sent_by().map(str::to_string).unwrap_or_default(),
                    // Phase 19 (canvas P8, P25): Jnana commits an agent's
                    // write only under the agent's Autocommit, and says so
                    // (the same source as its COMMIT line's comment).
                    block::RunBy::Agent if committed && added_commit(b) => {
                        let agent = agent_of(b);
                        match b.agent.as_ref().and_then(|a| a.autocommit) {
                            Some(true) => block::autocommit_end_by(&agent),
                            _ => format!("Jnana, for {agent}"),
                        }
                    }
                    block::RunBy::Agent => agent_of(b),
                    block::RunBy::Jnana => "Jnana".into(),
                    block::RunBy::You | block::RunBy::Assisted => "you".into(),
                })
            };
            let end = block::TxnEnd { committed, at: chrono::Local::now().format("%H:%M").to_string(), by };
            for b in &mut self.blocks[span] {
                b.txn_end = Some(end.clone());
            }
            match auto {
                false => self.say_shared_end(committed, cx),
                true => self.shared_seen = None,
            }
            self.save(cx);
            // Rolled back without the user (auto rollback, a lost session,
            // the server): a visible line where the Commit bar was, never a
            // bar that just goes.
            if let jnana_connections::TxnEnding::RolledBack { cause, statements, rows_changed, .. } = ending
                && *cause != jnana_db::RollbackCause::User
            {
                let limit = ConnectionRegistry::global(cx).read(cx).profile(self.connection).and_then(|p| p.auto_rollback);
                let after = self.txn_block.and_then(|b| self.blocks.iter().rev().find(|x| x.id >= b)).or(self.blocks.last()).map(|b| b.id);
                let at = chrono::Local::now().format("%H:%M").to_string();
                let cut = jnana_db::commit_cut_by(self.session_end().as_ref());
                let unknown = *statements == 0 && *rows_changed == 0 && jnana_db::zero_is_unknown(self.engine);
                self.memory.note_auto_rolled_back(after, *cause, *statements, *rows_changed, limit, &at, cut, unknown);
                // Canvas TX4: after one write of yours, Jnana's ROLLBACK
                // joins its block (the note above then isn't drawn again).
                // Only where Jnana did send it: a lost session and the
                // server's own rollback send nothing, so only the note says
                // what became of the transaction.
                let sent = matches!(cause, jnana_db::RollbackCause::Timeout | jnana_db::RollbackCause::Failed);
                if sent && self.collab.held_write.is_none() && self.commit_waiter.is_none() {
                    let mut note = format!("rolled back by Jnana · {} · {}", last_agent::auto_rollback_why(*cause, limit), chrono::Local::now().format("%H:%M:%S"));
                    if unknown {
                        note.push_str(" · whether it held changes isn’t known");
                    }
                    let out = self.client_lines_for("ROLLBACK");
                    if let Some((joined, folded)) = block::join_jnana_rollback(&mut self.blocks, &note, out, self.engine) {
                        self.refer_to(joined, &folded.into_iter().collect::<Vec<_>>());
                    }
                }
                self.commit_waiter = None;
                self.save(cx);
                cx.notify();
            }
        }
    }

    /// The rest of a registry event of its connection: the link follows
    /// the connection's status.
    pub(super) fn after_registry(&mut self, cx: &mut Context<Self>) {
        let (status, known) = {
            let registry = ConnectionRegistry::global(cx).read(cx);
            (registry.status(self.connection), self.session_key().is_some_and(|k| registry.snapshot(k).is_some()))
        };
        if matches!(self.link, Link::Waiting) {
            match status {
                // Connected: open the terminal's own connection now.
                ConnStatus::Connected => self.ensure_open(cx),
                ConnStatus::Failed(m) => {
                    // The connection's own connect ended it (its deadline,
                    // or its error): a run waiting on it ends now, saying so.
                    self.fail_link(m);
                    self.connect_timed_out = true;
                }
                _ => {}
            }
        } else if matches!(self.link, Link::Failed(_)) && status == ConnStatus::Connected {
            // Connected elsewhere (the sidebar, Enter password…): this
            // terminal opens again, and says so.
            self.connection_back(cx);
        } else if matches!(self.link, Link::Failed(_)) && status == ConnStatus::Connecting && self.session().is_none() {
            // Board CS4 (QA Run 12 continued, defect 5): its connection
            // started a new connect (the switcher, a focus, ⌃⌘N, another
            // tab): this terminal waits on that attempt, so it, the
            // switcher and the status bar all say Connecting… together, and
            // all end together when the attempt does.
            self.link = Link::Closed;
            self.offline.retrying_from_focus();
            self.ensure_open(cx);
        } else if let Link::Open { seen, .. } = &mut self.link {
            if known {
                *seen = true;
            }
            // The connection was closed, or the server ended the session:
            // drop it; focusing the tab opens a new one.
            let gone = matches!(status, ConnStatus::Idle | ConnStatus::Failed(_)) || (*seen && !known);
            if gone {
                self.link = Link::Closed;
                self.console.txn_ended();
            }
        }
        cx.emit(TerminalEvent::StateChanged);
        cx.notify();
    }

    /// The server's id of the terminal's session ("30112").
    pub fn pid(&self, cx: &App) -> Option<String> {
        let key = self.session_key()?;
        let registry = ConnectionRegistry::global(cx).read(cx);
        let id = registry.server_info(key).map(|i| i.session_id.clone()).filter(|s| !s.is_empty());
        id.or_else(|| self.session().map(|s| s.server_info().session_id).filter(|s| !s.is_empty()))
    }

    /// The server details of the terminal's session (version, database,
    /// schema, user), else the connection's first session's. The session's
    /// own first: it is current after `USE` or `SET search_path`.
    pub fn server_info(&self, cx: &App) -> Option<jnana_db::ServerInfo> {
        let registry = ConnectionRegistry::global(cx).read(cx);
        if let Some(s) = self.session() {
            return Some(s.server_info());
        }
        if let Some(key) = self.session_key() {
            return registry.server_info(key).cloned();
        }
        registry.primary(self.connection).and_then(|k| registry.server_info(k).cloned())
    }

    /// The open transaction on the terminal's session.
    pub fn txn(&self, cx: &App) -> Option<TxnSummary> {
        let key = self.session_key()?;
        let (writes, uncounted, rows, first_write, opened_at) = {
            let txn = ConnectionRegistry::global(cx).read(cx).txn(key)?;
            (txn.writes.len(), txn.uncounted(), txn.rows_changed, txn.writes.get(0), txn.opened_at)
        };
        Some(TxnSummary { writes, uncounted, rows, first_write, pid: self.pid(cx), opened_at })
    }

    pub fn txn_shown(&self, cx: &App) -> TxnShown {
        match self.txn(cx) {
            Some(_) if self.console.txn_failed() => TxnShown::Failed,
            Some(t) => TxnShown::Open { writes: t.writes, uncounted: t.uncounted },
            None => TxnShown::Idle,
        }
    }

    pub fn is_production(&self, cx: &App) -> bool {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).is_some_and(is_production)
    }

    pub(super) fn connection_name(&self, cx: &App) -> String {
        ConnectionRegistry::global(cx).read(cx).profile(self.connection).map(|p| p.display_name()).unwrap_or_else(|| "the server".into())
    }

    /// What the prompt shows besides the console's own state.
    pub(super) fn prompt_state(&self, cx: &App) -> PromptState {
        let registry = ConnectionRegistry::global(cx).read(cx);
        let profile = registry.profile(self.connection);
        let info = self.server_info(cx);
        let database = info.as_ref().map(|i| i.current_database.clone()).filter(|d| !d.is_empty());
        let database = database.or_else(|| profile.map(|p| p.database.clone()).filter(|d| !d.is_empty()));
        let user = info.as_ref().map(|i| i.current_user.clone()).filter(|u| !u.is_empty());
        let user = user.or_else(|| profile.map(|p| p.user.clone())).unwrap_or_default();
        PromptState { database, user, in_txn: self.txn(cx).is_some(), superuser: false }
    }

    /// Who and where the prompt stands now, for its pills (variant D): the
    /// session's user, database and (when not the default) schema.
    pub fn block_at(&self, cx: &App) -> BlockAt {
        let state = self.prompt_state(cx);
        let schema = self.server_info(cx).map(|i| i.current_schema).unwrap_or_default();
        let user = prompt::user_name(&state.user).to_string();
        #[allow(unused_mut)]
        let mut txn = self.txn_shown(cx);
        #[cfg(feature = "test-support")]
        if self.simulated_txn_open {
            txn = TxnShown::Open { writes: 1, uncounted: false };
        }
        BlockAt {
            schema: prompt::shown_schema(self.engine, &user, &schema),
            user,
            database: state.database.unwrap_or_default(),
            txn,
        }
    }

    /// What the live prompt's pills say.
    pub fn prompt_where(&self, cx: &App) -> prompt::Where {
        let at = self.block_at(cx);
        self.where_at(&at, cx)
    }

    /// The pills of a prompt at `at`, on this terminal's server.
    pub(crate) fn where_at(&self, at: &BlockAt, cx: &App) -> prompt::Where {
        prompt::Where {
            engine: Some(self.engine),
            version: self.server_info(cx).map(|i| i.version).unwrap_or_default(),
            user: at.user.clone(),
            database: at.database.clone(),
            schema: at.schema.clone(),
            txn: at.txn,
            production: self.is_production(cx),
        }
    }

    /// The live prompt's pills as drawn at the tab's width, after collapse,
    /// with the collapse level and the columns it was measured on
    /// (automation, QA).
    pub fn prompt_pills(&self, cx: &App) -> (Vec<prompt::Pill>, u8, usize) {
        let w = self.prompt_where(cx);
        let level = prompt::collapse_level(&w, self.columns);
        (prompt::pills(&w, level), level, self.columns)
    }

    /// The engine client's prompt now ("nfs=*>"): what files (tee, SPOOL)
    /// get; the terminal draws its own ([`Self::prompt_where`]).
    pub fn native_prompt(&self, cx: &App) -> String {
        self.console.prompt(&self.prompt_state(cx))
    }

    /// The width of the block area in characters, for psql `\x auto`.
    pub(super) fn set_columns(&mut self, columns: usize) {
        if columns != self.columns && columns > 0 {
            self.columns = columns;
            self.console.set_width(columns);
        }
    }
}
