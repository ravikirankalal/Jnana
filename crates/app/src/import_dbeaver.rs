//! Import from DBeaver… (phase 11d, boards `ConnImportFind`, `ConnImport1`,
//! `ConnImport2`, `ConnImport3`): the fallback when the scan could not read
//! DBeaver. Find (only when no workspace is in the usual places) → What to
//! bring → Connections (each saved password tried read only, live) → Done
//! (each connection with its Often used tables and Open; Undo import until
//! Jnana quits).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Theme, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex, v_flex,
};
use gpui_kit::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Context, ElementId, Entity, FontWeight, Global, Hsla,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Task, WeakEntity, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_connections::{Discovery, ProfileStore, StatementLog};
use jnana_db::found::{SignIn, SignInKind};
use jnana_db::import::dbeaver::{self, Found, Looked, PlanRow, Workspace as DbWorkspace};
use jnana_db::{Environment, PasswordSource};
use jnana_ui::intent::Intent;
use jnana_ui::system::{LoadingRow, MetaLine};
use uuid::Uuid;

use crate::dbeaver::ImportRecord;
use crate::workspace::Workspace;

/// How many sign-in tries run at once.
const AT_ONCE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    /// Looking in the usual places.
    Looking,
    Find,
    What,
    Connections,
    /// Importing (scripts copied, statements added).
    Importing,
    Done,
}

/// What step 1 lets the user leave behind.
#[derive(Debug, Clone, Copy)]
struct Bring {
    passwords: bool,
    session: bool,
    scripts: bool,
    statements: bool,
}

/// One imported connection, for step 3.
struct Imported {
    id: Uuid,
    /// Already saved before the import: only its scripts came, to the
    /// saved one.
    saved_before: bool,
    /// The saved connection its scripts went to: the one it was already
    /// saved as, or the one the merge pass joined it into (QA N3). Said as
    /// "Scripts added to Ledger", not as a connection imported.
    added_to: Option<String>,
    name: String,
    environment: Option<Environment>,
    sign_in: SignIn,
    asks: bool,
    scripts: usize,
    statements: usize,
    session_sql: String,
    tnsalias: Option<String>,
    often: Vec<String>,
    host: String,
    needs_you: Option<String>,
    /// Scripts DBeaver linked to no connection, brought into this one's
    /// folder (the first imported).
    unlinked: usize,
    /// "shop › sales": where it opens.
    opens_in: Option<String>,
}

pub struct ImportDialog {
    page: Page,
    looked: Vec<Looked>,
    root: Option<PathBuf>,
    found: Option<Arc<Found>>,
    plan: Vec<PlanRow>,
    error: Option<String>,
    bring: Bring,
    /// Step 2's rows by position in `plan` (sorted as shown): two DBeaver
    /// connections can share a key (Ledger and ledger-dev, one saved
    /// Ledger), so nothing here is keyed by it (last QA D2).
    ticked: HashSet<usize>,
    sign_ins: HashMap<usize, SignIn>,
    queue: VecDeque<usize>,
    trying: HashMap<usize, Task<()>>,
    imported: Vec<Imported>,
    undo: Option<usize>,
    undone: bool,
    /// Copies the merge pass took that Undo import couldn't take back.
    undo_left: Vec<String>,
    workspace: Option<WeakEntity<Workspace>>,
    _task: Option<Task<()>>,
}

/// The workspace of each window, for Open on step 3.
#[derive(Default)]
struct Workspaces(HashMap<AnyWindowHandle, WeakEntity<Workspace>>);

impl Global for Workspaces {}

/// The shell notes its workspace for the window (Open on step 3 goes there).
pub(crate) fn register_workspace(window: &Window, workspace: WeakEntity<Workspace>, cx: &mut App) {
    cx.default_global::<Workspaces>().0.insert(window.window_handle(), workspace);
}

/// The workspace of `window`, as the shell noted it.
pub(crate) fn workspace_of(window: &Window, cx: &App) -> Option<WeakEntity<Workspace>> {
    cx.try_global::<Workspaces>().and_then(|w| w.0.get(&window.window_handle()).cloned())
}

impl ImportDialog {
    fn new(workspace: Option<WeakEntity<Workspace>>, cx: &mut Context<Self>) -> Self {
        let mut this = Self::bare(workspace);
        Self::hold_scans(cx);
        let task = cx.background_spawn(async move { dbeaver::locate::find(&crate::dbeaver::usual_places()) });
        this._task = Some(cx.spawn(async move |this, cx| {
            let (ws, looked) = task.await;
            _ = this.update(cx, |this, cx| {
                this.looked = looked;
                match ws {
                    Some(ws) => this.read_workspace(ws, cx),
                    None => {
                        this.page = Page::Find;
                        cx.notify();
                    }
                }
            });
        }));
        this
    }

    /// While the window is open what comes is chosen here: a scan ending
    /// meanwhile brings no scripts by itself.
    fn hold_scans(cx: &mut Context<Self>) {
        let Some(discovery) = Discovery::try_global(cx) else { return };
        discovery.update(cx, |d, _| d.hold_bringing());
        cx.on_release(move |_, cx| discovery.update(cx, |d, _| d.release_bringing())).detach();
    }

    /// The dialog before it looks anywhere.
    fn bare(workspace: Option<WeakEntity<Workspace>>) -> Self {
        Self {
            page: Page::Looking,
            looked: Vec::new(),
            root: None,
            found: None,
            plan: Vec::new(),
            error: None,
            bring: Bring { passwords: true, session: true, scripts: true, statements: true },
            ticked: HashSet::new(),
            sign_ins: HashMap::new(),
            queue: VecDeque::new(),
            trying: HashMap::new(),
            imported: Vec::new(),
            undo: None,
            undone: false,
            undo_left: Vec::new(),
            workspace,
            _task: None,
        }
    }

    /// Reads `ws` and plans the import against the saved connections.
    fn read_workspace(&mut self, ws: DbWorkspace, cx: &mut Context<Self>) {
        let existing = ProfileStore::global(cx).read(cx).profiles().to_vec();
        let task = cx.background_spawn(async move {
            let found = dbeaver::read(&ws);
            let plan = dbeaver::plan(&found, &existing);
            (ws.root, found, plan)
        });
        self._task = Some(cx.spawn(async move |this, cx| {
            let (root, found, plan) = task.await;
            _ = this.update(cx, |this, cx| {
                if found.connections.is_empty() && found.unsupported.is_empty() {
                    this.error = Some(match found.notes.first() {
                        Some(note) => format!("No connections there: {note}"),
                        None => "No DBeaver connections there.".into(),
                    });
                    this.page = Page::Find;
                } else {
                    // The order step 2 shows, so a row's position is its key.
                    let mut plan = plan;
                    sort_rows(&mut plan);
                    this.ticked = first_ticks(&plan);
                    this.sign_ins.clear();
                    this.queue.clear();
                    this.trying.clear();
                    this.root = Some(root);
                    this.found = Some(Arc::new(found));
                    this.plan = plan;
                    this.error = None;
                    this.page = Page::What;
                }
                cx.notify();
            });
        }));
    }

