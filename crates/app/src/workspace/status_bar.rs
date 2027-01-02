//! The window's status bar: the front connection's state and details, the
//! agent pill, the running clock, save and scan status, and the fit rules
//! that keep it on one row.
//!
//! Not here: the query tab bar and title bar (tab_chrome.rs), the rail and
//! sidebar (rail.rs), the state words themselves (conn_line.rs), the pool
//! segment (pool_ui.rs), the agent pill's words (agent_status_ui.rs).

use super::*;
use super::header_ui::told_while;
use gpui_kit::FontWeight;
use jnana_db::Environment;
use jnana_ui::environment_word;

impl Workspace {
    /// "Closed Shop" and Reopen, after Close connection, until the user
    /// opens a connection or a tab, or runs.
    fn render_closed_note(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let words = format!("Closed {}", self.closed_connection_name(cx)?);
        Some(
            h_flex()
                .id("closed-note")
                .test_support()
                .role(gpui_kit::Role::Group)
                .aria_label(SharedString::from(words.clone()))
                .flex_none()
                .items_center()
                .gap_2()
                .px_2()
                .text_xs()
                // A label of its own, so it is read beside Reopen.
                .child(jnana_ui::system::Caption::new("closed-note-words", words))
                .child(
                    Button::new("closed-reopen")
                        .ghost()
                        .xsmall()
                        .label("Reopen")
                        .text_color(cx.theme().link)
                        .on_click(cx.listener(|this, _, window, cx| this.reopen_closed_connection(window, cx))),
                )
                .into_any_element(),
        )
    }

    /// The tab whose text can't be kept in its file, the one in front before
    /// any other, with the few words and the whole sentence.
    fn unkept_tab(&self, cx: &App) -> Option<(EntityId, SharedString, SharedString)> {
        let front = self.front_query();
        let tabs = front.into_iter().chain(self.conns.tabs().iter().flat_map(|c| c.all().cloned()));
        tabs.into_iter().find_map(|tab| tab.read(cx).not_saved(cx).map(|(few, whole)| (tab.entity_id(), few, whole)))
    }

