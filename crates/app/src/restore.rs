//! Which connections and tabs were open, kept across restarts so the window
//! comes back as it was left (board "Restore" of the phase 3 canvas).
//!
//! Only connections that were open come back, and lazily: none connects by
//! itself at launch, the one in front connects when used, and a Production
//! connection always waits for a click. Script tabs come back with their
//! files, table tabs with their table; a tab that was never saved has no
//! file and is not kept (in the default mode every edited tab has one).
//!
//! Kept in `session.txt` beside the preferences, one record per line:
//!
//! ```text
//! front <connection id>
//! connection <id>
//! remembered <id> <closed|quit>
//! front_tab <connection id> <index into its tabs>
//! file <connection id> <path>
//! draft <connection id> <path>
//! table <connection id> <schema>\t<name>
//! terminal <connection id> <terminal id>[\t<open writes|->\t<agent name, escaped|->\t<agent session|->]
//! panels <connection id> <database|scripts|agent> <sidebar 0|1> <details 0|1>
//! ```
//!
//! A `panels` line says how the side panels stood for that connection, open
//! or remembered; a file without one loads as before.
//!
//! A `history <connection id> …` line, written for a Result history tab
//! before phase 23 removed it, is read and dropped.
//!
//! Phase 14l: a connection's tabs belong to the connection. `connection`
//! lists the ones open now; `remembered` the ones closed (or open when
//! Jnana quit), whose tabs come back when they are opened again. A file
//! from before 14l has neither `remembered` nor `front_tab` lines and
//! terminals without the trailing columns, and loads as it did.

use std::path::{Path, PathBuf};

use gpui_kit::App;
use jnana_query::TableState;
use jnana_terminal::LastAgent;
use jnana_ui::AppPrefs;
use uuid::Uuid;

use crate::workspace::SidebarView;

pub const SESSION_FILE: &str = "session.txt";

/// The side panels of a connection as they stood: the sidebar's view,
/// whether it showed, and whether Table details did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SavedPanels {
    pub view: SidebarView,
    pub sidebar: bool,
    pub details: bool,
    /// The Agent page was the user's choice, not one that followed an agent.
    pub chosen: bool,
}

/// The `panels` line's word for the Agent page the user chose.
const AGENT_CHOSEN: &str = "agent-chosen";

/// The `panels` line's word for each view.
const VIEWS: [(&str, SidebarView); 3] = [
    ("database", SidebarView::Database),
    ("scripts", SidebarView::Scripts),
    ("agent", SidebarView::Agent),
];

impl SavedPanels {
    fn to_words(self) -> String {
        let view = match self.view {
            SidebarView::Agent if self.chosen => AGENT_CHOSEN,
            view => VIEWS.iter().find(|(_, v)| *v == view).map_or("database", |(word, _)| *word),
        };
        format!("{view} {} {}", u8::from(self.sidebar), u8::from(self.details))
    }

    fn from_words(words: &str) -> Option<Self> {
        let mut words = words.split_whitespace();
        let word = words.next()?;
        let chosen = word == AGENT_CHOSEN;
        let view = if chosen { SidebarView::Agent } else { VIEWS.iter().find(|(w, _)| *w == word)?.1 };
        let (sidebar, details) = (words.next()? == "1", words.next()? == "1");
        Some(Self { view, sidebar, details, chosen })
    }
}

/// One restorable tab.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SavedTab {
    File(PathBuf),
    /// A table tab; `state`: its filters, sort, limit and view when not
    /// the default (14l).
    Table { schema: String, name: String, state: Option<TableState> },
    /// A terminal tab, by its id (which names its saved blocks); which
    /// agent last worked in it (14j), and the writes of a transaction it
    /// had open when it closed (rolled back with it).
    Terminal { id: Uuid, last_agent: Option<LastAgent>, open_writes: Option<usize> },
    /// An untitled query tab's text, kept as a draft file (14l).
    Draft(PathBuf),
    /// A table's schema tab (phase 34). A Jnana that doesn't know it skips
    /// its line.
    Schema { schema: String, name: String },
    /// A table's Edit schema tab (phase 35), or a new table's (`name`
    /// empty), with its draft as the tab writes it (one line). A draft this
    /// build can't read is dropped by the tab, not the line.
    EditSchema { schema: String, name: String, draft: Option<String> },
}

impl SavedTab {
    /// A terminal with nothing more than its id.
    pub fn terminal(id: Uuid) -> Self {
        SavedTab::Terminal { id, last_agent: None, open_writes: None }
    }
}

/// How a remembered connection's tabs were left: its tab closed, or Jnana
/// quit with it open. An open transaction was rolled back either way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    Closed,
    Quit,
}

impl Ended {
    fn word(self) -> &'static str {
        match self {
            Ended::Closed => "closed",
            Ended::Quit => "quit",
        }
    }
}

/// A connection that is not open, with the tabs it had (14l).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Remembered {
    pub saved: SavedConnection,
    /// The tab that was in front, as an index into `saved.tabs`.
    pub front: Option<usize>,
    pub ended: Ended,
}

/// Everything `session.txt` keeps: the open connections, the tab in front
/// of each, and the remembered ones.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SessionFile {
    pub session: SavedSession,
    /// The tab in front of each open connection (index into its tabs).
    pub fronts: Vec<(Uuid, usize)>,
    pub remembered: Vec<Remembered>,
    /// The panels of each connection, open or remembered.
    pub panels: Vec<(Uuid, SavedPanels)>,
}

/// A field of a terminal line: `-` for none.
fn opt(field: Option<&str>) -> Option<&str> {
    field.map(str::trim).filter(|f| !f.is_empty() && *f != "-")
}