    /// Choose folder… / Choose file…: what the user points to.
    fn choose(&mut self, files: bool, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
            files,
            directories: !files,
            multiple: false,
            prompt: Some("Choose".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let Some(path) = picked.await.ok().and_then(Result::ok).flatten().and_then(|p| p.into_iter().next()) else {
                return;
            };
            _ = this.update(cx, |this, cx| match dbeaver::locate::open(&path) {
                Ok(ws) => this.read_workspace(ws, cx),
                Err(e) => {
                    this.error = Some(e);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Step 2: every saved password is tried, read only, 4 at a time.
    fn start_sign_ins(&mut self, cx: &mut Context<Self>) {
        if !self.bring.passwords {
            self.sign_ins.clear();
            return;
        }
        for (ix, row) in self.plan.iter().enumerate() {
            if self.sign_ins.contains_key(&ix) || row.imported.profile.password.is_empty() || !row.imported.needs_you.is_empty() {
                continue;
            }
            // The same gate as the scan's: this computer only, once.
            let profile = &row.imported.profile;
            let take = match Discovery::try_global(cx) {
                Some(d) => d.update(cx, |d, _| d.claim_sign_in(profile)),
                None => jnana_db::found::ends_here(profile) && profile.environment != Some(Environment::Production),
            };
            if !take {
                continue;
            }
            self.sign_ins.insert(ix, SignIn::Trying);
            self.queue.push_back(ix);
        }
        self.pump(cx);
    }

    fn pump(&mut self, cx: &mut Context<Self>) {
        while self.trying.len() < AT_ONCE {
            let Some(key) = self.queue.pop_front() else { return };
            let Some(profile) = self.plan.get(key).map(|r| r.imported.profile.clone()) else { continue };
            let k = key;
            let task = cx.spawn(async move |this, cx| {
                let tried = profile.clone();
                let result = jnana_ui::on_tokio(&(), async move {
                    if !jnana_db::found::may_sign_in_now(&profile).await {
                        return None;
                    }
                    Some(jnana_db::found::try_sign_in(&profile).await)
                })
                .await;
                _ = this.update(cx, |this, cx| {
                    this.trying.remove(&k);
                    match result {
                        Some(result) => {
                            this.sign_ins.insert(k, result);
                        }
                        None => {
                            this.sign_ins.remove(&k);
                            if let Some(d) = Discovery::try_global(cx) {
                                d.update(cx, |d, _| d.release_sign_in(&tried));
                            }
                        }
                    }
                    this.pump(cx);
                    cx.notify();
                });
            });
            self.trying.insert(key, task);
        }
    }

    /// Import: saves the ticked connections, copies their scripts and adds
    /// their statements; a connection already in Jnana gets only those.
    fn import(&mut self, cx: &mut Context<Self>) {
        let (Some(found), Some(root)) = (self.found.clone(), self.root.clone()) else { return };
        // Where Jnana looks shows this workspace as DBeaver's (QA: it said
        // Not installed after an import from a folder picked by hand).
        let workspace = (root.clone(), found.connections.len());
        self.page = Page::Importing;
        cx.notify();
        let bring = self.bring;
        let store = ProfileStore::global(cx);
        let mut record = ImportRecord::default();
        let mut tasks = Vec::new();
        let mut imported = Vec::new();
        // Scripts DBeaver linked to no connection (or to one it doesn't
        // list) go to the first connection imported, so none is lost.
        let known: HashSet<&str> = found.connections.iter().map(|c| c.dbeaver_id.as_str()).collect();
        let mut unlinked: Vec<jnana_db::import::dbeaver::Script> = if bring.scripts || bring.statements {
            found.scripts.iter().filter(|s| s.connection.as_deref().is_none_or(|c| !known.contains(c))).cloned().collect()
        } else {
            Vec::new()
        };
        // Only the ticked rows come (QA N3: the footer and step 3 say what
        // happened). A ticked row already saved adds its scripts to the
        // saved one; an unticked one brings nothing.
        for (ix, row) in self.plan.iter().enumerate().filter(|(ix, _)| self.ticked.contains(ix)) {
            let sign_in = self.sign_ins.get(&ix).cloned().unwrap_or(SignIn::Untried);
            let id = match row.existing {
                Some(id) => id,
                None => {
                    let mut p = crate::dbeaver::profile_of(&row.imported, row.key.clone(), &root);
                    p.environment = Some(row.environment);
                    if !bring.passwords {
                        p.password.clear();
                        p.password_source = PasswordSource::AskEachTime;
                    }
                    if !bring.session {
                        p.session_sql.clear();
                    }
                    if let Some(origin) = p.origin.as_mut() {
                        origin.scripts = row.scripts;
                        if !matches!(sign_in, SignIn::Untried | SignIn::Trying) {
                            origin.last_sign_in = Some((SignInKind::of(&sign_in), std::time::SystemTime::now()));
                        }
                    }
                    let id = p.id;
                    store.update(cx, |s, cx| s.save(p, cx));
                    record.profiles.push(id);
                    id
                }
            };
            record.connections.push(id);
            if let Some(d) = Discovery::try_global(cx) {
                d.update(cx, |d, cx| {
                    // A scan ending meanwhile leaves this one to the import,
                    // ticked scripts or not.
                    d.under_way(id);
                    if !matches!(sign_in, SignIn::Untried | SignIn::Trying) && row.existing.is_none() {
                        d.signed_in(id, sign_in.clone(), cx);
                    }
                });
            }
            let p = &row.imported.profile;
            let mut scripts = if bring.scripts || bring.statements { crate::dbeaver::scripts_of(&found, &row.imported.dbeaver_id) } else { Vec::new() };
            let extra = std::mem::take(&mut unlinked);
            let extra_count = extra.len();
            scripts.extend(extra);
            let task = crate::dbeaver::bring_with(id, p.engine, scripts, bring.scripts, bring.statements, cx);
            // Its own task, so that closing the window notes it all the same.
            let (said, brought) = futures::channel::oneshot::channel();
            cx.spawn(async move |_, cx| {
                let outcome = task.await;
                _ = cx.update(|cx| crate::dbeaver::note_outcome(id, &outcome, cx));
                _ = said.send(outcome);
            })
            .detach();
            tasks.push((imported.len(), brought));
            let saved_name = row.existing.and_then(|e| store.read(cx).profile(e).map(|s| s.display_name()));
            imported.push(Imported {
                id,
                saved_before: row.existing.is_some(),
                added_to: row.existing.map(|_| saved_name.unwrap_or_else(|| p.display_name())),
                name: p.display_name(),
                environment: Some(row.environment),
                asks: p.password.is_empty() || !bring.passwords,
                sign_in,
                scripts: 0,
                statements: 0,
                session_sql: if bring.session { p.session_sql.clone() } else { String::new() },
                tnsalias: row.imported.brings.iter().any(|b| *b == "TNS alias").then(|| p.database.clone()),
                often: Vec::new(),
                host: p.host.clone(),
                needs_you: row.imported.needs_you.first().cloned(),
                unlinked: extra_count,
                opens_in: p.opens_in().map(|s| if p.database.is_empty() { s.to_string() } else { format!("{} › {s}", p.database) }),
            });
        }
        let history = StatementLog::global(cx).read(cx).history();
        self._task = Some(cx.spawn(async move |this, cx| {
            for (ix, brought) in tasks {
                let brought = brought.await.unwrap_or_default();
                record.roots.extend(brought.root.clone());
                if let Some(row) = imported.get_mut(ix) {
                    record.files.extend(brought.files.iter().map(|file| (row.id, file.clone())));
                    row.scripts = brought.scripts;
                    row.statements = brought.statements;
                }
            }
            // Often used tables, now that the statements are in History.
            if let Some(history) = history {
                let ids: Vec<Uuid> = imported.iter().map(|r| r.id).collect();
                let often = cx
                    .background_spawn(async move {
                        ids.into_iter()
                            .map(|id| {
                                history
                                    .often_used_tables(id, 90, 3)
                                    .map(|t| t.into_iter().map(|t| t.table).collect::<Vec<_>>())
                                    .unwrap_or_default()
                            })
                            .collect::<Vec<_>>()
                    })
                    .await;
                for (row, often) in imported.iter_mut().zip(often) {
                    row.often = often;
                }
            }
            _ = this.update(cx, |this, cx| {
                // DBeaver is in now: its doors go away.
                if let Some(d) = Discovery::try_global(cx) {
                    d.update(cx, |d, cx| d.note_dbeaver_workspace(workspace.0, workspace.1, cx));
                }
                this.undo = Some(crate::dbeaver::remember(record, cx));
                // Phase 15e: the import ends with the automatic merge pass,
                // once its scripts and statements are in (two copies of one
                // database become one, with Undo in the toast). The done
                // page then names the connections that remain.
                let store = ProfileStore::global(cx);
                store.update(cx, |s, cx| s.run_pass(cx));
                let mut imported = imported;
                for row in &mut imported {
                    let resolved = store.read(cx).resolve(row.id);
                    // QA N3: a row the pass joined into another connection
                    // is said as scripts added to that one.
                    if resolved != row.id || row.added_to.is_some() {
                        let name = store.read(cx).profile(resolved).map(|p| p.display_name());
                        row.added_to = name.or(row.added_to.take());
                    }
                    row.id = resolved;
                }
                this.imported = imported;
                this.page = Page::Done;
                cx.notify();
            });
        }));
    }

    fn undo_import(&mut self, cx: &mut Context<Self>) {
        if let Some(ix) = self.undo.take() {
            self.undo_left = crate::dbeaver::undo(ix, cx);
            if let Some(d) = Discovery::try_global(cx) {
                d.update(cx, |d, cx| d.set_dbeaver_unread(true, cx));
            }
            self.undone = true;
            cx.notify();
        }
    }

    fn open(&self, id: Uuid, window: &mut Window, cx: &mut App) {
        window.close_dialog(cx);
        if let Some(ws) = self.workspace.as_ref().and_then(|w| w.upgrade()) {
            ws.update(cx, |ws, cx| ws.handle_intent(&Intent::OpenConnection(id), window, cx));
        }
    }

    fn subtitle(&self) -> &'static str {
        match self.page {
            Page::Looking | Page::Find => "Find DBeaver",
            Page::What => "Step 1 of 3 · What to bring",
            Page::Connections => "Step 2 of 3 · Connections",
            Page::Importing | Page::Done => "Step 3 of 3 · Done",
        }
    }
}

fn status(sign_in: &SignIn, asks: bool, needs_you: Option<&str>, host: &str, ssh: bool, theme: &Theme) -> (&'static str, String, Hsla) {
    if let Some(what) = needs_you {
        return ("!", format!("{what} · not tried"), theme.warning);
    }
    if asks {
        return ("–", "Not saved · asks first time".into(), theme.muted_foreground);
    }
    match sign_in {
        SignIn::Ok { .. } => ("✓", if ssh { "Saved · works, via SSH".into() } else { "Saved · works".into() }, theme.success),
        SignIn::Trying => ("○", "Trying…".into(), theme.muted_foreground),
        SignIn::Refused { .. } => ("✕", "Saved · refused".into(), theme.danger),
        SignIn::Unreachable { .. } => ("!", format!("Saved · {host} didn’t answer"), theme.warning),
        SignIn::NoPassword => ("–", "Not saved · asks first time".into(), theme.muted_foreground),
        SignIn::NeedsYou { what } => ("!", what.clone(), theme.warning),
        SignIn::Untried => ("–", "Saved · not tried".into(), theme.muted_foreground),
    }
}

/// Step 2's order: folders as DBeaver lists them (connections outside one
/// last), then by name ignoring case (QA 4, canvas order).
fn sort_rows<R: std::borrow::Borrow<PlanRow>>(plan: &mut [R]) {
    let folder = |r: &PlanRow| (r.imported.folder.is_none(), r.imported.folder.as_deref().map(str::to_lowercase));
    plan.sort_by(|a, b| {
        let (a, b) = (a.borrow(), b.borrow());
        folder(a).cmp(&folder(b)).then_with(|| a.imported.profile.display_name().to_lowercase().cmp(&b.imported.profile.display_name().to_lowercase()))
    });
}

/// The ochre line of a found connection already saved with other safety:
/// it names the saved one, unless that has the row's own name (QA 4), and
/// what differs, the saved one's value first (last QA: "which is
/// Production" said nothing when the row was Production too).
fn safety_line(saved: &jnana_db::ConnectionProfile, copy: &jnana_db::ConnectionProfile, environment: Environment) -> String {
    let name = saved.display_name();
    let row_name = copy.display_name();
    let copy = in_environment(copy, environment);
    let open = jnana_connections::merge::OpenState::default();
    let words: Vec<String> = jnana_connections::merge::differences(saved, &copy, &open)
        .iter()
        .map(|d| {
            let (there, here) = crate::merge::difference_values(d);
            format!("{there} there, {here} here")
        })
        .collect();
    let what = if words.is_empty() { String::new() } else { format!(" ({})", words.join("; ")) };
    if name == row_name {
        format!("Already in Jnana with other safety{what}. Its script goes to the saved one; compare the two after import.")
    } else {
        format!("Same database and user as {name}, with other safety{what}. Its script goes to {name}; compare the two after import.")
    }
}

/// `copy` as it lands in `environment`.
fn in_environment(copy: &jnana_db::ConnectionProfile, environment: Environment) -> jnana_db::ConnectionProfile {
    let mut copy = copy.clone();
    copy.environment = Some(environment);
    copy
}

fn table(id: &'static str, theme: &Theme) -> gpui_kit::Stateful<gpui_kit::Div> {
    v_flex().id(id).rounded(theme.radius_lg).border_1().border_color(theme.border)
}

fn head_row(theme: &Theme) -> gpui_kit::Div {
    h_flex().px_3().py_1p5().gap_3().bg(theme.muted).rounded_t(theme.radius_lg).text_xs().text_color(theme.muted_foreground)
}

fn body_row(theme: &Theme) -> gpui_kit::Div {
    h_flex().px_3().py_2().gap_3().border_t_1().border_color(theme.border).text_sm()
}

impl ImportDialog {
    fn render_find(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let rows = self.looked.iter().map(|l| {
            body_row(&theme)
                .child(div().w(rems(0.75)).text_color(theme.muted_foreground).child("–"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .child(l.place.path.display().to_string()),
                )
                .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(format!(
                    "{} · {}",
                    l.place.label,
                    if l.found { "unreadable" } else { "not there" }
                )))
        });
        let card = |id: &'static str, title: &'static str, text: &'static str, button: &'static str, files: bool| {
            v_flex()
                .id(id)
                .flex_1()
                .min_w_0()
                .gap_1()
                .p_3()
                .rounded(theme.radius_lg)
                .border_1()
                .border_color(theme.border)
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title))
                .child(div().text_xs().text_color(theme.muted_foreground).child(text))
                .child(
                    div().pt_1().child(
                        Button::new(SharedString::from(format!("{id}-button")))
                            .outline()
                            .small()
                            .label(button)
                            .on_click(cx.listener(move |this, _, window, cx| this.choose(files, window, cx))),
                    ),
                )
        };
        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Where’s DBeaver’s workspace?"))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Jnana didn’t find it in the usual places. Point to it and the import continues as usual."),
                    ),
            )
            .child(table("import-looked", &theme).child(head_row(&theme).child("Where Jnana looked")).children(rows))
            .child(
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(card(
                        "import-choose-folder",
                        "Choose its workspace folder",
                        "If DBeaver uses another folder (File › Switch Workspace shows it, or a -data path), choose it here.",
                        "Choose folder…",
                        false,
                    ))
                    .child(card(
                        "import-choose-file",
                        "Choose a file from another computer",
                        "A copied data-sources.json, or a project exported from DBeaver (File › Export › DBeaver › Project).",
                        "Choose file…",
                        true,
                    )),
            )
            .children(self.error.clone().map(|e| div().text_xs().text_color(theme.danger).child(e)))
            .child(
                div()
                    .text_xs()
                    .text_color(theme.muted_foreground)
                    .child("Copying the whole DBeaverData folder from another computer works too; its saved passwords may need that computer’s master password."),
            )
            .into_any_element()
    }

    fn render_what(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(found) = self.found.clone() else { return div().into_any_element() };
        let n = found.connections.len();
        let folders: HashSet<&str> = found.connections.iter().filter_map(|c| c.folder.as_deref()).collect();
        let with = found.with_password();
        let session = found.connections.iter().filter(|c| !c.profile.session_sql.trim().is_empty()).count();
        let statements: usize = self.plan.iter().map(|r| r.statements).sum();
        let b = self.bring;
        let row = |id: &'static str,
                   checked: bool,
                   disabled: bool,
                   title: &'static str,
                   count: String,
                   right: &'static str,
                   set: fn(&mut Bring, bool)| {
            body_row(&theme)
                .items_start()
                .child(
                    Checkbox::new(id)
                        .checked(checked)
                        .disabled(disabled)
                        .accessibility_label(title)
                        .on_click(cx.listener(move |this, on: &bool, _, cx| {
                            set(&mut this.bring, *on);
                            cx.notify();
                        })),
                )
                .child(
                    v_flex()
                        .w(rems(20.))
                        .flex_none()
                        .child(div().font_weight(FontWeight::MEDIUM).child(title))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(count)),
                )
                .child(div().flex_1().min_w_0().text_xs().text_color(theme.muted_foreground).child(right))
        };
        let folders = match folders.len() {
            0 => String::new(),
            1 => ", in 1 folder".into(),
            k => format!(", in {k} folders"),
        };
        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Bring your DBeaver work over"))
                    .child({
                        // A long path loses its middle; hover shows it whole (QA #7).
                        let full: SharedString = self.root.as_ref().map(|r| jnana_scripts::display_path(r)).unwrap_or_default().into();
                        let short = jnana_connections::places::middle_ellipsis(&full, 60);
                        div()
                            .id("import-root")
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(window, cx))
                            .child(format!("Found in {short}. Jnana only reads it; DBeaver keeps working as before."))
                    }),
            )
            .child(
                table("import-what", &theme)
                    .child(
                        head_row(&theme)
                            .child(div().w(rems(1.)))
                            .child(div().w(rems(20.)).flex_none().child("In DBeaver"))
                            .child(div().flex_1().child("In Jnana")),
                    )
                    .child(row(
                        "import-what-connections",
                        true,
                        true,
                        "Connections",
                        format!("{n}{folders}"),
                        "Connections with their environments (dev, test, prod), SSH tunnels, TLS, read only and confirm settings.",
                        |_, _| {},
                    ))
                    .child(row(
                        "import-what-passwords",
                        b.passwords,
                        false,
                        "Saved passwords",
                        format!("{with} of {}", plural(n, "connection")),
                        "Your keychain. Jnana tries those of databases on this computer first, read only; others wait until you connect. Off: Jnana asks the first time you connect.",
                        |b, on| b.passwords = on,
                    ))
                    .child(row(
                        "import-what-session",
                        b.session,
                        false,
                        "Session setup",
                        format!("{} run SQL when they open", plural(session, "connection")),
                        "Session setup SQL, and where each connection’s first tab opens (its default database and schema).",
                        |b, on| b.session = on,
                    ))
                    .child(row(
                        "import-what-scripts",
                        b.scripts,
                        false,
                        "SQL scripts",
                        format!("{} .sql files in Scripts", found.scripts.len()),
                        "Each connection’s Jnana folder, in DBeaver’s own subfolders; scripts linked to no connection go to the first one imported. Their statements join history search and suggestions.",
                        |b, on| b.scripts = on,
                    ))
                    .child(row(
                        "import-what-statements",
                        b.statements,
                        false,
                        "Statements from its scripts",
                        plural(statements, "statement"),
                        "DBeaver keeps its run history in its own database, which Jnana can’t read. The statements in its scripts go to History instead, marked From DBeaver.",
                        |b, on| b.statements = on,
                    )),
            )
            .children(found.notes.first().cloned().map(|n| div().text_xs().text_color(theme.warning).child(n)))
            .into_any_element()
    }

    fn render_connections(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(found) = self.found.clone() else { return div().into_any_element() };
        let mut rows: Vec<AnyElement> = Vec::new();
        let mut folder: Option<Option<String>> = None;
        // Sorted when read (folders first, by name ignoring case): a row's
        // position is its key for its tick, sign-in and ids.
        for (ix, row) in self.plan.iter().enumerate() {
            if folder.as_ref() != Some(&row.imported.folder) {
                folder = Some(row.imported.folder.clone());
                if let Some(name) = &row.imported.folder {
                    rows.push(
                        div()
                            .px_3()
                            .py_1()
                            .border_t_1()
                            .border_color(theme.border)
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(name.clone())
                            .into_any_element(),
                    );
                }
            }
            let p = &row.imported.profile;
            let ticked = self.ticked.contains(&ix);
            let existing = row.existing.is_some();
            let sign_in = self.sign_ins.get(&ix).cloned().unwrap_or(SignIn::Untried);
            let asks = !self.bring.passwords || p.password.is_empty();
            let (mark, words, color) =
                status(&sign_in, asks, row.imported.needs_you.first().map(String::as_str), &p.host, p.ssh.is_some(), &theme);
            let mut comes: Vec<String> = row.imported.brings.iter().map(|b| b.to_string()).collect();
            if row.scripts > 0 {
                comes.push(plural(row.scripts, "script"));
                comes.push(plural(row.statements, "statement"));
            }
            if comes.is_empty() {
                comes.push("Connection only: no scripts linked to it".into());
            }
            // Phase 15e: a saved one names its twin; one whose safety
            // differs says so in ochre (the scripts still go to it).
            let saved = row.existing.and_then(|id| ProfileStore::global(cx).read(cx).profile(id).cloned());
            let warn = saved.as_ref().is_some_and(|s| saved_safety_differs(s, row));
            // What it comes with, in parts: one sentence when it says more.
            let comes: Vec<String> = if let Some(s) = &saved {
                let name = s.display_name();
                if warn {
                    vec![safety_line(s, p, row.environment)]
                } else {
                    vec![format!("Already in Jnana as {name}: {}", adds_words(ticked, self.bring.scripts, row.scripts))]
                }
            } else if existing {
                vec![format!("Already in Jnana: {}", adds_words(ticked, self.bring.scripts, row.scripts))]
            } else if !row.imported.needs_you.is_empty() && p.password.is_empty() {
                vec!["You’ll set a password".to_string()]
            } else {
                comes
            };
            let quiet = existing && !ticked;
            rows.push(
                body_row(&theme)
                    // QA 1: ids by position: two DBeaver connections can
                    // share a key, and a duplicate id aborts the
                    // accessibility tree.
                    .id(("import-row", ix))
                    .when(quiet, |r| r.text_color(theme.muted_foreground))
                    .child(
                        Checkbox::new(("import-tick", ix))
                            .checked(ticked)
                            .accessibility_label(p.display_name())
                            .on_click(cx.listener(move |this, on: &bool, _, cx| {
                                if *on {
                                    this.ticked.insert(ix);
                                } else {
                                    this.ticked.remove(&ix);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex()
                            .w(rems(10.5))
                            .flex_none()
                            .min_w_0()
                            .gap_1()
                            .child(div().truncate().child(p.display_name()))
                            .child(div().flex_none().text_xs().text_color(theme.muted_foreground).child(jnana_ui::engine_mark_label(p.mark()))),
                    )
                    .child(
                        // Last QA D3: the full host:port, as the canvas
                        // shows it; a long one wraps instead of being cut.
                        div()
                            .id(("import-host", ix))
                            .w(rems(12.5))
                            .flex_none()
                            .min_w_0()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .child(format!("{}:{}", p.host, p.port)),
                    )
                    .child(
                        div()
                            .w(rems(5.5))
                            .flex_none()
                            .text_color(if quiet { theme.muted_foreground } else { jnana_ui::environment_color(row.environment, &theme) })
                            .child(row.environment.label()),
                    )
                    .child(
                        h_flex()
                            .w(rems(10.5))
                            .flex_none()
                            .min_w_0()
                            .gap_1p5()
                            .text_xs()
                            .text_color(color)
                            .child(mark)
                            .child(div().truncate().child(words)),
                    )
                    .child(
                        // QA 4: wraps rather than cutting "adds 2 scripts".
                        div()
                            .id(("import-comes", ix))
                            .flex_1()
                            .min_w_0()
                            .text_xs()
                            .text_color(if warn { theme.warning } else { theme.muted_foreground })
                            // In ochre when the safety differs (one sentence);
                            // otherwise quiet parts.
                            .map(|d| if warn { d.child(comes.join(" · ")) } else { d.child(MetaLine::new(format!("import-comes-line-{ix}")).items(comes)) }),
                    )
                    .into_any_element(),
            );
        }
        for (ix, u) in found.unsupported.iter().enumerate() {
            rows.push(
                body_row(&theme)
                    .text_color(theme.muted_foreground)
                    .child(Checkbox::new(("import-unsupported", ix)).disabled(true))
                    .child(
                        h_flex()
                            .w(rems(10.5))
                            .flex_none()
                            .gap_1()
                            .child(div().truncate().child(u.name.clone()))
                            .child(div().text_xs().child(u.kind.clone())),
                    )
                    .child(
                        div()
                            .w(rems(12.5))
                            .flex_none()
                            .truncate()
                            .text_xs()
                            .font_family(theme.mono_font_family.clone())
                            .child(u.location.clone()),
                    )
                    .child(div().w(rems(5.5)).flex_none().child("—"))
                    .child(div().w(rems(10.5)).flex_none())
                    .child(div().flex_1().min_w_0().truncate().text_xs().child(format!("Jnana doesn’t do {}", u.kind)))
                    .into_any_element(),
            );
        }
        let n = self.plan.len() + found.unsupported.len();
        let saved = self.plan.iter().filter(|r| r.existing.is_some()).count();
        let found_all = jnana_db::fmt::counted(n as u64, "connection");
        let heading = if saved > 0 { format!("{found_all} · {saved} already saved") } else { found_all };
        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child(div().id("import-heading").font_weight(FontWeight::SEMIBOLD).child(heading))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("Folders become groups; a group you already have is reused. Its dev, test and prod become Development, Staging and Production."),
                    ),
            )
            .child(
                table("import-connections", &theme)
                    .child(
                        head_row(&theme)
                            .child(div().w(rems(1.)))
                            .child(div().w(rems(10.5)).flex_none().child("Name"))
                            .child(div().w(rems(12.5)).flex_none().child("Host"))
                            .child(div().w(rems(5.5)).flex_none().child("Environment"))
                            .child(div().w(rems(10.5)).flex_none().child("Sign-in, tried just now"))
                            .child(div().flex_1().child("Comes with")),
                    )
                    .children(rows),
            )
            .child(div().text_xs().text_color(theme.muted_foreground).child(
                "Jnana tried saved passwords of databases on this computer, read only, and closed each session at once; nothing ran. The others wait until you connect.",
            ))
            .into_any_element()
    }

    fn render_done(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        if self.page == Page::Importing {
            return div().text_sm().text_color(theme.muted_foreground).child("Importing…").into_any_element();
        }
        // QA N3: what was imported, and the saved ones that got scripts.
        let rows = done_rows(&self.imported).enumerate().map(|(ix, r)| {
            let id = r.id;
            let (mark, words, color, fix): (&str, &str, Hsla, Option<String>) = match &r.sign_in {
                SignIn::Ok { .. } => ("✓", "Signs in", theme.success, None),
                SignIn::Refused { .. } => (
                    "✕",
                    "Refused",
                    theme.danger,
                    Some("Password refused: the one DBeaver saved no longer works. Enter the new one when you open it.".into()),
                ),
                SignIn::Unreachable { .. } => (
                    "!",
                    "Not tried",
                    theme.warning,
                    Some(format!("Not tried: {} didn’t answer. Its saved password is kept; open it when you’re on that network.", r.host)),
                ),
                // It says what is wrong itself: a password is not always the cure.
                SignIn::NeedsYou { what } => ("!", "Needs you", theme.warning, Some(format!("Needs you: {what}. Edit connection has its details."))),
                _ if r.needs_you.is_some() => (
                    "!",
                    "Needs you",
                    theme.warning,
                    Some(format!("Needs you: {}. Set a password in Edit connection.", r.needs_you.clone().unwrap_or_default())),
                ),
                _ if r.asks => ("–", "Asks first time", theme.muted_foreground, None),
                _ => ("–", "Not tried", theme.muted_foreground, None),
            };
            let mut line = Vec::new();
            if r.scripts > 0 || r.statements > 0 {
                line.push(plural(r.scripts, "script"));
                line.push(format!("{} in History", plural(r.statements, "statement")));
                if r.unlinked > 0 {
                    line.push(format!("{} DBeaver linked to no connection", if r.unlinked == 1 { "1 script".to_string() } else { format!("{} scripts", r.unlinked) }));
                }
            } else {
                line.push("Connection only: DBeaver linked no scripts to it".to_string());
            }
            if let Some(opens) = &r.opens_in {
                line.push(format!("opens in {opens}"));
            }
            if !r.session_sql.trim().is_empty() {
                line.push(format!("session setup: {}", r.session_sql.lines().next().unwrap_or_default()));
            }
            if let Some(alias) = &r.tnsalias {
                line.push(format!("TNS alias {alias}"));
            }
            body_row(&theme)
                // Last QA D1: ids by position. Two rows can name one saved
                // connection (Ledger and ledger-dev both go to the saved
                // Ledger, or the merge pass joins them), and a duplicate id
                // aborts the accessibility tree.
                .id(("import-done-row", ix))
                .test_support()
                .items_start()
                .child(match &r.added_to {
                    // Not a connection imported: its scripts went to a
                    // saved one.
                    Some(to) => v_flex()
                        .w(rems(10.))
                        .flex_none()
                        .child(div().truncate().child(r.name.clone()))
                        .child(div().text_xs().text_color(theme.muted_foreground).child(added_words(r, to))),
                    None => v_flex()
                        .w(rems(10.))
                        .flex_none()
                        .child(div().truncate().child(r.name.clone()))
                        .children(r.environment.map(|e| div().text_xs().text_color(jnana_ui::environment_color(e, &theme)).child(e.label())))
                        .child(h_flex().gap_1().text_xs().text_color(color).child(mark).child(words)),
                })
                .child(
                    v_flex()
                        .flex_1()
                        .min_w_0()
                        .gap_0p5()
                        .text_xs()
                        .child(MetaLine::new(format!("import-done-line-{ix}")).items(line))
                        .when(!r.often.is_empty(), |c| {
                            c.child(
                                h_flex()
                                    .gap_1()
                                    .text_color(theme.muted_foreground)
                                    .child("Often used:")
                                    .child(div().font_family(theme.mono_font_family.clone()).text_color(theme.foreground).child(r.often.join(", "))),
                            )
                        })
                        .children(fix.filter(|_| r.added_to.is_none()).map(|f| div().text_color(theme.warning).child(f))),
                )
                .child(
                    Button::new(("import-open", ix))
                        .ghost()
                        .small()
                        .label("Open")
                        .disabled(self.undone)
                        .on_click(cx.listener(move |this, _, window, cx| this.open(id, window, cx))),
                )
        });
        v_flex()
            .gap_3()
            .child(
                v_flex()
                    .gap_0p5()
                    .child({
                        let heading = if self.undone { "Import undone".to_string() } else { done_heading(&self.imported) };
                        div().id("import-done-heading").test_support().aria_label(SharedString::from(heading.clone())).font_weight(FontWeight::SEMIBOLD).child(heading)
                    })
                    .children(
                        match (self.undone, self.undo_left.len()) {
                            (false, _) => Some("Each starts with your DBeaver work: its scripts, their statements in History, and the tables you use most."),
                            (true, 0) => Some("The connections, their copied scripts and their statements are gone again."),
                            // Each that stayed has its own line below.
                            (true, stayed) if stayed < self.imported.len() => Some("The other connections, their copied scripts and their statements are gone again."),
                            (true, _) => None,
                        }
                        .map(|words| div().text_sm().text_color(theme.muted_foreground).child(words)),
                    )
                    .children(
                        self.undo_left
                            .iter()
                            .enumerate()
                            .map(|(i, line)| div().id(ElementId::Name(format!("import-undo-left-{i}").into())).text_sm().text_color(theme.warning).child(line.clone())),
                    ),
            )
            // Not "import-done": that is the Done button's id (QA 1).
            .child(table("import-done-list", &theme).children(rows))
            .into_any_element()
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let note: AnyElement;
        let mut buttons: Vec<AnyElement> = Vec::new();
        let cancel = || Button::new("import-cancel").outline().label("Cancel").on_click(|_, window, cx| window.close_dialog(cx));
        match self.page {
            Page::Looking | Page::Find => {
                note = div().child("Jnana only reads these files; DBeaver isn’t changed.").into_any_element();
                buttons.push(cancel().into_any_element());
            }
            Page::What => {
                note = div().child("Everything stays on this computer.").into_any_element();
                buttons.push(cancel().into_any_element());
                buttons.push(
                    Button::new("import-next")
                        .primary()
                        .label("Next: choose connections")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::Connections;
                            this.start_sign_ins(cx);
                            cx.notify();
                        }))
                        .into_any_element(),
                );
            }
            Page::Connections => {
                let selected = self.ticked.len();
                let ticked_rows = || self.plan.iter().enumerate().filter(|(ix, _)| self.ticked.contains(ix));
                let of = |pred: fn(&SignIn) -> bool| ticked_rows().filter(|(ix, _)| self.sign_ins.get(ix).is_some_and(pred)).count();
                let ok = of(|s| matches!(s, SignIn::Ok { .. }));
                let refused = of(|s| matches!(s, SignIn::Refused { .. }));
                // QA N3: a password counts only for a connection saved
                // new; a saved one keeps its own.
                let not_saved = ticked_rows()
                    .filter(|(_, r)| r.existing.is_none() && (r.imported.profile.password.is_empty() || !self.bring.passwords))
                    .count();
                let need = ticked_rows().filter(|(_, r)| !r.imported.needs_you.is_empty()).count();
                // QA N3: only ticked saved ones add their scripts; the count
                // follows the ticks.
                let saved = self.plan.iter().filter(|r| r.existing.is_some()).count();
                let adding = ticked_rows().filter(|(_, r)| r.existing.is_some()).count();
                note = h_flex()
                    .id("import-counts")
                    .test_support()
                    .aria_label(SharedString::from(counts_words(selected, saved, adding, not_saved, need)))
                    .flex_wrap()
                    .gap_x_1()
                    .child(format!("{selected} selected ·"))
                    .when(saved > 0, |n| n.child(format!("{} ·", saved_words(saved, adding))))
                    .child(div().text_color(theme.success).child(format!("{ok} signs in")))
                    .child("·")
                    .child(div().text_color(theme.danger).child(format!("{refused} refused")))
                    .child(format!("· {}", passwords_words(not_saved)))
                    .child(format!("· {need} need you"))
                    .into_any_element();
                buttons.push(
                    Button::new("import-back")
                        .ghost()
                        .label("Back")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.page = Page::What;
                            cx.notify();
                        }))
                        .into_any_element(),
                );
                buttons.push(cancel().into_any_element());
                let label = match selected {
                    1 => "Import 1 connection".to_string(),
                    n => format!("Import {n} connections"),
                };
                buttons.push(
                    Button::new("import-go")
                        .primary()
                        .label(label)
                        .disabled(selected == 0)
                        .on_click(cx.listener(|this, _, _, cx| this.import(cx)))
                        .into_any_element(),
                );
            }
            Page::Importing | Page::Done => {
                note = if self.undone && !self.undo_left.is_empty() {
                    div().child("Undone, except the connections listed above.").into_any_element()
                } else if self.undone {
                    div().child("Undone: the connections, copied scripts and their statements are gone.").into_any_element()
                } else {
                    h_flex()
                        .gap_1()
                        .child(div().text_color(theme.success).child("✓ Done"))
                        .child("· Undo import removes all of it until you quit Jnana.")
                        .into_any_element()
                };
                buttons.push(
                    Button::new("import-undo")
                        .ghost()
                        .label("Undo import")
                        .disabled(self.undo.is_none() || self.page == Page::Importing)
                        .on_click(cx.listener(|this, _, _, cx| this.undo_import(cx)))
                        .into_any_element(),
                );
                buttons.push(
                    Button::new("import-done")
                        .primary()
                        .label("Done")
                        .on_click(|_, window, cx| window.close_dialog(cx))
                        .into_any_element(),
                );
            }
        }
        h_flex()
            .w_full()
            .gap_2()
            .child(div().flex_1().min_w_0().text_xs().text_color(theme.muted_foreground).child(note))
            // QA recheck 3: the counts wrap; they never run under Back.
            .child(h_flex().flex_none().gap_2().children(buttons))
            .into_any_element()
    }
}