    /// "Not saved: the disk is full", for as long as a tab's text can't be
    /// kept; else the last save's outcome: "Saved 3 files in nfs-prod", or a
    /// failure that brings forward the tab that failed. A note or a save's
    /// count stands over it for its few seconds.
    fn render_save_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let passing = self.save_status.as_ref().is_some_and(|s| s.note.is_some() || s.failed == 0);
        if !passing && let Some((tab, few, whole)) = self.unkept_tab(cx) {
            return Some(
                IconButton::labelled("save-status", AppIcon::Error, few.to_string())
                    .tone(jnana_ui::Tone::Danger)
                    .tooltip(whole)
                    .on_click(cx.listener(move |this, _, window, cx| this.show_tab(tab, window, cx)))
                    .into_any_element(),
            );
        }
        let status = self.save_status.as_ref()?;
        let message = status.message();
        if status.failed == 0 {
            let words = SharedString::from(message);
            return Some(read_out(div().id("save-status").test_support(), words.clone()).px_2().text_xs().child(words).into_any_element());
        }
        let tab = status.failed_tab;
        let tip: SharedString = status.error.clone().into();
        Some(
            IconButton::labelled("save-status", AppIcon::Error, message)
                .tone(jnana_ui::Tone::Danger)
                .tooltip(tip)
                .on_click(cx.listener(move |this, _, window, cx| {
                    if let Some(tab) = tab {
                        this.show_tab(tab, window, cx);
                    }
                }))
                .into_any_element(),
        )
    }

    /// Saved connections that couldn't be read or saved, in a few words while
    /// the first page's note is out of sight; a press shows the page over the
    /// tabs.
    fn render_connections_trouble(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.start_view_showing() {
            return None;
        }
        let (tone, words) = jnana_connections::status_words(ProfileStore::global(cx).read(cx).trouble()?);
        let icon = if tone == jnana_ui::Tone::Danger { AppIcon::Error } else { AppIcon::Warning };
        Some(
            IconButton::labelled("status-connections", icon, words)
                .tone(tone)
                .on_click(cx.listener(|this, _, window, cx| this.show_start_page(window, cx)))
                .into_any_element(),
        )
    }

    /// While Jnana looks for databases: a spinner, "Looking for databases… · 9 of
    /// 17 · 19 found" and a small bar (`ScanStrip`, compact); a click opens
    /// the palette at Connections, the progress at its top.
    fn render_scan_status(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let discovery = jnana_connections::Discovery::try_global(cx)?;
        let progress = discovery.read(cx).progress();
        if !progress.running {
            return None;
        }
        let count = format!("{} of {} · {} found", progress.done, progress.total, progress.found);
        let text = format!("Looking for databases… · {count}");
        Some(
            h_flex()
                .id("status-scan")
                .test_support()
                .role(gpui_kit::Role::Button)
                .aria_label(SharedString::from(text))
                .px_2()
                .cursor_default()
                .child(jnana_ui::system::ScanStrip::new("status-scan-strip", "Looking for databases…").count(count).progress(progress.fraction()).compact())
                .on_click(cx.listener(|this, _, window, cx| this.open_connections_palette(window, cx)))
                .into_any_element(),
        )
    }

    /// The status bar engine segment's form (QA pass 5, I08): the longest
    /// that fits the room the left side had after the `ix` segments before
    /// it, as laid out last frame. Checked again after this frame's layout
    /// (a resize lays out after render): a different answer draws again.
    ///
    /// The version and then the engine's name give way before anything after
    /// them does. `env` is the environment's word beside the connection's
    /// name, which is short while the engine is: `short` says it is now.
    fn fit_engine(&self, ix: usize, full: &str, name: &str, env: Option<Environment>, short: bool, me: gpui_kit::WeakEntity<Self>, window: &Window) -> EngineFit {
        let rem = window.rem_size();
        let size = rems(0.75).to_pixels(rem);
        let run = window.text_style().to_run(0);
        let measure = |text: &str| {
            let run = gpui_kit::TextRun { len: text.len(), ..run.clone() };
            window.text_system().shape_line(SharedString::from(text.to_string()), size, &[run], None).width
        };
        // Padding (px_2 each side), the mark and its gap, and a little slack
        // for the font the bar is drawn in.
        let chrome = rems(2.5).to_pixels(rem);
        let (full_w, name_w) = (measure(full), measure(name));
        let gap = rems(0.5).to_pixels(rem);
        let handle = self.status_left.clone();
        // Counted with the environment's whole word, or the two would swap
        // back and forth.
        let shortened = env.filter(|_| short).map_or(px(0.), |e| measure(environment_word(e, false)) - measure(environment_word(e, true)));
        let room = move || {
            // Not laid out yet (the first frame): room for all of it.
            if handle.bounds().size.width <= px(0.) {
                return Pixels::MAX;
            }
            let before: Pixels = (0..ix).filter_map(|i| handle.bounds_for_item(i)).map(|b| b.size.width + gap).fold(px(0.), |a, b| a + b);
            let after = (ix + 1..).map_while(|i| handle.bounds_for_item(i)).map(|b| b.size.width + gap).fold(px(0.), |a, b| a + b);
            handle.bounds().size.width - before - after - shortened
        };
        let fit = EngineFit::choose(room(), chrome, full_w, name_w);
        self.status_engine_fit.set(fit);
        window.on_next_frame(move |_, cx| {
            _ = me.update(cx, |this, cx| {
                let now = this.status_engine_fit.get();
                if EngineFit::choose(room(), chrome, full_w, name_w) != now || (env.is_some() && short != (now != EngineFit::Full)) {
                    cx.notify();
                }
            });
        });
        fit
    }

    pub(super) fn render_status_bar(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let me = cx.entity().downgrade();
        let foreground = cx.theme().foreground;
        // Canvas terminal-offline (f1): an agent reconnecting leads the bar.
        // An agent's state never leaves the bar (transparent agency): short
        // of room it ends in "…", the whole line in its tooltip.
        let reconnecting = crate::agents::reconnect::status_line(cx).map(|line| {
            let tip = SharedString::from(line.clone());
            read_out(div().id("status-agent-reconnect").test_support(), tip.clone())
                .px_2()
                .text_xs()
                .text_color(cx.theme().warning)
                .truncate()
                .child(line)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx))
        });
        let connections = ConnectionRegistry::global(cx).read(cx);
        let muted = cx.theme().muted_foreground;
        let dark = cx.theme().is_dark();
        let mut bar = FitBar { track: Some(self.status_left.clone()), ..FitBar::default() };
        if let Some(segment) = reconnecting {
            bar = bar.lead(segment);
        }
        // 11px meta text, as in the mockup's status bar.
        let segment = |id: &'static str, text: SharedString| read_out(div().id(id).test_support(), text.clone()).px_2().text_xs().child(text);
        let now = std::time::Instant::now();
        // The state's mark and words lead the bar, as on the tab and in the sidebar.
        let state_segment = |id: Uuid, state: ConnState, named: AnyElement, text: Option<String>, cx: &App| {
            let color = state.text_color(cx);
            let tip: SharedString = if connections.waits_for_keychain(id) {
                jnana_connections::KEYCHAIN_WAIT.into()
            } else {
                state.tooltip(crate::session::latency_of(connections, id)).into()
            };
            let key = state.words().to_string();
            let spoken = SharedString::from(text.clone().unwrap_or_else(|| state.words().to_string()));
            let segment = read_out(h_flex().id("status-connection-state").test_support(), spoken)
                .px_2()
                .gap_1p5()
                .text_xs()
                .text_color(color)
                .min_w_0()
                .child(StatusMark::new(state))
                // The connection's name, right after its mark.
                .child(named)
                .children(text);
            told_while(&key, tip, segment)
        };
        // QA Run 12 item 6: the connection whose tab is in front, at once
        // (the registry's active one lagged a switch behind when something
        // brought a tab forward without pointing the registry at it).
        let front_id = self.conns.active_id().or_else(|| connections.active());
        match front_id.map(|id| (id, connections.connection(id), connections.status(id))) {
            // Connected: a live connection, or a session published without
            // one (a simulated session in headless tests).
            Some((id, conn, status)) if conn.is_some() || status == ConnStatus::Connected => {
                // The front tab's query connection (the one it holds, else
                // its last, else the first open); its details as published,
                // so a reconnect shows its new pid.
                let own = self.active_tab().and_then(|t| t.read(cx).own_session_key(cx)).filter(|k| k.connection == id);
                let key = own.or_else(|| connections.primary(id)).unwrap_or(SessionKey::first(id));
                // The pid names the connection the front tab holds (running
                // on it, or pinned); a tab holding none names none.
                let held = self.active_tab().and_then(|t| jnana_connections::pool_ui::front_connection(t.entity_id(), id, cx));
                let info = &connections
                    .server_info(key)
                    .cloned()
                    .or_else(|| conn.as_ref().map(|c| c.info.clone()))
                    .unwrap_or_default();
                let engine = conn.as_ref().map(|c| c.engine()).or_else(|| connections.profile(id).map(|p| p.engine)).unwrap_or(jnana_db::Engine::DEFAULT);
                // The front tab's session's link, not the connection's worst;
                // a tab with no session says the connection's state alone,
                // never another session's loss.
                // With every session of the connection lost, that is its state.
                let link = own
                    .and_then(|k| connections.snapshot(k))
                    .map(|s| s.link)
                    .or_else(|| connections.connection_lost(id).then_some(jnana_db::Link::Lost));
                let state = crate::session::derive(&connections.status(id), link);
                let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
                let env = connections.profile(id).and_then(|p| p.environment).filter(|e| e.is_marked());
                // Short beside a shortened engine (no version yet: whole).
                let short = !info.version.trim().is_empty() && self.status_engine_fit.get() != EngineFit::Full;
                let mark = connections.profile(id).map(|p| p.mark()).unwrap_or(jnana_db::EngineMark::Postgres);
                let read_only = connections.profile(id).filter(|p| p.read_only).map(|p| read_only_reason(&p.display_name()));
                // Board CS: the status bar follows the front tab, terminals
                // included ("Terminal 1: Session lost" + Reconnect).
                let front = self.front_terminal_word(id, cx).map(|(t, w)| (t.read(cx).title().to_string(), w));
                // A query or table tab in front that lost its session says so
                // while the connection lives.
                let lost_tab = (front.is_none() && state == ConnState::Connected).then(|| self.front_lost_tab(id, cx)).flatten();
                let query_tab = lost_tab.is_some();
                let tab_failed = lost_tab.as_ref().is_some_and(|t| t.read(cx).reconnect_failed());
                let front = front.or_else(|| lost_tab.map(|t| (t.read(cx).title().to_string(), ConnWord::SessionLost { ago: None })));
                // A terminal in front tells its own session, never a query
                // tab's behind it.
                let front_state = if front.is_some() { ConnState::Connected } else { state.clone() };
                let mut told = conn_line::status_line(&front_state, self.sessions.since(id, now), &name, front.as_ref().map(|(t, w)| (t.as_str(), w.clone())));
                if tab_failed && let Some((_, text, _)) = told.as_mut()
                    && let Some((title, _)) = front.as_ref()
                {
                    *text = format!("{title}: Couldn\u{2019}t reconnect");
                }
                if query_tab && let Some((_, _, actions)) = told.as_mut() {
                    actions.iter_mut().for_each(|(_, target)| *target = conn_line::Target::Tab);
                }
                let lost = state == ConnState::Lost || told.is_some();
                if connections.waits_for_keychain(id) {
                    bar = bar.lead(state_segment(id, state, connection_name(&name, env, short, read_only.clone(), cx), Some(jnana_connections::KEYCHAIN_WAIT.to_string()), cx));
                } else if let Some((word, text, actions)) = told {
                    // Run 12e: after the user's Esc on an open, Retry.
                    let actions = conn_line::after_a_stop(actions, self.open_stopped(id, cx));
                    let actions = self.without_box_retry(id, actions, cx);
                    // Words that name the connection themselves still say
                    // it is read-only.
                    let named = match words_name_it(&word) {
                        false => Some(connection_name(&name, env, short, read_only.clone(), cx)),
                        true => read_only.clone().map(|reason| read_only_word(reason, cx)),
                    };
                    bar = bar.lead(cs_segment("status-connection-state", &word, named, text, cx));
                    for button in cs_buttons(me.clone(), id, &actions) {
                        bar = bar.right(button);
                    }
                } else {
                    bar = bar.lead(state_segment(id, state, connection_name(&name, env, short, read_only.clone(), cx), None, cx));
                    // CS row 3: another tab's lost session, named at the
                    // right end.
                    if let Some(title) = self.lost_tab_title(id, cx) {
                        bar = bar.right(cs_segment("status-lost-tab", &ConnWord::SessionLost { ago: None }, None, format!("{title}: Session lost"), cx));
                    }
                }
                let full_version: SharedString = info.version.clone().into();
                // A detail not known yet (server info still loading) takes no
                // room: an empty segment would leave a gap in the row.
                let known = |text: &str| (!text.trim().is_empty()).then(|| SharedString::from(text.to_string()));
                // QA pass 5 (I08): never cut mid-word. Short of room the
                // engine drops its version, then shows its mark alone (the
                // full version in its tooltip, as always).
                let engine_text = (!info.version.trim().is_empty()).then(|| {
                    let full = short_version(&info.version);
                    let product = product_name(&full, engine);
                    let fit = self.fit_engine(bar.left.len(), &full, &product, env, short, me.clone(), window);
                    match fit {
                        EngineFit::Full => Some(full),
                        EngineFit::Name => Some(product),
                        EngineFit::Mark => None,
                    }
                });
                bar = bar
                    .when_some(engine_text, |bar, text| {
                        bar.left(
                            read_out(h_flex().id("server-version").test_support(), full_version.clone())
                                .flex_none()
                                .px_2()
                                .gap_1()
                                .items_center()
                                .text_xs()
                                .text_color(foreground)
                                // The database's mark before its version (phase 11f).
                                .child(jnana_ui::engine_mark(mark).size(rems(0.75)).text_color(jnana_ui::engine_color(mark, dark)))
                                .children(text)
                                .tooltip(move |window, cx| Tooltip::new(full_version.clone()).build(window, cx)),
                        )
                    })
                    // As in the approved mockup: plain gaps, no dividers.
                    .when_some(known(&info.current_database), |bar, db| bar.left(segment("status-database", db).text_color(muted)))
                    // Run 8: a table or view tab shows its table's schema
                    // (as its tab's name does), not its session's.
                    .when_some(
                        self.active_tab()
                            .and_then(|t| t.read(cx).table_target().map(|t| t.schema().clone()))
                            .or_else(|| self.front_schema().map(|t| t.read(cx).schema().clone()))
                            .or_else(|| self.front_edit().map(|t| t.read(cx).schema().clone()))
                            .or_else(|| connections.current_schema(key))
                            .filter(|s| s.as_ref() != info.current_database && !s.trim().is_empty()),
                        |bar, schema| bar.left(segment("status-schema", schema).text_color(muted)),
                    )
                    .when_some(known(&info.current_user), |bar, user| bar.left(segment("status-user", user).text_color(muted)))
                    .when_some(held, |bar, (_, pin)| {
                        let title: SharedString = jnana_connections::pool_ui::pid_title(pin.as_ref()).into();
                        let pid = jnana_connections::session_id_label(engine, &info.session_id);
                        bar.left(
                            segment("status-pid", pid.into())
                                .text_color(muted)
                                .tooltip(move |window, cx| Tooltip::new(title.clone()).build(window, cx)),
                        )
                    });
                // QA Run 3, D10: your transaction in a terminal (its own
                // session) shows too, the front terminal's first, whether
                // or not a terminal is in front, an agent's terminal
                // included. Not a transaction the agent owns (its BEGIN, its
                // Autocommit-off write), nor one an agent waits on (the
                // Commit bar and its status say that).
                // QA Run 12 (defect 6): released, the agent's transaction is
                // the user's.
                let agent_holds = crate::agents::hold_of(id, cx).is_some();
                let yours = |t: &Entity<jnana_terminal::TerminalTab>| {
                    let t = t.read(cx);
                    let txn = t.session_key().and_then(|k| connections.txn(k));
                    user_txn_shows(
                        txn.is_some_and(|x| !x.writes.is_empty() || x.uncounted()),
                        t.agent_own_txn().is_some() && (agent_holds || t.agent().is_some()),
                        t.commit_waiter().is_some() || t.holds_write(),
                    )
                };
                let front_terminal = self.front_terminal().filter(|t| yours(t)).and_then(|t| t.read(cx).session_key());
                let terminal_keys: Vec<SessionKey> =
                    self.terminals.iter().filter(|(c, t)| *c == id && yours(t)).filter_map(|(_, t)| t.read(cx).session_key()).collect();
                // The front tab's own session only, never another tab's.
                let txn_key = status_txn_key(own, front_terminal, &terminal_keys, |k| connections.txn(k).is_some());
                bar = if lost {
                    // A lost session (Manual profiles wait here): its
                    // Reconnect is already at the right end (board CS).
                    bar
                } else if let Some((key, txn)) = txn_key.and_then(|k| connections.txn(k).map(|t| (k, t))) {
                    // Writes the server holds but Jnana couldn't count say
                    // so (phase 14n), never "0 writes".
                    let text: SharedString = txn_status_text(txn.uncounted()).into();
                    let fg = cx.theme().foreground;
                    let me = me.clone();
                    bar.left(
                        h_flex()
                            .id("status-transaction")
                            .test_support()
                            .role(gpui_kit::Role::Button)
                            .aria_label(text.clone())
                            // A click brings its tab forward with the Commit
                            // bar in view (query-owner's show_commit_bar).
                            .cursor_pointer()
                            .hover(move |s| s.text_color(fg))
                            .on_click(move |_, window, cx| {
                                _ = me.update(cx, |this, cx| this.open_commit_bar(key, window, cx));
                            })
                            .px_2()
                            .gap_1()
                            .text_xs()
                            .text_color(cx.theme().warning)
                            .child(Icon::new(AppIcon::Warning).xsmall())
                            .child(text),
                    )
                } else {
                    // No commit-mode word: every connection waits for COMMIT.
                    bar
                };
                // The connection's query connections, which open the popover.
                if let Some(pool) = self.render_pool_segment(id, me.clone(), cx) {
                    bar = bar.left(pool);
                }
                // Known before running: the connection can't stop statements.
                if matches!(connections.capabilities(id).map(|c| &c.cancel), Some(jnana_db::CancelPath::Unavailable(_))) && !lost {
                    bar = bar.left(
                        segment("status-cancel-unavailable", "Cancel unavailable".into()).text_color(muted),
                    );
                }
            }
            Some((id, _, _)) => {
                let name = connections.profile(id).map(|p| p.display_name()).unwrap_or_default();
                let state = crate::session::state_of(connections, id);
                let env = connections.profile(id).and_then(|p| p.environment).filter(|e| e.is_marked());
                let read_only = connections.profile(id).filter(|p| p.read_only).map(|p| read_only_reason(&p.display_name()));
                if connections.waits_for_keychain(id) {
                    // Why it doesn't connect: macOS's keychain prompt waits.
                    bar = bar.lead(state_segment(id, state, connection_name(&name, env, false, read_only, cx), Some(jnana_connections::KEYCHAIN_WAIT.to_string()), cx));
                } else if let Some((word, text, actions)) = conn_line::status_line(&state, self.sessions.since(id, now), &name, None) {
                    // Board CS: the same words, mark and buttons as the
                    // switcher (idle offers Connect, row 9; Password
                    // refused, Enter password… and Retry, row 10).
                    let word = if state == ConnState::Idle && self.waits_for_click(id, cx) { ConnWord::WaitingForConnect } else { word };
                    let text = if word == ConnWord::WaitingForConnect { word.label().to_string() } else { text };
                    let actions = conn_line::after_a_stop(actions, self.open_stopped(id, cx));
                    let actions = self.without_box_retry(id, actions, cx);
                    let named = match words_name_it(&word) {
                        false => Some(connection_name(&name, env, false, read_only, cx)),
                        true => read_only.map(|reason| read_only_word(reason, cx)),
                    };
                    bar = bar.lead(cs_segment("status-connection-state", &word, named, text, cx));
                    for button in cs_buttons(me.clone(), id, &actions) {
                        bar = bar.right(button);
                    }
                }
            }
            None => bar = bar.left(segment("status-no-connection", "No connection".into()).text_color(muted)),
        }
        let limit = AppPrefs::global(cx).row_limit();
        // An AI agent connected: who, and Disconnect (docs/AGENTS.md).
        #[cfg(unix)]
        let pill_ws = cx.entity().downgrade();
        let open_pill = move |window: &mut Window, cx: &mut App| {
            _ = pill_ws.update(cx, |ws, cx| ws.open_agent_from_pill(window, cx));
        };
        let pill_words = agent_status_ui::pill_words(self, cx);
        // One running clock in the bar (QA, build 5): the agent's pill says
        // "<agent> · running 3.6 s" for its statement; the plain segment
        // below is for the user's own.
        let pill_runs = pill_words.as_ref().is_some_and(|(w, _)| w.contains(" · running "));
        if let Some(pill) = crate::agents::status_pill(pill_words, self.agent_txn_pill(cx), self.front_connection(), open_pill, cx) {
            bar = bar.right(pill);
            // While an agent is connected the bar's top line is the accent
            // colour: Jnana is being worked in (the user asked for it).
            bar = bar.border_color(cx.theme().ring);
        }
        // ER5: while the front terminal runs a statement, the bar says so,
        // ticking (the panel's 100 ms tick redraws it).
        if let Some(elapsed) = self.front_terminal().and_then(|t| t.read(cx).running_elapsed()).filter(|_| !pill_runs) {
            bar = bar.right(
                read_out(h_flex().id("status-terminal-running").test_support(), format!("Running · {}", jnana_terminal::prompt::clock(elapsed)).into())
                    .px_2()
                    .gap_1p5()
                    .items_center()
                    .text_xs()
                    .text_color(jnana_ui::Accent::RunTime.color(cx))
                    .child(jnana_ui::StateMark::new(jnana_ui::MarkKind::Running).tight())
                    .child(div().font_features(jnana_ui::tabular_figures()).child(jnana_terminal::prompt::running(elapsed))),
            );
        }
        if let Some(scan) = self.render_scan_status(cx) {
            bar = bar.right(scan);
        }
        if let Some(status) = self.render_save_status(cx) {
            bar = bar.right(status);
        }
        // After a file's save, before the quiet hints.
        if let Some(trouble) = self.render_connections_trouble(cx) {
            bar = bar.right(trouble);
        }
        if let Some(note) = self.render_closed_note(cx) {
            bar = bar.right(note);
        }
        // The editor's segments (Statements, Saved, the cursor) only while
        // a query tab is in front, not a terminal.
        let editor_front = self.front_terminal().is_none();
        // A tab with statements lists them on ⌘E.
        if editor_front && self.active_tab().is_some_and(|t| !t.read(cx).sql(cx).trim().is_empty()) {
            bar = bar.right(
                read_out(h_flex().id("status-statements").test_support(), "Statements".into())
                    .px_2()
                    .gap_1()
                    .text_xs()
                    .text_color(muted)
                    .child("Statements")
                    .child(Shortcut::new(Box::new(jnana_ui::actions::OpenStatements), Some(QUERY_CONTEXT)).plain()),
            );
        }
        // A script whose file holds the tab's text.
        // Not where the tab holds text its file hasn't taken (changed on
        // disk, not UTF-8), whatever the last write came to.
        if editor_front && self.active_tab().is_some_and(|t| t.read(cx).file_gone()) {
            bar = bar.right(segment("status-gone", "File deleted or moved".into()).text_color(muted));
        } else if editor_front && self.active_tab().is_some_and(|t| t.read(cx).save_state(cx) == Some(jnana_scripts::SaveState::Saved) && !t.read(cx).is_unsaved(cx)) {
            bar = bar.right(segment("status-saved", "Saved".into()).text_color(muted));
        }
        // A table tab's query line can't be typed in: no cursor to tell.
        let editor_front = editor_front && self.active_tab().is_some_and(|t| !t.read(cx).is_table_tab());
        bar.when(editor_front, |bar| {
            let cursor: SharedString = format!("Ln {}, Col {}", self.cursor.0, self.cursor.1).into();
            bar.right(segment("status-cursor", cursor).text_color(muted))
        })
        .right(segment("status-limit", format!("Limit {}", fmt::counted(limit as u64, "row")).into()).text_color(muted))
        // At the very end, on the side the bar never clips.
        .when_some(self.render_update_item(cx), |bar, item| bar.right(item))
        .into_any_element()
    }
}