/// `sql` on one line: `\`, newlines and tabs are written `\\`, `\n`, `\r`
/// and `\t` (an agent's name on a terminal line).
fn escape(sql: &str) -> String {
    let mut out = String::with_capacity(sql.len());
    for c in sql.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

/// What starts a path written through [`escape`]: one with a line break,
/// which would otherwise end its line. Every other path is written as it is.
const ESCAPED_PATH: char = '\u{1}';

fn path_field(path: &Path) -> String {
    let text = path.display().to_string();
    if text.contains(['\n', '\r']) { format!("{ESCAPED_PATH}{}", escape(&text)) } else { text }
}

fn field_path(value: &str) -> PathBuf {
    match value.strip_prefix(ESCAPED_PATH) {
        Some(escaped) => PathBuf::from(unescape(escaped)),
        None => PathBuf::from(value),
    }
}

/// Reads [`escape`]'s output back; an unknown escape keeps its character.
fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('t') => out.push('\t'),
            Some(other) => out.push(other),
            None => out.push('\\'),
        }
    }
    out
}

/// An open connection and its tabs, in tab order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedConnection {
    pub id: Uuid,
    pub tabs: Vec<SavedTab>,
}

/// The window's open connections, in tab order, and the one in front.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SavedSession {
    pub connections: Vec<SavedConnection>,
    pub front: Option<Uuid>,
}

impl SavedSession {
    pub fn to_text(&self) -> String {
        SessionFile { session: self.clone(), ..Default::default() }.to_text()
    }

    /// Reads [`Self::to_text`]; lines it does not understand are skipped.
    pub fn parse(text: &str) -> Self {
        SessionFile::parse(text).session
    }
}

/// What a merge did to the remembered connections, for its Undo.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RememberedMove {
    /// The merged-away copy's entry as it was.
    pub dropped: Option<Remembered>,
    /// How many of its tabs were added to the kept one's existing entry
    /// (at its end); none when the entry was just renamed.
    pub appended: Option<usize>,
}

/// Whether two records are of one tab: a table has one tab per connection,
/// whatever its filters.
pub(crate) fn same_tab(a: &SavedTab, b: &SavedTab) -> bool {
    match (a, b) {
        (SavedTab::Table { schema, name, .. }, SavedTab::Table { schema: s, name: n, .. }) => schema == s && name == n,
        (SavedTab::Terminal { id, .. }, SavedTab::Terminal { id: other, .. }) => id == other,
        (SavedTab::EditSchema { schema, name, .. }, SavedTab::EditSchema { schema: s, name: n, .. }) if !name.is_empty() => {
            schema == s && name == n
        }
        _ => a == b,
    }
}

/// Adds `more`'s tabs to `tabs`, no tab twice. `more_wins`: `more` is of the
/// connection last in front, so its front tab and its record of a shared tab
/// stand. Returns the front tab's place in `tabs`.
pub(crate) fn join_tabs(tabs: &mut Vec<SavedTab>, front: Option<usize>, more: Vec<SavedTab>, more_front: Option<usize>, more_wins: bool) -> Option<usize> {
    let mut theirs = None;
    for (ix, tab) in more.into_iter().enumerate() {
        let at = match tabs.iter().position(|t| same_tab(t, &tab)) {
            Some(at) => {
                if more_wins {
                    tabs[at] = tab;
                }
                at
            }
            None => {
                tabs.push(tab);
                tabs.len() - 1
            }
        };
        if more_front == Some(ix) {
            theirs = Some(at);
        }
    }
    if more_wins { theirs.or(front) } else { front.or(theirs) }
}

/// QA D3: a merge of `dropped` into `kept` brings the dropped copy's
/// remembered tabs to the kept one: into its entry when it has one (so
/// opening it brings back both), else the entry is renamed.
pub fn merge_remembered(list: &mut Vec<Remembered>, dropped: Uuid, kept: Uuid) -> RememberedMove {
    let Some(ix) = list.iter().position(|r| r.saved.id == dropped) else { return RememberedMove::default() };
    let entry = list[ix].clone();
    match list.iter().position(|r| r.saved.id == kept) {
        Some(k) => {
            let new: Vec<SavedTab> = entry.saved.tabs.iter().filter(|t| !list[k].saved.tabs.iter().any(|o| same_tab(o, t))).cloned().collect();
            let appended = new.len();
            list[k].saved.tabs.extend(new);
            list.remove(ix);
            RememberedMove { dropped: Some(entry), appended: Some(appended) }
        }
        None => {
            list[ix].saved.id = kept;
            RememberedMove { dropped: Some(entry), appended: None }
        }
    }
}

/// Undoes [`merge_remembered`]: the dropped copy's entry comes back as it
/// was, and the tabs it added leave the kept one's.
pub fn unmerge_remembered(list: &mut Vec<Remembered>, moved: &RememberedMove, kept: Uuid) {
    let Some(entry) = &moved.dropped else { return };
    if let Some(k) = list.iter().position(|r| r.saved.id == kept) {
        match moved.appended {
            Some(n) => {
                let tabs = &mut list[k].saved.tabs;
                let keep = tabs.len().saturating_sub(n);
                tabs.truncate(keep);
            }
            None => {
                list.remove(k);
            }
        }
    }
    if !list.iter().any(|r| r.saved.id == entry.saved.id) {
        list.push(entry.clone());
    }
}