impl Render for ImportDialog {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.page {
            Page::Looking => LoadingRow::new("Looking for DBeaver…").id("import-looking").into_any_element(),
            Page::Find => self.render_find(cx),
            Page::What => self.render_what(cx),
            Page::Connections => self.render_connections(cx),
            Page::Importing | Page::Done => self.render_done(cx),
        };
        div().id("import-dbeaver").test_support().max_h(rems(26.)).overflow_y_scroll().child(body)
    }
}

/// Opens Import from DBeaver… over the window.
pub fn open(window: &mut Window, cx: &mut App) {
    let workspace = cx.try_global::<Workspaces>().and_then(|w| w.0.get(&window.window_handle()).cloned());
    let view: Entity<ImportDialog> = cx.new(|cx| ImportDialog::new(workspace, cx));
    show(view, window, cx);
}

/// For the headless tests (last QA D1, D2): Import's step 2 with `plan`
/// as read (it is sorted as shown), over the window; nothing is looked
/// for on this computer.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn open_plan_for_test(plan: Vec<PlanRow>, window: &mut Window, cx: &mut App) -> Entity<ImportDialog> {
    let view = cx.new(|cx| {
        ImportDialog::hold_scans(cx);
        let mut d = ImportDialog::bare(None);
        let mut plan = plan;
        sort_rows(&mut plan);
        d.ticked = first_ticks(&plan);
        d.found = Some(Arc::new(Found::default()));
        d.root = Some(PathBuf::new());
        d.plan = plan;
        d.page = Page::Connections;
        d
    });
    show(view.clone(), window, cx);
    view
}