/// The status bar's segments, built as on the kit's `StatusBar`, laid out
/// so it fits a narrow window (QA pass 2, 42: at ~550 px the bar ran out of
/// the window and lost Limit): the right side (the agent's pill, Limit)
/// keeps its width, and the left side takes what is left and clips at its
/// end. The kit's left region doesn't shrink below its content.
///
/// Never cut mid-word (QA pass 5, I08): the left side is one row whose
/// segments wrap, and the wrapped row is out of sight, so a segment that
/// doesn't fit goes whole (with the ones after it). Its width and each
/// segment's are tracked (`track`) so the engine segment can shorten first.
///
/// An agent's state is the exception (`lead`): it comes first, stays, and
/// ends in "…" when short of room; the plain segments after it give way.
#[derive(Default)]
struct FitBar {
    /// Each left segment, and whether it shrinks (an agent's state) rather
    /// than going whole.
    left: Vec<(AnyElement, bool)>,
    right: Vec<AnyElement>,
    border: Option<gpui_kit::Hsla>,
    track: Option<gpui_kit::ScrollHandle>,
}

/// The status bar's engine segment, longest first: "PostgreSQL 16.15",
/// "PostgreSQL", the mark alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum EngineFit {
    Full,
    Name,
    Mark,
}

impl EngineFit {
    /// The longest form that fits `room`, given the widths of the full and
    /// short words and of the mark with its padding (`chrome`).
    fn choose(room: Pixels, chrome: Pixels, full: Pixels, name: Pixels) -> Self {
        if chrome + full <= room {
            EngineFit::Full
        } else if chrome + name <= room {
            EngineFit::Name
        } else {
            EngineFit::Mark
        }
    }
}