/// The lines of `c`'s tabs.
fn tab_lines(out: &mut String, c: &SavedConnection) {
    for tab in &c.tabs {
        match tab {
            SavedTab::File(path) => out.push_str(&format!("file {} {}\n", c.id, path_field(path))),
            SavedTab::Draft(path) => out.push_str(&format!("draft {} {}\n", c.id, path_field(path))),
            SavedTab::Schema { schema, name } => out.push_str(&format!("schema {} {schema}\t{name}\n", c.id)),
            // The draft is the rest of the line, verbatim.
            SavedTab::EditSchema { schema, name, draft } => {
                out.push_str(&format!("edit {} {schema}\t{name}", c.id));
                if let Some(draft) = draft {
                    out.push('\t');
                    out.push_str(draft);
                }
                out.push('\n');
            }
            SavedTab::Table { schema, name, state } => {
                out.push_str(&format!("table {} {schema}\t{name}", c.id));
                // The state line has tabs of its own: the rest of the line, verbatim.
                if let Some(state) = state.as_ref().filter(|s| !s.is_default()) {
                    out.push('\t');
                    out.push_str(&state.to_line());
                }
                out.push('\n');
            }
            SavedTab::Terminal { id, last_agent, open_writes } => {
                out.push_str(&format!("terminal {} {id}", c.id));
                if last_agent.is_some() || open_writes.is_some() {
                    let writes = open_writes.map_or("-".to_string(), |n| n.to_string());
                    let name = last_agent.as_ref().map(|a| escape(&a.name)).filter(|n| !n.is_empty()).unwrap_or_else(|| "-".into());
                    let session = last_agent.as_ref().and_then(|a| a.session.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "-".into());
                    out.push_str(&format!("\t{writes}\t{name}\t{session}"));
                    // Run 6: its registered name ("Qa21Bot"), so the restored
                    // terminal says who it was; older files have none.
                    if let Some(display) = last_agent.as_ref().and_then(|a| a.display.as_deref()).filter(|d| !d.is_empty()) {
                        out.push_str(&format!("\t{}", escape(display)));
                    }
                }
                out.push('\n');
            }
        }
    }
}