/// For the headless tests (last QA D1): step 3 as Import would leave it,
/// without saving anything: each ticked row as a new connection, each
/// saved one under its saved id.
#[doc(hidden)]
#[cfg(any(test, feature = "test-support"))]
pub fn show_done_for_test(view: &Entity<ImportDialog>, cx: &mut App) {
    view.update(cx, |d, cx| {
        let imported = d
            .plan
            .iter()
            .enumerate()
            .filter(|(ix, _)| d.ticked.contains(ix))
            .map(|(_, r)| Imported {
                id: r.existing.unwrap_or_else(Uuid::new_v4),
                saved_before: r.existing.is_some(),
                added_to: r.existing.map(|e| {
                    ProfileStore::global(cx).read(cx).profile(e).map(|p| p.display_name()).unwrap_or_else(|| "the saved one".into())
                }),
                name: r.imported.profile.display_name(),
                environment: Some(r.environment),
                sign_in: SignIn::Untried,
                asks: false,
                scripts: r.scripts,
                statements: r.statements,
                session_sql: String::new(),
                tnsalias: None,
                often: Vec::new(),
                host: r.imported.profile.host.clone(),
                needs_you: None,
                unlinked: 0,
                opens_in: None,
            })
            .collect();
        d.imported = imported;
        d.page = Page::Done;
        cx.notify();
    });
}