/// The product's name in a short version string, without its version:
/// "PostgreSQL 16.15" → "PostgreSQL", "MariaDB 11.4.2" → "MariaDB"; the
/// engine's label when none is left.
fn product_name(short: &str, engine: jnana_db::Engine) -> String {
    let words: Vec<&str> = short.split_whitespace().take_while(|w| !w.starts_with(|c: char| c.is_ascii_digit())).collect();
    if words.is_empty() { engine.label().to_string() } else { words.join(" ") }
}

impl gpui_kit::prelude::FluentBuilder for FitBar {}

impl FitBar {
    fn left(mut self, item: impl IntoElement) -> Self {
        self.left.push((item.into_any_element(), false));
        self
    }

    /// An agent's state: never hidden, truncated with "…" instead.
    fn lead(mut self, item: impl IntoElement) -> Self {
        self.left.push((item.into_any_element(), true));
        self
    }

    fn right(mut self, item: impl IntoElement) -> Self {
        self.right.push(item.into_any_element());
        self
    }

    fn border_color(mut self, color: gpui_kit::Hsla) -> Self {
        self.border = Some(color);
        self
    }

    fn into_any_element(self) -> AnyElement {
        // One row tall (an xsmall control's height): a wrapped segment is
        // below it, out of sight.
        let left = h_flex()
            .id("status-left")
            .w_full()
            .min_w_0()
            .h_5()
            .flex_wrap()
            .content_start()
            .overflow_hidden()
            .items_center()
            .gap_x_2()
            .gap_y_2()
            .when_some(self.track, |left, handle| left.track_scroll(&handle))
            .children(self.left.into_iter().map(|(l, shrinks)| match shrinks {
                // First on the row, it shrinks to the row's width and keeps
                // its line; the others wrap out of sight.
                true => div().flex_shrink(1.).min_w_0().overflow_hidden().child(l),
                false => div().flex_none().child(l),
            }));
        StatusBar::new()
            .when_some(self.border, |bar, color| bar.border_color(color))
            .child(left)
            .children(self.right.into_iter().map(|r| div().flex_none().child(r)))
            .into_any_element()
    }
}