impl SessionFile {
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        if let Some(front) = self.session.front {
            out.push_str(&format!("front {front}\n"));
        }
        let open: Vec<Uuid> = self.session.connections.iter().map(|c| c.id).collect();
        for c in &self.session.connections {
            out.push_str(&format!("connection {}\n", c.id));
            if let Some((_, ix)) = self.fronts.iter().find(|(id, _)| *id == c.id) {
                out.push_str(&format!("front_tab {} {ix}\n", c.id));
            }
            tab_lines(&mut out, c);
            // QA D3: a merged-away copy's remembered tabs, now on this open
            // id, come back with it next time instead of being lost.
            for r in self.remembered.iter().filter(|r| r.saved.id == c.id) {
                let rest = SavedConnection { id: c.id, tabs: r.saved.tabs.iter().filter(|t| !c.tabs.contains(t)).cloned().collect() };
                tab_lines(&mut out, &rest);
            }
        }
        // An open connection is never remembered as well: its tabs are the
        // open ones.
        for r in self.remembered.iter().filter(|r| !open.contains(&r.saved.id)) {
            out.push_str(&format!("remembered {} {}\n", r.saved.id, r.ended.word()));
            if let Some(ix) = r.front {
                out.push_str(&format!("front_tab {} {ix}\n", r.saved.id));
            }
            tab_lines(&mut out, &r.saved);
        }
        for (id, panels) in &self.panels {
            out.push_str(&format!("panels {id} {}\n", panels.to_words()));
        }
        out
    }

    /// Reads [`Self::to_text`]; lines it does not understand are skipped.
    pub fn parse(text: &str) -> Self {
        let mut file = SessionFile::default();
        for line in text.lines() {
            let Some((kind, rest)) = line.split_once(' ') else { continue };
            match kind {
                "front" => file.session.front = rest.trim().parse().ok(),
                "connection" => {
                    if let Ok(id) = rest.trim().parse::<Uuid>()
                        && !file.session.connections.iter().any(|c| c.id == id)
                    {
                        file.session.connections.push(SavedConnection { id, tabs: Vec::new() });
                    }
                }
                "remembered" => {
                    let (id, ended) = rest.split_once(' ').unwrap_or((rest, ""));
                    let Ok(id) = id.trim().parse::<Uuid>() else { continue };
                    // QA D3: a second stanza for one id adds its tabs to the
                    // first (they are read into the first anyway).
                    if file.remembered.iter().any(|r| r.saved.id == id) {
                        continue;
                    }
                    let ended = if ended.trim() == "quit" { Ended::Quit } else { Ended::Closed };
                    file.remembered.push(Remembered { saved: SavedConnection { id, tabs: Vec::new() }, front: None, ended });
                }
                "front_tab" => {
                    let Some((id, ix)) = rest.split_once(' ') else { continue };
                    let (Ok(id), Ok(ix)) = (id.parse::<Uuid>(), ix.trim().parse::<usize>()) else { continue };
                    if file.session.connections.iter().any(|c| c.id == id) {
                        file.fronts.push((id, ix));
                    } else if let Some(r) = file.remembered.iter_mut().find(|r| r.saved.id == id) {
                        r.front = Some(ix);
                    }
                }
                "panels" => {
                    let Some((id, words)) = rest.split_once(' ') else { continue };
                    let (Ok(id), Some(panels)) = (id.parse::<Uuid>(), SavedPanels::from_words(words)) else { continue };
                    if !file.panels.iter().any(|(o, _)| *o == id) {
                        file.panels.push((id, panels));
                    }
                }
                // A Result history tab (phase 7, removed in phase 23 with
                // the feature): read and dropped, so a session saved with
                // one still restores. The front tab's index, counted with
                // it, moves to stay on the same tab (or to none, when the
                // history tab was in front).
                "history" => {
                    let Some((id, _)) = rest.split_once(' ') else { continue };
                    let Ok(id) = id.parse::<Uuid>() else { continue };
                    let shift = |front: Option<usize>, at: usize| match front {
                        Some(ix) if ix == at => None,
                        Some(ix) if ix > at => Some(ix - 1),
                        other => other,
                    };
                    if let Some(conn) = file.session.connections.iter().find(|c| c.id == id) {
                        let at = conn.tabs.len();
                        if let Some(pos) = file.fronts.iter().position(|(f, _)| *f == id) {
                            match shift(Some(file.fronts[pos].1), at) {
                                Some(ix) => file.fronts[pos].1 = ix,
                                None => {
                                    file.fronts.remove(pos);
                                }
                            }
                        }
                    } else if let Some(r) = file.remembered.iter_mut().find(|r| r.saved.id == id) {
                        r.front = shift(r.front, r.saved.tabs.len());
                    }
                }
                "file" | "draft" | "table" | "terminal" | "schema" | "edit" => {
                    let Some((id, value)) = rest.split_once(' ') else { continue };
                    let Ok(id) = id.parse::<Uuid>() else { continue };
                    let Some(tab) = parse_tab(kind, value) else { continue };
                    if let Some(conn) = file.session.connections.iter_mut().find(|c| c.id == id) {
                        conn.tabs.push(tab);
                    } else if let Some(r) = file.remembered.iter_mut().find(|r| r.saved.id == id) {
                        r.saved.tabs.push(tab);
                    }
                }
                _ => {}
            }
        }
        file
    }

    /// Phase 15c: records saved before a merge find the kept connection.
    /// `resolve` maps a merged-away id to the one it was merged into (and
    /// any other id to itself); two records that land on one id become one
    /// with both sets of tabs, no tab twice. The front tab and the panels of
    /// the connection last in front stand, else the kept one's.
    pub fn resolve_aliases(&mut self, resolve: impl Fn(Uuid) -> Uuid) {
        let last = self.session.front;
        // Whether `new` stands over `had`, both now one connection.
        let wins = |new: Uuid, had: Uuid| Some(new) == last || (Some(had) != last && resolve(new) == new);
        let old_fronts = std::mem::take(&mut self.fronts);
        // Each joined record, with the id it was read under and its front.
        let mut connections: Vec<(SavedConnection, Uuid, Option<usize>)> = Vec::new();
        for mut c in std::mem::take(&mut self.session.connections) {
            let was = c.id;
            c.id = resolve(was);
            let front = old_fronts.iter().find(|(id, _)| *id == was).map(|(_, ix)| *ix);
            match connections.iter_mut().find(|o| o.0.id == c.id) {
                Some(o) => {
                    let more_wins = wins(was, o.1);
                    o.2 = join_tabs(&mut o.0.tabs, o.2, c.tabs, front, more_wins);
                    if more_wins {
                        o.1 = was;
                    }
                }
                None => connections.push((c, was, front)),
            }
        }
        self.fronts = connections.iter().filter_map(|(c, _, front)| Some((c.id, (*front)?))).collect();
        self.session.connections = connections.into_iter().map(|(c, ..)| c).collect();
        self.session.front = last.map(&resolve);
        let mut panels: Vec<(Uuid, Uuid, SavedPanels)> = Vec::new();
        for (was, saved) in std::mem::take(&mut self.panels) {
            let id = resolve(was);
            match panels.iter_mut().find(|o| o.0 == id) {
                Some(o) if wins(was, o.1) => (o.1, o.2) = (was, saved),
                Some(_) => {}
                None => panels.push((id, was, saved)),
            }
        }
        self.panels = panels.into_iter().map(|(id, _, saved)| (id, saved)).collect();
        let mut remembered: Vec<(Remembered, Uuid)> = Vec::new();
        for mut r in std::mem::take(&mut self.remembered) {
            let was = r.saved.id;
            r.saved.id = resolve(was);
            match remembered.iter_mut().find(|o| o.0.saved.id == r.saved.id) {
                Some((o, had)) => {
                    let more_wins = wins(was, *had);
                    o.front = join_tabs(&mut o.saved.tabs, o.front, r.saved.tabs, r.front, more_wins);
                }
                None => remembered.push((r, was)),
            }
        }
        self.remembered = remembered.into_iter().map(|(r, _)| r).collect();
    }

    /// What is remembered once Jnana starts again: the connections it
    /// remembered, and the ones open when it quit (14l; relaunch opens no
    /// connection by itself, phase 11f).
    pub fn remembered_at_launch(self) -> Vec<Remembered> {
        let fronts = self.fronts;
        let mut out: Vec<Remembered> = self
            .session
            .connections
            .into_iter()
            .map(|saved| {
                let front = fronts.iter().find(|(id, _)| *id == saved.id).map(|(_, ix)| *ix);
                Remembered { saved, front, ended: Ended::Quit }
            })
            .collect();
        // QA D3: a remembered record on an open one's id (two copies merged
        // since) adds its tabs to it instead of being lost.
        for r in self.remembered {
            match out.iter_mut().find(|o| o.saved.id == r.saved.id) {
                Some(o) => o.front = join_tabs(&mut o.saved.tabs, o.front, r.saved.tabs, r.front, false),
                None => out.push(r),
            }
        }
        out
    }
}