fn show(view: Entity<ImportDialog>, window: &mut Window, cx: &mut App) {
    let width = rems(58.).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, cx| {
        let theme = cx.theme().clone();
        let subtitle = view.read(cx).subtitle();
        let footer = view.update(cx, |v, cx| v.render_footer(cx));
        dialog
            .w(width)
            .title(
                h_flex()
                    .gap_3()
                    .child("Import from DBeaver")
                    .child(div().text_sm().text_color(theme.muted_foreground).child(subtitle)),
            )
            .child(view.clone())
            .footer(jnana_ui::system::Answers::new(footer))
    });
}

/// The first ticks, one rule (the user, after QA N3): every row ticked,
/// new and saved; a saved one brings its scripts only while ticked.
fn first_ticks(plan: &[PlanRow]) -> HashSet<usize> {
    (0..plan.len()).collect()
}

/// What a saved row's scripts add to it: nothing unless it is ticked and
/// scripts are to be copied.
fn adds_words(ticked: bool, scripts: bool, n: usize) -> String {
    if ticked && scripts { format!("adds {}", plural(n, "script")) } else { "adds no scripts".to_string() }
}

/// Step 2's words for the saved rows: how many, and how many add their
/// scripts (the ticked ones).
fn saved_words(saved: usize, adding: usize) -> String {
    match adding {
        0 => format!("{saved} already saved, nothing added to them"),
        n if n == saved => format!("{saved} already saved, their scripts come along"),
        n => format!("{saved} already saved, {n} add their scripts"),
    }
}