/// The session whose open transaction the status bar's "Transaction open"
/// names (QA Run 3, D10): the front terminal's (yours) when a terminal is in
/// front, else the front tab's session `front`, else any terminal of yours
/// on the connection (`terminals`) that holds one. A terminal runs on a
/// session of its own, so `front` alone never saw it.
fn status_txn_key(front: Option<SessionKey>, front_terminal: Option<SessionKey>, terminals: &[SessionKey], open: impl Fn(SessionKey) -> bool) -> Option<SessionKey> {
    front_terminal.into_iter().chain(front).chain(terminals.iter().copied()).find(|k| open(*k))
}

/// Whether a terminal's open transaction is the status bar's "Transaction
/// open" (QA Run 3, D10): it holds writes, the agent doesn't own it, and no
/// agent waits on it. Any terminal, an agent's included: the user can type
/// their own BEGIN there.
fn user_txn_shows(open_with_writes: bool, agent_owns: bool, agent_waits: bool) -> bool {
    open_with_writes && !agent_owns && !agent_waits
}

/// Board CS: a state in the status bar, in ConnWord's mark, words and
/// colour ("Terminal 1: Session lost · 1 min ago").
fn cs_segment(id: &'static str, word: &ConnWord, named: Option<AnyElement>, text: String, cx: &App) -> AnyElement {
    let tip = SharedString::from(text.clone());
    let segment = read_out(h_flex().id(id).test_support(), tip.clone())
        .px_2()
        .gap_1p5()
        .items_center()
        .text_xs()
        .text_color(word.color(cx))
        .min_w_0()
        .child(word.mark())
        .children(named)
        .child(div().min_w_0().truncate().child(text));
    told_while(&tip, tip.clone(), segment).into_any_element()
}