/// One tab line's value, by its kind.
fn parse_tab(kind: &str, value: &str) -> Option<SavedTab> {
    Some(match kind {
        "file" => SavedTab::File(field_path(value)),
        "draft" => SavedTab::Draft(field_path(value)),
        "schema" => {
            let (schema, name) = value.split_once('\t').filter(|(s, n)| !s.is_empty() && !n.is_empty())?;
            SavedTab::Schema { schema: schema.into(), name: name.into() }
        }
        "edit" => {
            let mut parts = value.splitn(3, '\t');
            let (schema, name) = (parts.next()?, parts.next()?);
            if schema.is_empty() {
                return None;
            }
            let draft = parts.next().filter(|d| !d.is_empty()).map(str::to_string);
            SavedTab::EditSchema { schema: schema.into(), name: name.into(), draft }
        }
        "terminal" => {
            let mut fields = value.split('\t');
            let id = fields.next()?.trim().parse::<Uuid>().ok()?;
            let open_writes = opt(fields.next()).and_then(|w| w.parse().ok());
            let name = opt(fields.next()).map(unescape);
            let session = opt(fields.next()).map(str::to_string);
            let display = opt(fields.next()).map(unescape);
            let last_agent = name.map(|name| LastAgent { name, session, display });
            SavedTab::Terminal { id, last_agent, open_writes }
        }
        _ => {
            let mut parts = value.splitn(3, '\t');
            let (schema, name) = (parts.next()?, parts.next()?);
            // No third part: the default state.
            let state = parts.next().map(TableState::from_line).filter(|s| !s.is_default());
            SavedTab::Table { schema: schema.into(), name: name.into(), state }
        }
    })
}

/// Where the session is kept; `None` (nothing kept) with
/// `JNANA_NO_SESSION` set, as in the headless tests, whose windows share
/// one settings folder.
fn path(cx: &App) -> Option<PathBuf> {
    if std::env::var_os("JNANA_NO_SESSION").is_some() {
        return None;
    }
    AppPrefs::global(cx).store().map(|s| s.dir().join(SESSION_FILE))
}

/// The session the window last saved; `None` when it never saved one.
pub fn load(cx: &App) -> Option<SavedSession> {
    load_file(cx).map(|f| f.session)
}

/// Everything the window last saved, remembered connections included.
pub fn load_file(cx: &App) -> Option<SessionFile> {
    let path = path(cx)?;
    let bytes = std::fs::read(&path);
    let whole = match &bytes {
        Ok(bytes) => reads_whole(bytes),
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    };
    jnana_db::files::note_read(&path, whole);
    let text = String::from_utf8_lossy(&bytes.ok()?).into_owned();
    let mut file = SessionFile::parse(&text);
    // Phase 15c: a record saved before a merge finds the kept connection.
    if let Some(profiles) = jnana_connections::ProfileStore::try_global(cx) {
        let profiles = profiles.read(cx);
        file.resolve_aliases(|id| profiles.resolve(id));
    }
    Some(file)
}

/// Saves `session`; written through a temporary file so a crash never
/// leaves half a file.
pub fn save(session: &SavedSession, cx: &App) {
    save_file(&SessionFile { session: session.clone(), ..Default::default() }, cx);
}

/// Saves the open and the remembered connections; `false` when the file
/// couldn't be written, so the drafts it names would not come back.
pub fn save_file(file: &SessionFile, cx: &App) -> bool {
    let Some(path) = path(cx) else { return true };
    let written = write(&path, &file.to_text());
    if let Err(e) = &written {
        log::warn!("couldn't save the open connections: {e:#}");
    }
    written.is_ok()
}

/// Untitled query tabs' text, kept while their connection is closed (14l):
/// `<data folder>/drafts/<connection id>/`.
pub mod drafts {
    use std::path::PathBuf;

    use gpui_kit::{App, Global};
    use jnana_ui::AppPrefs;
    use uuid::Uuid;

    /// A test's own drafts folder.
    struct Root(PathBuf);

    impl Global for Root {}

    /// Headless tests: keeps the drafts in `root` instead.
    #[doc(hidden)]
    pub fn set_root(root: PathBuf, cx: &mut App) {
        cx.set_global(Root(root));
    }

    pub fn dir(connection: Uuid, cx: &App) -> PathBuf {
        root(cx).join(connection.to_string())
    }

    /// Whether `connection` has a draft: text typed there and in no file.
    pub fn any(connection: Uuid, cx: &App) -> bool {
        std::fs::read_dir(dir(connection, cx)).is_ok_and(|files| files.flatten().any(|f| f.path().extension().is_some_and(|e| e == "sql")))
    }

    /// Writes `text` as a new draft of `connection`; `name`, the one the
    /// user gave its tab, goes in a file beside it (`<draft>.name`), which
    /// an older Jnana leaves alone.
    pub fn write(connection: Uuid, text: &str, name: Option<&str>, cx: &App) -> std::io::Result<PathBuf> {
        write_in(&dir(connection, cx), text, name, None)
    }