/// "1 password not saved", "3 passwords not saved".
fn passwords_words(n: usize) -> String {
    format!("{} not saved", plural(n, "password"))
}

/// Step 2's footer counts as one line (its accessible label).
fn counts_words(selected: usize, saved: usize, adding: usize, not_saved: usize, need: usize) -> String {
    let saved = if saved > 0 { format!(" · {}", saved_words(saved, adding)) } else { String::new() };
    format!("{selected} selected{saved} · {} · {need} need you", passwords_words(not_saved))
}

/// Step 3's rows (QA N3): the connections imported, and the saved ones
/// that got scripts (one the merge pass joined is said as such, always).
fn done_rows(imported: &[Imported]) -> impl Iterator<Item = &Imported> {
    imported.iter().filter(|r| !r.saved_before || r.scripts > 0 || r.statements > 0 || r.unlinked > 0)
}

/// A row whose scripts went to `to`: "Scripts added to Ledger", or, for
/// one the merge pass joined, "Joined Ledger: scripts added".
fn added_words(r: &Imported, to: &str) -> String {
    let brought = r.scripts > 0 || r.statements > 0 || r.unlinked > 0;
    match (r.saved_before, brought) {
        (true, _) => format!("Scripts added to {to}"),
        (false, true) => format!("Joined {to}: scripts added"),
        (false, false) => format!("Joined {to}"),
    }
}