/// Whether the state's words say the connection's name themselves ("shop
/// isn’t answering", not "Session lost · 1 min ago").
fn words_name_it(word: &ConnWord) -> bool {
    matches!(word, ConnWord::Connecting | ConnWord::Reconnecting | ConnWord::NotAnswering { .. } | ConnWord::PasswordRefused)
}

/// `segment` as a screen reader hears it: words with no role are left out of
/// the accessibility tree altogether. The label and the value both carry
/// them, as a reader takes a label's words from either.
fn read_out<E: gpui_kit::StatefulInteractiveElement>(segment: E, words: SharedString) -> E {
    segment.role(gpui_kit::Role::Label).aria_label(words.clone()).aria_value(words)
}

/// Why connection `name` says "Read-only", in its tooltip.
pub(super) fn read_only_reason(name: &str) -> SharedString {
    format!("{name} is read-only: statements that write are refused.").into()
}

/// The quiet word for a read-only connection, the reason on hover: seen in
/// every tab before anything is tried.
fn read_only_word(reason: SharedString, cx: &App) -> AnyElement {
    read_out(div().id("status-read-only").test_support(), "Read-only".into())
        .flex_none()
        .text_xs()
        .font_weight(FontWeight::NORMAL)
        .text_color(cx.theme().muted_foreground)
        .child("Read-only")
        .tooltip(move |window, cx| Tooltip::new(reason.clone()).build(window, cx))
        .into_any_element()
}