    /// [`write`] into a connection's drafts folder `dir`, with the tab's
    /// `number` ([`set_number`]), from any thread. A draft that can't be
    /// written whole leaves nothing behind.
    pub fn write_in(dir: &std::path::Path, text: &str, name: Option<&str>, number: Option<usize>) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join(format!("{}.sql", Uuid::new_v4()));
        let written = std::fs::write(&path, text)
            .and_then(|()| name.map_or(Ok(()), |name| std::fs::write(path.with_extension("name"), name)))
            .and_then(|()| number.map_or(Ok(()), |number| set_number(&path, number)));
        if let Err(e) = written {
            // Made just now, and half written.
            for part in [path.clone(), path.with_extension("name"), path.with_extension("number")] {
                let _ = std::fs::remove_file(part);
            }
            return Err(e);
        }
        Ok(path)
    }

    /// The name the user gave the tab of the draft at `path`.
    pub fn name(path: &std::path::Path) -> Option<String> {
        let name = std::fs::read_to_string(path.with_extension("name")).ok()?;
        Some(name.trim().to_string()).filter(|n| !n.is_empty())
    }

    /// Keeps the number the tab of the draft at `path` had (`<draft>.number`):
    /// a tab with no name of its own is called by it ("Query 6").
    pub fn set_number(path: &std::path::Path, number: usize) -> std::io::Result<()> {
        std::fs::write(path.with_extension("number"), number.to_string())
    }

    pub fn number(path: &std::path::Path) -> Option<usize> {
        std::fs::read_to_string(path.with_extension("number")).ok()?.trim().parse().ok()
    }

    /// The draft is the text a file tab held while its file had changed on
    /// disk: `file` goes beside it (`<draft>.file`). An older Jnana brings
    /// the text back in an untitled tab.
    pub fn set_file(path: &std::path::Path, file: &std::path::Path) -> std::io::Result<()> {
        std::fs::write(path.with_extension("file"), super::path_field(file))
    }

    pub fn file(path: &std::path::Path) -> Option<PathBuf> {
        std::fs::read_to_string(path.with_extension("file")).ok().map(|field| super::field_path(&field))
    }

    /// The folder every connection's drafts folder is in.
    fn root(cx: &App) -> PathBuf {
        if let Some(own) = cx.try_global::<Root>() {
            return own.0.clone();
        }
        AppPrefs::global(cx).store().map(|s| s.dir().to_path_buf()).unwrap_or_else(|| std::env::temp_dir().join("jnana")).join("drafts")
    }

    /// Whether `path` is a draft Jnana may remove: an absolute `.sql` file
    /// directly in a connection's drafts folder (`<root>/<uuid>/<name>.sql`).
    pub(crate) fn is_removable(path: &std::path::Path, root: &std::path::Path) -> bool {
        path.is_absolute()
            && path.extension().is_some_and(|e| e == "sql")
            && !path.components().any(|c| matches!(c, std::path::Component::ParentDir))
            && path.parent().and_then(|p| p.parent()) == Some(root)
            && path.parent().and_then(|p| p.file_name()).and_then(|n| n.to_str()).is_some_and(|n| n.parse::<Uuid>().is_ok())
    }

    /// Removes a draft (it came back into a tab, or was forgotten) and its
    /// name. Only files in a connection's drafts folder are ever removed.
    pub fn remove(path: &std::path::Path, cx: &App) {
        if is_removable(path, &root(cx)) {
            let _ = std::fs::remove_file(path);
            let _ = std::fs::remove_file(path.with_extension("name"));
            let _ = std::fs::remove_file(path.with_extension("number"));
            let _ = std::fs::remove_file(path.with_extension("file"));
        }
    }

    /// The drafts on disk that `keep` doesn't name, without removing
    /// anything (a listing only): absolute paths in connections' drafts
    /// folders only.
    pub fn unreferenced(keep: &[PathBuf], cx: &App) -> Vec<PathBuf> {
        let root = root(cx);
        let Ok(dirs) = std::fs::read_dir(&root) else { return Vec::new() };
        let mut out = Vec::new();
        for dir in dirs.flatten().map(|d| d.path()).filter(|d| d.is_dir()) {
            let Ok(files) = std::fs::read_dir(&dir) else { continue };
            for path in files.flatten().map(|f| f.path()) {
                if path.is_file() && is_removable(&path, &root) && !keep.contains(&path) {
                    out.push(path);
                }
            }
        }
        out.sort();
        out
    }

    /// Removes the drafts nothing remembers any more: lists them first
    /// ([`unreferenced`]), logs the list, then removes exactly those paths.
    pub fn sweep(keep: &[PathBuf], cx: &App) {
        let gone = unreferenced(keep, cx);
        if gone.is_empty() {
            return;
        }
        log::info!("removing {} draft(s) nothing remembers: {}", gone.len(), gone.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
        for path in &gone {
            remove(path, cx);
        }
    }
}

/// Whether every line of `session.txt` is one this version reads.
pub fn reads_whole(bytes: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(bytes) else { return false };
    text.lines().filter(|line| !line.trim().is_empty()).all(|line| {
        let Some((kind, rest)) = line.split_once(' ') else { return false };
        match kind {
            "front" | "connection" | "remembered" | "front_tab" | "panels" | "history" => true,
            "file" | "draft" | "table" | "terminal" | "schema" | "edit" => {
                rest.split_once(' ').is_some_and(|(_, value)| parse_tab(kind, value).is_some())
            }
            _ => false,
        }
    })
}