/// Step 3's heading: the connections imported, then the saved ones that
/// got scripts (QA N3: what happened, not what was ticked).
fn done_heading(imported: &[Imported]) -> String {
    let rows: Vec<&Imported> = done_rows(imported).collect();
    let new = rows.iter().filter(|r| r.added_to.is_none()).count();
    let along: HashSet<&str> = rows.iter().filter_map(|r| r.added_to.as_deref()).collect();
    let head = if new == 1 { "Imported 1 connection".to_string() } else { format!("Imported {new} connections") };
    match along.len() {
        0 => head,
        1 => format!("{head} · scripts added to 1 already saved"),
        n => format!("{head} · scripts added to {n} already saved"),
    }
}

/// "1 script", "3 scripts".
fn plural(n: usize, word: &str) -> String {
    if n == 1 { format!("1 {word}") } else { format!("{n} {word}s") }
}

/// Phase 15e: whether the DBeaver copy `row` differs in safety from the
/// saved connection it matches (the ochre line): Production on one side,
/// read only, Confirm commits, TLS (decision 2's list; agent access is
/// Jnana's own, so the DBeaver copy has none to differ in).
fn saved_safety_differs(saved: &jnana_db::ConnectionProfile, row: &PlanRow) -> bool {
    copy_differs(saved, &row.imported.profile, row.environment)
}