/// The connection's name, the bar's strong text, cut when long and whole in
/// its tooltip; Production and Staging say so beside it, never cut, and so
/// does a read-only connection.
fn connection_name(name: &str, env: Option<Environment>, short: bool, read_only: Option<SharedString>, cx: &App) -> AnyElement {
    let whole = SharedString::from(name.to_string());
    let tip = whole.clone();
    let said = env.map_or_else(|| whole.clone(), |e| format!("{name}, {}", e.label()).into());
    h_flex()
        .min_w_0()
        .gap_1p5()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .child(
            read_out(div().id("status-connection-name").test_support(), said)
                .min_w_0()
                .max_w(rems(16.))
                .truncate()
                .text_color(cx.theme().foreground)
                .child(whole)
                .tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx)),
        )
        .when_some(env, |line, e| {
            line.child(
                div()
                    .id("status-connection-env")
                    .test_support()
                    .flex_none()
                    .text_color(jnana_ui::environment_color(e, cx.theme()))
                    .child(jnana_ui::environment_word(e, short)),
            )
        })
        .children(read_only.map(|reason| read_only_word(reason, cx)))
        .into_any_element()
}

/// Board CS15: the state's buttons at the status bar's right end, the same
/// as the switcher's (Connect, Reconnect, Retry, Enter password…).
fn cs_buttons(ws: WeakEntity<Workspace>, id: Uuid, actions: &[(ConnAction, conn_line::Target)]) -> Vec<AnyElement> {
    actions
        .iter()
        .enumerate()
        .map(|(i, (action, target))| {
            let (action, target, ws) = (*action, *target, ws.clone());
            let button_id = if i == 0 { SharedString::from("status-reconnect") } else { SharedString::from(format!("status-action-{i}")) };
            Button::new(button_id)
                .outline()
                .xsmall()
                .label(action.label())
                .on_click(move |_, window, cx| {
                    _ = ws.update(cx, |ws, cx| ws.run_conn_action(id, action, target, window, cx));
                })
                .into_any_element()
        })
        .collect()
}