fn write(path: &Path, text: &str) -> anyhow::Result<()> {
    jnana_db::files::save(path, reads_whole, || jnana_db::files::replace(path, text.as_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Phase 15c: a session saved before a merge finds the kept connection;
    /// two records on one id become one.
    #[test]
    fn records_saved_before_a_merge_find_the_kept_connection() {
        let (kept, dropped) = (Uuid::new_v4(), Uuid::new_v4());
        let mut file = SessionFile::default();
        file.session.connections.push(SavedConnection { id: kept, tabs: vec![SavedTab::Draft(PathBuf::from("a.sql"))] });
        file.session.connections.push(SavedConnection { id: dropped, tabs: vec![SavedTab::Draft(PathBuf::from("b.sql"))] });
        file.session.front = Some(dropped);
        file.fronts = vec![(dropped, 0)];
        file.resolve_aliases(|id| if id == dropped { kept } else { id });
        assert_eq!(file.session.connections.len(), 1);
        assert_eq!(file.session.connections[0].tabs.len(), 2);
        assert_eq!(file.session.front, Some(kept));
        assert_eq!(file.fronts, vec![(kept, 1)]);
    }

    /// Both copies had tabs: no tab twice, and the front tab of the one last
    /// in front, whichever was read first.
    #[test]
    fn joined_tabs_are_not_doubled_and_the_last_front_one_stands() {
        let (kept, dropped) = (Uuid::new_v4(), Uuid::new_v4());
        let file_tab = |path: &str| SavedTab::File(PathBuf::from(path));
        let orders = || SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None };
        for front in [kept, dropped] {
            let mut file = SessionFile::default();
            file.session.connections.push(SavedConnection { id: dropped, tabs: vec![orders(), file_tab("b.sql")] });
            file.session.connections.push(SavedConnection { id: kept, tabs: vec![file_tab("a.sql"), orders()] });
            file.session.front = Some(front);
            file.fronts = vec![(dropped, 1), (kept, 0)];
            file.resolve_aliases(|id| if id == dropped { kept } else { id });
            let tabs = &file.session.connections[0].tabs;
            assert_eq!(*tabs, vec![orders(), file_tab("b.sql"), file_tab("a.sql")]);
            let at = file.fronts[0].1;
            assert_eq!(tabs[at], file_tab(if front == kept { "a.sql" } else { "b.sql" }));
        }
    }

    /// QA D3: two stanzas for the kept id, or a remembered one beside an
    /// open one, bring back every tab, the dropped copy's file included.
    #[test]
    fn two_stanzas_for_one_connection_bring_back_both_tabs() {
        let (kept, dropped) = (Uuid::new_v4(), Uuid::new_v4());
        let text = format!(
            "remembered {kept} quit\nfile {kept} /a/Query 1.sql\nremembered {kept} quit\nfile {kept} /a/Query 4.sql\n"
        );
        let file = SessionFile::parse(&text);
        let back = file.remembered_at_launch();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].saved.tabs.len(), 2);

        let mut file = SessionFile::default();
        file.session.connections.push(SavedConnection { id: kept, tabs: vec![SavedTab::File(PathBuf::from("/a/Query 1.sql"))] });
        file.remembered.push(Remembered {
            saved: SavedConnection { id: dropped, tabs: vec![SavedTab::File(PathBuf::from("/a/Query 4.sql"))] },
            front: None,
            ended: Ended::Quit,
        });
        file.resolve_aliases(|id| if id == dropped { kept } else { id });
        let back = file.remembered_at_launch();
        assert_eq!(back.len(), 1);
        assert_eq!(back[0].saved.tabs, vec![SavedTab::File(PathBuf::from("/a/Query 1.sql")), SavedTab::File(PathBuf::from("/a/Query 4.sql"))]);
    }

    /// QA D3: a merge while running brings the dropped copy's remembered
    /// tabs into the kept one's entry; Undo puts both back as they were.
    #[test]
    fn a_merge_joins_remembered_tabs_and_undo_splits_them() {
        let (kept, dropped) = (Uuid::new_v4(), Uuid::new_v4());
        let entry = |id, path: &str| Remembered {
            saved: SavedConnection { id, tabs: vec![SavedTab::File(PathBuf::from(path))] },
            front: None,
            ended: Ended::Closed,
        };
        let before = vec![entry(kept, "/a/1.sql"), entry(dropped, "/a/4.sql")];
        let mut list = before.clone();
        let moved = merge_remembered(&mut list, dropped, kept);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].saved.tabs.len(), 2);
        unmerge_remembered(&mut list, &moved, kept);
        assert_eq!(list, before);

        let mut list = vec![entry(dropped, "/a/4.sql")];
        let moved = merge_remembered(&mut list, dropped, kept);
        assert_eq!(list[0].saved.id, kept);
        unmerge_remembered(&mut list, &moved, kept);
        assert_eq!(list, vec![entry(dropped, "/a/4.sql")]);
    }

    #[test]
    fn the_session_reads_back_as_written() {
        let (a, b) = (Uuid::new_v4(), Uuid::new_v4());
        let session = SavedSession {
            front: Some(b),
            connections: vec![
                SavedConnection {
                    id: a,
                    tabs: vec![
                        SavedTab::File("/home/me/Jnana/nfs prod/Query 1.sql".into()),
                        SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None },
                        SavedTab::terminal(Uuid::new_v4()),
                    ],
                },
                SavedConnection { id: b, tabs: vec![] },
            ],
        };
        assert_eq!(SavedSession::parse(&session.to_text()), session);
    }

    #[test]
    fn unknown_lines_are_skipped() {
        let id = Uuid::new_v4();
        let text = format!("hello\nconnection {id}\nfile nope x\ntable {id} broken\nfuture {id} x\n");
        let session = SavedSession::parse(&text);
        assert_eq!(session.connections, vec![SavedConnection { id, tabs: vec![] }]);
        assert_eq!(session.front, None);
    }

    #[test]
    fn an_escaped_backslash_n_stays_two_characters() {
        assert_eq!(unescape(&escape("a\\nb")), "a\\nb", "a literal backslash-n stays two characters");
        assert_eq!(unescape(&escape("a\n\tb\\")), "a\n\tb\\");
    }

    /// A script's path may hold a line break; it stays one line of the file,
    /// and a path without one is written as it is.
    #[test]
    fn a_line_break_in_a_path_keeps_the_session_readable() {
        let id = Uuid::new_v4();
        let tabs = vec![SavedTab::File("/a/two\nlines.sql".into()), SavedTab::Draft("C:\\new\\draft.sql".into())];
        let session = SavedSession { connections: vec![SavedConnection { id, tabs }], front: Some(id) };
        let text = session.to_text();
        assert!(text.contains("C:\\new\\draft.sql"), "{text}");
        assert!(reads_whole(text.as_bytes()), "{text}");
        assert_eq!(SavedSession::parse(&text), session);
    }

    /// Phase 23 removed Result history: a session saved with one of its
    /// tabs still restores, every other tab where it was, and the front tab
    /// still the same tab (its index counted the history tab).
    #[test]
    fn a_saved_result_history_tab_is_dropped_and_the_rest_restores() {
        let (open, kept) = (Uuid::new_v4(), Uuid::new_v4());
        let text = format!(
            "front {open}\n\
             connection {open}\n\
             front_tab {open} 2\n\
             file {open} /a/1.sql\n\
             history {open} 00ff00ff00ff00ff\tselect status,\\n count(*) from orders\n\
             file {open} /a/2.sql\n\
             remembered {kept} quit\n\
             front_tab {kept} 0\n\
             history {kept} nothex\tselect 1\n\
             file {kept} /b/1.sql\n"
        );
        let file = SessionFile::parse(&text);
        assert_eq!(
            file.session.connections,
            vec![SavedConnection { id: open, tabs: vec![SavedTab::File("/a/1.sql".into()), SavedTab::File("/a/2.sql".into())] }]
        );
        assert_eq!(file.fronts, vec![(open, 1)], "the same tab in front, one place earlier");
        assert_eq!(file.remembered[0].saved.tabs, vec![SavedTab::File("/b/1.sql".into())]);
        assert_eq!(file.remembered[0].front, None, "the history tab was in front: no front tab, never the wrong one");
        assert!(!file.to_text().contains("history"), "nothing is written for it");
    }

    /// 14l: remembered connections, the front tab, drafts and agent
    /// terminals read back as written.
    #[test]
    fn a_table_tab_s_state_reads_back_as_written() {
        let id = Uuid::new_v4();
        let mut state = TableState::default();
        state.sorts = vec![("created_at".into(), true), ("id".into(), false)];
        state.limit = Some(250);
        assert!(!state.is_default());
        let tabs = vec![
            SavedTab::Table { schema: "public".into(), name: "orders".into(), state: Some(state.clone()) },
            SavedTab::Table { schema: "public".into(), name: "customers".into(), state: None },
        ];
        let session = SavedSession { connections: vec![SavedConnection { id, tabs: tabs.clone() }], front: Some(id) };
        let text = session.to_text();
        // The default state takes no column; an old two-column line loads.
        assert!(text.contains(&format!("table {id} public\tcustomers\n")), "{text}");
        assert_eq!(SavedSession::parse(&text).connections[0].tabs, tabs);
    }

    #[test]
    fn remembered_connections_read_back_as_written() {
        let (open, closed) = (Uuid::new_v4(), Uuid::new_v4());
        let agent_terminal = SavedTab::Terminal {
            id: Uuid::new_v4(),
            last_agent: Some(LastAgent { name: "Claude\tCode".into(), session: Some("as_7f3k".into()), display: Some("Qa\t21Bot".into()) }),
            open_writes: Some(2),
        };
        let file = SessionFile {
            session: SavedSession { front: Some(open), connections: vec![SavedConnection { id: open, tabs: vec![SavedTab::terminal(Uuid::new_v4())] }] },
            fronts: vec![(open, 0)],
            remembered: vec![Remembered {
                saved: SavedConnection {
                    id: closed,
                    tabs: vec![
                        SavedTab::Draft("/data/drafts/x/1.sql".into()),
                        agent_terminal.clone(),
                        SavedTab::Terminal { id: Uuid::new_v4(), last_agent: None, open_writes: Some(1) },
                        SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None },
                    ],
                },
                front: Some(1),
                ended: Ended::Closed,
            }],
            panels: vec![(open, SavedPanels { view: SidebarView::Scripts, sidebar: false, details: true, chosen: false }), (closed, SavedPanels { view: SidebarView::Agent, sidebar: true, details: false, chosen: true })],
        };
        assert_eq!(SessionFile::parse(&file.to_text()), file);

        // At the next launch the open one is remembered too, as left at a quit.
        let at_launch = file.clone().remembered_at_launch();
        assert_eq!(at_launch.len(), 2);
        assert_eq!((at_launch[0].saved.id, at_launch[0].front, at_launch[0].ended), (open, Some(0), Ended::Quit));
        assert_eq!(at_launch[1], file.remembered[0]);
    }

    /// A session file from before 14l (no remembered or front_tab lines,
    /// terminals with their id only) still loads.
    #[test]
    fn an_old_session_file_loads() {
        let (id, terminal) = (Uuid::new_v4(), Uuid::new_v4());
        let text = format!("front {id}\nconnection {id}\nterminal {id} {terminal}\ntable {id} public\torders\n");
        let file = SessionFile::parse(&text);
        assert_eq!(file.session.connections[0].tabs, vec![SavedTab::terminal(terminal), SavedTab::Table { schema: "public".into(), name: "orders".into(), state: None }]);
        assert!(file.remembered.is_empty() && file.fronts.is_empty() && file.panels.is_empty());
        assert_eq!(SavedSession::parse(&text).front, Some(id));
    }
}

#[cfg(test)]
mod draft_tests {
    use std::path::{Path, PathBuf};

    use super::drafts::is_removable;

    #[test]
    fn only_drafts_in_a_connection_folder_are_removable() {
        let root = Path::new("/data/jnana/drafts");
        let conn = "5a1e1f3c-0d5b-4c2e-9a77-2f0c1f6b9e01";
        let ok = PathBuf::from(format!("/data/jnana/drafts/{conn}/x.sql"));
        assert!(is_removable(&ok, root));
        for bad in [
            format!("/data/jnana/drafts/{conn}/x.txt"),
            "/data/jnana/drafts/x.sql".to_string(),
            "/data/jnana/drafts/not-a-uuid/x.sql".to_string(),
            format!("/data/jnana/drafts/{conn}/../../scratch/x.sql"),
            format!("/data/jnana/drafts/{conn}/deeper/x.sql"),
            format!("drafts/{conn}/x.sql"),
            "/data/jnana/scratch/x.sql".to_string(),
        ] {
            assert!(!is_removable(Path::new(&bad), root), "{bad}");
        }
    }
}