/// `copy` landing in `environment` differs in safety from `saved`.
fn copy_differs(saved: &jnana_db::ConnectionProfile, copy: &jnana_db::ConnectionProfile, environment: Environment) -> bool {
    let copy = in_environment(copy, environment);
    let open = jnana_connections::merge::OpenState::default();
    !jnana_connections::merge::differences(saved, &copy, &open).is_empty()
}

#[cfg(test)]
mod twin_tests {
    use super::*;

    #[test]
    fn a_production_twin_differs_and_a_plain_one_doesnt() {
        let mut saved = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        saved.host = "db.example.internal".into();
        saved.database = "ledger".into();
        saved.user = "app_ledger".into();
        saved.environment = Some(Environment::Development);
        let copy = saved.clone();
        assert!(!copy_differs(&saved, &copy, Environment::Development));
        saved.environment = Some(Environment::Production);
        assert!(copy_differs(&saved, &copy, Environment::Development));
        assert!(!copy_differs(&saved, &copy, Environment::Production));
    }

    /// QA 4: rows by name ignoring case within a folder; loose ones last.
    #[test]
    fn rows_sort_by_name_ignoring_case() {
        let row = |name: &str, folder: Option<&str>| {
            let mut profile = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
            profile.name = name.into();
            PlanRow {
                imported: dbeaver::Imported {
                    project: "General".into(),
                    dbeaver_id: name.into(),
                    folder: folder.map(str::to_string),
                    description: String::new(),
                    profile,
                    open_in: None,
                    brings: Vec::new(),
                    needs_you: Vec::new(),
                },
                key: name.into(),
                existing: None,
                scripts: 0,
                statements: 0,
                environment: Environment::Development,
            }
        };
        let rows = [row("shop", None), row("Ledger", Some("Prod")), row("analytics", Some("Prod")), row("Billing", None)];
        let mut plan: Vec<&PlanRow> = rows.iter().collect();
        sort_rows(&mut plan);
        let names: Vec<&str> = plan.iter().map(|r| r.imported.profile.name.as_str()).collect();
        assert_eq!(names, ["analytics", "Ledger", "Billing", "shop"]);
    }

    /// QA 4: the ochre line names the saved twin, never the row itself.
    #[test]
    fn the_safety_line_doesnt_name_the_row_itself() {
        let mut saved = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        saved.name = "Ledger".into();
        saved.environment = Some(Environment::Production);
        let mut copy = saved.clone();
        copy.environment = None;
        let own = safety_line(&saved, &copy, Environment::Development);
        assert!(!own.contains("as Ledger") && own.starts_with("Already in Jnana with other safety (Production there, Development here)."), "{own}");
        copy.name = "ledger-prod".into();
        let other = safety_line(&saved, &copy, Environment::Development);
        assert!(other.starts_with("Same database and user as Ledger, with other safety (Production there, Development here)."), "{other}");
    }

    /// QA N3: the saved count follows the ticks, and the password count
    /// says what it counts.
    #[test]
    fn the_footer_counts_follow_the_ticks() {
        assert_eq!(saved_words(2, 2), "2 already saved, their scripts come along");
        assert_eq!(saved_words(2, 1), "2 already saved, 1 add their scripts");
        assert_eq!(saved_words(2, 0), "2 already saved, nothing added to them");
        assert_eq!(passwords_words(1), "1 password not saved");
        assert_eq!(passwords_words(3), "3 passwords not saved");
        assert_eq!(counts_words(3, 2, 1, 2, 0), "3 selected · 2 already saved, 1 add their scripts · 2 passwords not saved · 0 need you");
        assert_eq!(counts_words(2, 0, 0, 0, 1), "2 selected · 0 passwords not saved · 1 need you");
    }

    /// QA N3: step 3 lists what was imported, and the saved ones that got
    /// scripts; a row the merge pass joined says so; one rule for the
    /// first ticks.
    #[test]
    fn step_3_says_what_happened() {
        let row = |name: &str, saved_before: bool, added_to: Option<&str>, scripts: usize| Imported {
            id: Uuid::new_v4(),
            saved_before,
            added_to: added_to.map(str::to_string),
            name: name.into(),
            environment: None,
            sign_in: SignIn::Untried,
            asks: false,
            scripts,
            statements: 0,
            session_sql: String::new(),
            tnsalias: None,
            often: Vec::new(),
            host: String::new(),
            needs_you: None,
            unlinked: 0,
            opens_in: None,
        };
        let rows = [
            row("Shop", false, None, 1),
            row("Warehouse", false, None, 0),
            row("ledger-dev", false, Some("Ledger"), 1),
            row("Ledger", true, Some("Ledger"), 2),
            row("Billing", true, Some("Billing"), 0),
        ];
        let names: Vec<&str> = done_rows(&rows).map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["Shop", "Warehouse", "ledger-dev", "Ledger"], "a saved one that got nothing isn't listed");
        assert_eq!(done_heading(&rows), "Imported 2 connections · scripts added to 1 already saved");
        assert_eq!(added_words(&rows[2], "Ledger"), "Joined Ledger: scripts added");
        assert_eq!(added_words(&rows[3], "Ledger"), "Scripts added to Ledger");
        let mut joined = row("ledger-dev", false, Some("Ledger"), 0);
        joined.statements = 0;
        assert_eq!(added_words(&joined, "Ledger"), "Joined Ledger");

        let plan_row = |existing: Option<Uuid>| {
            let mut r = rows_plan_row();
            r.existing = existing;
            r
        };
        let plan = [plan_row(None), plan_row(Some(Uuid::new_v4())), plan_row(None)];
        assert_eq!(first_ticks(&plan), HashSet::from([0, 1, 2]), "every row, the saved one too");
    }

    fn rows_plan_row() -> PlanRow {
        PlanRow {
            imported: dbeaver::Imported {
                project: "General".into(),
                dbeaver_id: "x".into(),
                folder: None,
                description: String::new(),
                profile: jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres),
                open_in: None,
                brings: Vec::new(),
                needs_you: Vec::new(),
            },
            key: "x".into(),
            existing: None,
            scripts: 0,
            statements: 0,
            environment: Environment::Development,
        }
    }

    /// Last QA: both Production, read only on one side: the line names the
    /// difference, not the environment they share.
    #[test]
    fn the_safety_line_names_what_differs() {
        let mut saved = jnana_db::ConnectionProfile::new(jnana_db::Engine::Postgres);
        saved.name = "Ledger".into();
        saved.environment = Some(Environment::Production);
        saved.read_only = true;
        let mut copy = saved.clone();
        copy.read_only = false;
        let line = safety_line(&saved, &copy, Environment::Production);
        assert!(line.contains("(Read only there, Read and write here)") && !line.contains("Production"), "{line}");
    }
}