/// The status bar's open-transaction words: "Transaction open", or
/// "Transaction open · writes not counted" when the server holds writes
/// Jnana couldn't count (phase 14n).
fn txn_status_text(uncounted: bool) -> String {
    if uncounted {
        format!("Transaction open · {}", jnana_terminal::prompt::writes_text(0, true))
    } else {
        "Transaction open".into()
    }
}

/// "PostgreSQL 16.15 (Ubuntu 16.15-0ubuntu0.24.04.1)" → "PostgreSQL 16.15";
/// the full string stays available in a tooltip.
fn short_version(version: &str) -> String {
    let head = version.split(" (").next().unwrap_or(version);
    let head = head.split(" on ").next().unwrap_or(head);
    head.trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::px;

    #[test]
    fn uncounted_writes_say_so_in_the_status_bar_and_pool() {
        assert_eq!(txn_status_text(false), "Transaction open");
        assert_eq!(txn_status_text(true), "Transaction open · writes not counted");
    }

    /// QA Run 3, D10: your transaction in a terminal (its own session)
    /// reaches the status bar, terminal in front or not.
    #[test]
    fn the_status_bar_finds_your_terminals_transaction() {
        let id = uuid::Uuid::new_v4();
        let (query, term) = (SessionKey::first(id), SessionKey::new(id, jnana_db::SessionId::terminal(1)));
        assert_ne!(query, term);
        // Nothing open: no item.
        assert_eq!(status_txn_key(Some(query), None, &[term], |_| false), None);
        // A terminal behind a query tab holds it: found.
        assert_eq!(status_txn_key(Some(query), None, &[term], |k| k == term), Some(term));
        // The query tab's own transaction comes first when no terminal is in front.
        assert_eq!(status_txn_key(Some(query), None, &[term], |_| true), Some(query));
        // The terminal in front: its own.
        assert_eq!(status_txn_key(Some(query), Some(term), &[term], |_| true), Some(term));
        // A tab with no session of its own names none.
        assert_eq!(status_txn_key(None, None, &[], |_| true), None);
        // Which terminal transactions count: yours with writes, in any
        // terminal. Run 3's case: your own BEGIN and write typed in the
        // agent's "Qa19Bot · Terminal 9", no agent waiting: it shows.
        assert!(user_txn_shows(true, false, false), "your transaction in an agent's terminal");
        assert!(!user_txn_shows(false, false, false), "no writes yet");
        assert!(!user_txn_shows(true, true, false), "the agent's own (its BEGIN, its Autocommit-off write)");
        assert!(!user_txn_shows(true, false, true), "an agent waits on it: the Commit bar says so");
        // The pool's copy can't use the terminal's words; they must match.
        assert_eq!(jnana_connections::pool_ui::NOT_COUNTED, jnana_terminal::prompt::NOT_COUNTED);
        assert_eq!(
            jnana_connections::pool_ui::ConnState::InTransaction(None).text(),
            format!("In transaction, {}", jnana_terminal::prompt::writes_text(0, true))
        );
    }

    /// QA pass 5 (I08): the engine shortens in steps, never mid-word.
    #[test]
    fn the_engine_shortens_in_steps() {
        assert_eq!(product_name("PostgreSQL 16.15", jnana_db::Engine::Postgres), "PostgreSQL");
        assert_eq!(product_name("MariaDB 11.4.2", jnana_db::Engine::MySql), "MariaDB");
        assert_eq!(product_name("16.15", jnana_db::Engine::Postgres), "PostgreSQL");
        let (chrome, full, name) = (px(40.), px(110.), px(70.));
        assert_eq!(EngineFit::choose(px(-30.), chrome, full, name), EngineFit::Mark, "an agent's line took the row");
        assert_eq!(EngineFit::choose(px(200.), chrome, full, name), EngineFit::Full);
        assert_eq!(EngineFit::choose(px(120.), chrome, full, name), EngineFit::Name, "the version goes first");
        assert_eq!(EngineFit::choose(px(60.), chrome, full, name), EngineFit::Mark, "then the name");
    }
}
