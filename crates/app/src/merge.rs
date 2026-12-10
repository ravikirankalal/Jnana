//! Phase 15c: "Same database saved twice", the right-side sheet that merges
//! two saved copies of one connection or keeps both as variants (approved
//! canvas connection-dedupe, boards 2b and 2c), and the toast after an
//! automatic merge (board 1).
//!
//! [`SheetModel`] is the sheet's state without UI, tested on its own; the
//! view draws it; the store (`ProfileStore::merge` / `keep_both`) does the
//! work, and the workspace moves the tabs on `ProfileEvent::Merged`.

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, Theme, WindowExt as _, h_flex,
    button::{Button, ButtonVariants as _},
    input::{Input, InputState},
    notification::{Notification, NotificationType},
    radio::Radio,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement,
    KeyBinding, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _, Window, actions, div,
    prelude::FluentBuilder as _, px,
};
use gpui_kit::base::TestSupportExt as _;
use jnana_connections::ProfileStore;
use jnana_connections::merge::{self, Difference, EnvChoice, MergeChoice, MergePlan, OpenState, PasswordPick, Safety};
use jnana_db::{AgentAccess, ConnectionProfile, Environment};
use uuid::Uuid;

const CONTEXT: &str = "MergeSheet";
/// The canvas's sheet width.
const SHEET_WIDTH: f32 = 620.;

actions!(merge_sheet, [ConfirmMerge]);

/// ↵ is the primary button; Esc (the kit's) closes the sheet.
pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("enter", ConfirmMerge, Some(CONTEXT))]);
}

/// Which of the two equal paths is picked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SheetPath {
    Merge,
    Keep,
}

/// Whose safety the merged connection takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SafetyPick {
    /// The stricter of each setting.
    Stricter,
    Kept,
    Dropped,
}

/// The sheet without UI: the pair, the plan, and what the user picked.
#[derive(Debug, Clone)]
pub struct SheetModel {
    pub kept: ConnectionProfile,
    pub dropped: ConnectionProfile,
    pub plan: MergePlan,
    pub open: OpenState,
    pub path: SheetPath,
    /// The environment both copies take, when they differ.
    pub environment: Option<Environment>,
    pub safety: SafetyPick,
    /// "Choose each setting…": one pick per difference.
    pub each: Option<Vec<(Difference, bool)>>,
    /// Shown only when both passwords sign in (`PasswordPick::Ask`).
    pub password: PasswordPick,
    /// The tabs and terminals of the dropped copy, for the lines under the
    /// paths.
    pub dropped_tabs: usize,
    pub dropped_terminals: usize,
}

impl SheetModel {
    /// The model for `a` and `b`; `None` when either is gone.
    pub fn new(a: Uuid, b: Uuid, store: &ProfileStore, open: OpenState) -> Option<Self> {
        let plan = store.plan_merge(a, b, &open)?;
        let (keep, drop) = match &plan {
            MergePlan::Auto { keep, drop, .. } | MergePlan::Ask { keep, drop, .. } => (*keep, *drop),
            MergePlan::Wait { .. } => (a, b),
        };
        let kept = store.profile(keep)?.clone();
        let dropped = store.profile(drop)?.clone();
        let strict = merge::stricter(&kept, &dropped, &open);
        let environment = (kept.environment != dropped.environment).then_some(strict.environment).flatten();
        let password = merge::password_pick(&kept, &dropped);
        Some(Self {
            kept,
            dropped,
            plan,
            open,
            path: SheetPath::Merge,
            environment,
            safety: SafetyPick::Stricter,
            each: None,
            password,
            dropped_tabs: 0,
            dropped_terminals: 0,
        })
    }

    pub fn is_waiting(&self) -> bool {
        matches!(self.plan, MergePlan::Wait { .. })
    }

    /// Whether the environment question shows: the two labels differ.
    pub fn asks_environment(&self) -> bool {
        self.kept.environment != self.dropped.environment
    }

    /// Whether the password picker shows: both passwords sign in.
    pub fn asks_password(&self) -> bool {
        merge::password_pick(&self.kept, &self.dropped) == PasswordPick::Ask
    }

    fn access(&self, id: Uuid) -> AgentAccess {
        self.open.access.get(&id).copied().unwrap_or(AgentAccess::None)
    }

    /// One copy's safety as it is.
    pub fn safety_of(&self, p: &ConnectionProfile) -> Safety {
        Safety { environment: p.environment, read_only: p.read_only, confirm_commits: p.confirm_commits, access: self.access(p.id), tls_from: p.id }
    }

    pub fn stricter(&self) -> Safety {
        merge::stricter(&self.kept, &self.dropped, &self.open)
    }

    /// Which copy's safety equals the stricter one, for the "Stricter" tag;
    /// `None` when each copy is stricter in something (the first choice is
    /// then "The stricter of each").
    pub fn stricter_side(&self) -> Option<SafetyPick> {
        let s = self.without_env(self.stricter());
        if s == self.without_env(self.safety_of(&self.kept)) {
            Some(SafetyPick::Kept)
        } else if s == self.without_env(self.safety_of(&self.dropped)) {
            Some(SafetyPick::Dropped)
        } else {
            None
        }
    }

    /// Which choice the "Stricter" tag goes on: none when the two copies'
    /// safety is the same (QA 5).
    pub fn stricter_tag(&self) -> Option<SafetyPick> {
        // TLS is told by which copy it comes from: compare the modes instead.
        let plain = |p: &ConnectionProfile| {
            let s = self.safety_of(p);
            (s.read_only, s.confirm_commits, s.access)
        };
        if plain(&self.kept) == plain(&self.dropped) && !jnana_db::found::tls_differs(&self.kept, &self.dropped) {
            return None;
        }
        Some(self.stricter_side().unwrap_or(SafetyPick::Stricter))
    }

    /// Both copies have the same safety (the environment aside, which the
    /// question above decides): the sheet offers no safety choice.
    pub fn same_safety(&self) -> bool {
        self.stricter_tag().is_none()
    }

    /// The question above decides the environment; the choices compare the
    /// rest.
    fn without_env(&self, mut s: Safety) -> Safety {
        s.environment = None;
        s
    }

    /// The safety the merge applies, with the environment answered above.
    pub fn chosen_safety(&self) -> Safety {
        let mut s = match (&self.each, self.safety) {
            (Some(each), _) => {
                let mut s = self.safety_of(&self.kept);
                for (d, use_dropped) in each {
                    if !use_dropped {
                        continue;
                    }
                    match d {
                        Difference::ReadOnly { dropped, .. } => s.read_only = *dropped,
                        Difference::ConfirmCommits { dropped, .. } => s.confirm_commits = *dropped,
                        Difference::AgentAccess { dropped, .. } => s.access = *dropped,
                        Difference::Tls { .. } => s.tls_from = self.dropped.id,
                        Difference::Environment { .. } => {}
                    }
                }
                s
            }
            (None, SafetyPick::Stricter) => self.stricter(),
            (None, SafetyPick::Kept) => self.safety_of(&self.kept),
            (None, SafetyPick::Dropped) => self.safety_of(&self.dropped),
        };
        s.environment = if self.asks_environment() { self.environment } else { self.kept.environment };
        s
    }

    /// The default safety pick: the stricter copy, or the stricter of each.
    pub fn default_safety(&self) -> SafetyPick {
        self.stricter_side().unwrap_or(SafetyPick::Stricter)
    }

    /// The settings that differ, for "Choose each setting…" (the
    /// environment is the question above).
    pub fn each_differences(&self) -> Vec<Difference> {
        merge::differences(&self.kept, &self.dropped, &self.open).into_iter().filter(|d| !matches!(d, Difference::Environment { .. })).collect()
    }

    /// The choice the store applies.
    pub fn merge_choice(&self) -> MergeChoice {
        MergeChoice::Each { safety: self.chosen_safety(), password: self.password_choice() }
    }

    /// Ask with no answer keeps the kept copy's.
    pub fn password_choice(&self) -> PasswordPick {
        match self.password {
            PasswordPick::Ask => PasswordPick::Kept,
            p => p,
        }
    }

    /// Keep both: the environment both take.
    pub fn env_choice(&self) -> EnvChoice {
        if self.asks_environment() { EnvChoice::Both(self.environment) } else { EnvChoice::AsTheyAre }
    }

    /// The name suggested for the dropped copy when the two would read the
    /// same in tabs (decision 5).
    pub fn suggested_rename(&self) -> Option<String> {
        merge::suggested_rename(&self.dropped, &self.kept)
    }

    pub fn primary_label(&self) -> String {
        match self.path {
            SheetPath::Merge => format!("Merge into {}", self.kept.display_name()),
            SheetPath::Keep => "Keep both as variants".into(),
        }
    }

    /// Whether the merge makes the moving tabs read only (rule 6 of the
    /// canvas: said before the button is pressed).
    pub fn turns_read_only(&self) -> bool {
        self.path == SheetPath::Merge && !self.dropped.read_only && self.chosen_safety().read_only
    }

    /// The lines under Merge: what moves, and what stays.
    pub fn merge_lines(&self) -> Vec<String> {
        let (other, kept) = (self.dropped.display_name(), self.kept.display_name());
        let mut lines = Vec::new();
        let open = what_is_open(self.dropped_tabs, self.dropped_terminals);
        if let Some(open) = open {
            let ro = if self.turns_read_only() { " and become read only" } else { "" };
            // QA 5: "its terminal moves", "2 open tabs move".
            let one = self.dropped_tabs + self.dropped_terminals == 1;
            let verb = if one { "moves" } else { "move" };
            lines.push(format!("{other}’s {open} {verb} to {kept}{ro}."));
        }
        lines.push("Its history, scripts and pinned columns come along.".into());
        if self.asks_password() {
            let which = match self.password_choice() {
                PasswordPick::Dropped => other.clone(),
                _ => kept.clone(),
            };
            lines.push(format!("{which}’s password stays."));
        }
        lines
    }

    /// The text of the Keep card, and its lines.
    pub fn keep_text(&self) -> String {
        let (a, b) = (self.kept.display_name(), self.dropped.display_name());
        let env = if self.asks_environment() { self.environment } else { self.kept.environment };
        let prod = env == Some(Environment::Production);
        let becomes = |p: &ConnectionProfile| prod && p.environment != Some(Environment::Production) && !p.confirm_commits;
        let mut text = "Each keeps its own safety".to_string();
        let changed: Vec<String> = [(&self.kept, &a), (&self.dropped, &b)].into_iter().filter(|(p, _)| becomes(p)).map(|(_, n)| n.clone()).collect();
        if changed.is_empty() {
            text.push('.');
        } else {
            text.push_str(&format!(
                ", with one change: {} becomes Production, so “ask before commits” is switched on for it. You can turn that off later.",
                changed.join(" and ")
            ));
        }
        text
    }

    pub fn keep_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(open) = what_is_open(self.dropped_tabs, self.dropped_terminals) {
            lines.push(format!("{}’s {open} stay open.", self.dropped.display_name()));
        }
        lines.push("Jnana remembers the pair and won’t ask about it again.".into());
        lines
    }
}

/// "2 open tabs and its terminal".
fn what_is_open(tabs: usize, terminals: usize) -> Option<String> {
    let tabs = match tabs {
        0 => None,
        1 => Some("open tab".to_string()),
        n => Some(format!("{n} open tabs")),
    };
    let terms = match terminals {
        0 => None,
        1 => Some("terminal".to_string()),
        n => Some(format!("{n} terminals")),
    };
    match (tabs, terms) {
        (Some(t), Some(r)) => Some(format!("{t} and its {r}")),
        (Some(t), None) => Some(t),
        (None, Some(r)) => Some(r),
        (None, None) => None,
    }
}

/// A one-line summary of a copy's safety: "Read only, asks before commits,
/// no agent access."
pub fn safety_summary(s: &Safety) -> String {
    let rw = if s.read_only { "Read only" } else { "Read and write" };
    let commits = if s.confirm_commits { "asks before commits" } else { "commits at once" };
    let agents = match s.access {
        AgentAccess::None => "no agent access",
        AgentAccess::ReadOnly => "agents may read",
        AgentAccess::AskWrites => "agents ask before writes",
        AgentAccess::ReadWrite => "agents may write",
    };
    format!("{rw}, {commits}, {agents}.")
}

/// The difference's two values, for "Choose each setting…".
pub(crate) fn difference_values(d: &Difference) -> (String, String) {
    let yes_no = |b: bool, yes: &str, no: &str| if b { yes.to_string() } else { no.to_string() };
    match d {
        Difference::Environment { kept, dropped } => (env_word(*kept), env_word(*dropped)),
        Difference::ReadOnly { kept, dropped } => (yes_no(*kept, "Read only", "Read and write"), yes_no(*dropped, "Read only", "Read and write")),
        Difference::ConfirmCommits { kept, dropped } => {
            (yes_no(*kept, "Asks before commits", "Commits at once"), yes_no(*dropped, "Asks before commits", "Commits at once"))
        }
        Difference::AgentAccess { kept, dropped } => (access_word(*kept), access_word(*dropped)),
        Difference::Tls { kept, dropped } => (format!("{kept:?}"), format!("{dropped:?}")),
    }
}

fn access_word(a: AgentAccess) -> String {
    match a {
        AgentAccess::None => "No agent access",
        AgentAccess::ReadOnly => "Agents may read",
        AgentAccess::AskWrites => "Agents ask before writes",
        AgentAccess::ReadWrite => "Agents may write",
    }
    .into()
}

fn env_word(e: Option<Environment>) -> String {
    e.map(|e| e.label().to_string()).unwrap_or_else(|| "None".into())
}

// ---------------------------------------------------------------------------
// The sheet
// ---------------------------------------------------------------------------

pub struct MergeSheet {
    model: SheetModel,
    rename: Entity<InputState>,
    focus: FocusHandle,
}

impl Focusable for MergeSheet {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

/// Opens the sheet for the pair `kept` and `other` (Merge with {other}…, the
/// Start view notice's Compare…, ⌘K). A pair that is gone opens nothing.
pub fn open_sheet(kept: Uuid, other: Uuid, window: &mut Window, cx: &mut App) {
    let store = ProfileStore::global(cx);
    let open = store.read(cx).open_state(cx);
    let Some(mut model) = SheetModel::new(kept, other, store.read(cx), open) else { return };
    model.safety = model.default_safety();
    if let Some(ws) = crate::import_dbeaver::workspace_of(window, cx).and_then(|w| w.upgrade()) {
        let ws = ws.read(cx);
        let drop = model.dropped.id;
        model.dropped_tabs = ws.conn_tab_count(drop, cx);
        model.dropped_terminals = ws.terminals_of(drop).len();
    }
    let suggested = model.suggested_rename().unwrap_or_default();
    let view = cx.new(|cx| {
        let rename = cx.new(|cx| InputState::new(window, cx).default_value(suggested));
        MergeSheet { model, rename, focus: cx.focus_handle() }
    });
    let v = view.clone();
    window.open_sheet_at(gpui_kit::component::Placement::Right, cx, move |sheet, window, cx| {
        let footer = footer(&v, window, cx);
        sheet.size(px(SHEET_WIDTH)).resizable(false).title(title(cx)).footer(footer).child(v.clone())
    });
    view.read(cx).focus.clone().focus(window, cx);
}

fn title(cx: &App) -> AnyElement {
    div().text_base().font_weight(FontWeight::SEMIBOLD).text_color(cx.theme().foreground).child("Same database saved twice").into_any_element()
}

fn footer(view: &Entity<MergeSheet>, _: &mut Window, cx: &mut App) -> AnyElement {
    let this = view.read(cx);
    let waiting = this.model.is_waiting();
    let v = view.clone();
    h_flex()
        .w_full()
        .gap_2()
        .child(div().flex_1())
        .child(Button::new("merge-cancel").outline().label("Cancel").on_click(|_, window, cx| window.close_sheet(cx)))
        .child(
            Button::new("merge-primary")
                .primary()
                .label(this.model.primary_label())
                .disabled(waiting)
                .on_click(move |_, window, cx| v.update(cx, |this, cx| this.confirm(window, cx))),
        )
        .into_any_element()
}

impl MergeSheet {
    fn set(&mut self, f: impl FnOnce(&mut SheetModel), cx: &mut Context<Self>) {
        f(&mut self.model);
        cx.notify();
    }

    /// The primary button (and ↵).
    fn confirm(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.is_waiting() {
            return;
        }
        let store = ProfileStore::global(cx);
        let (kept, dropped) = (self.model.kept.id, self.model.dropped.id);
        match self.model.path {
            SheetPath::Merge => {
                // The plan as of now: a tab may have opened since.
                let open = store.read(cx).open_state(cx);
                let Some(plan) = store.read(cx).plan_merge(kept, dropped, &open) else { return };
                if let MergePlan::Wait { .. } = plan {
                    self.model.plan = plan;
                    cx.notify();
                    return;
                }
                let choice = self.model.merge_choice();
                store.update(cx, |s, cx| s.merge(&plan, choice, false, cx));
            }
            SheetPath::Keep => {
                let env = self.model.env_choice();
                let name = self.rename.read(cx).value().trim().to_string();
                store.update(cx, |s, cx| {
                    s.keep_both(kept, dropped, env, cx);
                    if !name.is_empty()
                        && let Some(mut p) = s.profile(dropped).cloned()
                        && p.display_name() != name
                    {
                        p.name = name;
                        s.save(p, cx);
                    }
                });
            }
        }
        window.close_sheet(cx);
    }

    fn on_confirm(&mut self, _: &ConfirmMerge, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm(window, cx);
    }
}

impl Render for MergeSheet {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let m = &self.model;
        let mono = |s: String| div().font_family(theme.mono_font_family.clone()).text_xs().text_color(theme.foreground).child(s);
        let host = if m.kept.host.is_empty() { "localhost".to_string() } else { m.kept.host.clone() };
        let intro = h_flex()
            .flex_wrap()
            .gap_1()
            .text_sm()
            .text_color(theme.muted_foreground)
            .child("Both sign in to")
            .child(mono(m.kept.database.clone()))
            .child("as")
            .child(mono(m.kept.user.clone()))
            .child("on")
            .child(mono(format!("{host}:{}", m.kept.port)))
            .child(".");
        v_flex()
            .id("merge-sheet")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::on_confirm))
            .size_full()
            .overflow_y_scroll()
            .gap_3()
            .child(intro)
            .when_some(waiting_line(m, &theme), |c, w| c.child(w))
            .child(before_after(m, &theme))
            .when(m.asks_environment(), |c| c.child(self.render_environment(&theme, cx)))
            .child(self.render_paths(&theme, cx))
    }
}

/// A Wait plan says why, in place of the button doing anything.
fn waiting_line(m: &SheetModel, theme: &Theme) -> Option<AnyElement> {
    let MergePlan::Wait { reason } = &m.plan else { return None };
    Some(div().id("merge-waiting").text_sm().text_color(theme.warning).child(reason.text()).into_any_element())
}

/// Now → After: the two title-bar tabs as they are, and what the user
/// gets (the sheet's one bold element).
fn before_after(m: &SheetModel, theme: &Theme) -> AnyElement {
    let chip = |p: &ConnectionProfile, env: Option<Environment>| {
        h_flex()
            .gap_2()
            .px_3()
            .py_1p5()
            .border_r_1()
            .border_color(theme.border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(p.display_name()))
            .when_some(env, |c, e| {
                let color = if e == Environment::Production { theme.danger } else { theme.muted_foreground };
                c.child(div().text_xs().text_color(color).child(e.label()))
            })
            .into_any_element()
    };
    let strip = |chips: Vec<AnyElement>| {
        h_flex().rounded(theme.radius).border_1().border_color(theme.border).bg(theme.title_bar).overflow_hidden().children(chips)
    };
    let label = |t: &'static str| div().w(px(44.)).text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground).child(t);
    let env = if m.asks_environment() { m.environment } else { m.kept.environment };
    let after = match m.path {
        SheetPath::Merge => vec![chip(&m.kept, env)],
        SheetPath::Keep => vec![chip(&m.kept, env), chip(&m.dropped, env)],
    };
    v_flex()
        .id("merge-before-after")
        .gap_1p5()
        .child(h_flex().gap_2().child(label("Now")).child(strip(vec![chip(&m.kept, m.kept.environment), chip(&m.dropped, m.dropped.environment)])))
        .child(h_flex().gap_2().child(label("After")).child(strip(after)))
        .into_any_element()
}

impl MergeSheet {
    /// "Which environment is {db} on {host}?" with the two answers.
    fn render_environment(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let host = if m.kept.host.is_empty() { "localhost".to_string() } else { m.kept.host.clone() };
        let option = |ix: usize, p: &ConnectionProfile, cx: &mut Context<Self>| {
            let env = p.environment;
            let on = m.environment == env;
            let word_color = if env == Some(Environment::Production) { theme.danger } else { theme.foreground };
            h_flex()
                .id(("merge-env", ix))
                .flex_1()
                .gap_2()
                .px_3()
                .py_2()
                .rounded(theme.radius)
                .border_1()
                .border_color(if on { theme.primary } else { theme.border })
                .when(on, |c| c.bg(theme.primary.opacity(0.12)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.set(|m| m.environment = env, cx)))
                // QA D-D: the radio itself takes a press too.
                .child(
                    Radio::new(("merge-env-radio", ix))
                        .checked(on)
                        .accessibility_label(env_word(env))
                        .on_change(cx.listener(move |this, _: &bool, _, cx| this.set(|m| m.environment = env, cx))),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).text_color(word_color).child(env_word(env)))
                .child(div().text_xs().text_color(theme.muted_foreground).child(format!("as {} says", p.display_name())))
        };
        v_flex()
            .id("merge-environment")
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!("Which environment is {} on {host}?", m.kept.database)))
            .child(h_flex().gap_2().child(option(0, &m.kept, cx)).child(option(1, &m.dropped, cx)))
            .child(div().text_xs().text_color(theme.muted_foreground).child("Both copies will use it, whichever way you go below."))
            .into_any_element()
    }

    /// The two paths, as radio cards; only the picked one is open.
    fn render_paths(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let merge_on = m.path == SheetPath::Merge;
        let card = |id: &'static str, title: &'static str, on: bool, path: SheetPath, body: AnyElement, cx: &mut Context<Self>| {
            v_flex()
                .id(id)
                .gap_2()
                .p_3()
                .rounded(theme.radius)
                .border_1()
                .border_color(if on { theme.primary } else { theme.border })
                .when(on, |c| c.bg(theme.background))
                .child(
                    h_flex()
                        .id((id, 1usize))
                        .gap_2()
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| this.set(|m| m.path = path, cx)))
                        // QA D8: the radio itself takes a press (keyboard,
                        // accessibility), not only the row's click.
                        .child(
                            Radio::new((id, 2usize))
                                .checked(on)
                                .accessibility_label(title)
                                .on_change(cx.listener(move |this, _: &bool, _, cx| this.set(|m| m.path = path, cx))),
                        )
                        .child(div().font_weight(FontWeight::SEMIBOLD).child(title)),
                )
                .child(div().ml(px(22.)).child(body))
        };
        let merge_body = if merge_on {
            self.render_merge_body(theme, cx)
        } else {
            muted(format!("One connection with one safety setting; {}’s tabs move to {}.", m.dropped.display_name(), m.kept.display_name()), theme)
        };
        let keep_body = if merge_on {
            muted("Each keeps its own safety; both are labelled with the environment above, and a Production copy asks before commits.".into(), theme)
        } else {
            self.render_keep_body(theme)
        };
        v_flex()
            .id("merge-paths")
            .gap_2()
            .pt_3()
            .border_t_1()
            .border_color(theme.border)
            .child(card("merge-path-merge", "Merge into one connection", merge_on, SheetPath::Merge, merge_body, cx))
            .child(card("merge-path-keep", "Keep both as variants", !merge_on, SheetPath::Keep, keep_body, cx))
            .into_any_element()
    }

    fn render_merge_body(&self, theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let strict = m.stricter_side();
        let choice = |ix: usize, pick: SafetyPick, lead: String, text: String, cx: &mut Context<Self>| {
            let on = m.each.is_none() && m.safety == pick;
            let tagged = m.stricter_tag() == Some(pick);
            h_flex()
                .id(("merge-safety", ix))
                .gap_2()
                .px_3()
                .py_2()
                .when(ix > 0, |c| c.border_t_1().border_color(theme.border))
                .when(on, |c| c.bg(theme.primary.opacity(0.12)))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(
                        |m| {
                            m.safety = pick;
                            m.each = None;
                        },
                        cx,
                    )
                }))
                .items_start()
                // QA D-D: the radio itself takes a press too.
                .child(Radio::new(("merge-safety-radio", ix)).checked(on).accessibility_label(lead.clone()).on_change(cx.listener(
                    move |this, _: &bool, _, cx| {
                        this.set(
                            |m| {
                                m.safety = pick;
                                m.each = None;
                            },
                            cx,
                        )
                    },
                )))
                // QA D-C: a long summary wraps instead of running past the
                // sheet's edge.
                .child(
                    h_flex()
                        .flex_1()
                        .min_w_0()
                        .flex_wrap()
                        .gap_x_1()
                        .text_sm()
                        .text_color(if on { theme.foreground } else { theme.muted_foreground })
                        .child(div().flex_none().font_weight(FontWeight::MEDIUM).child(lead))
                        .child(div().min_w_0().child(text)),
                )
                .when(tagged, |c| c.child(div().flex_none().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme.primary).child("Stricter")))
        };
        // Last QA: both copies' safety is the same (the environment is the
        // question above): nothing to choose, so no radios; it says so.
        if m.same_safety() {
            let password = self.render_password(theme, cx);
            return v_flex()
                .gap_2()
                .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground).child("Safety"))
                .child(
                    div()
                        .id("merge-safety-same")
                        .test_support()
                        .text_sm()
                        .text_color(theme.muted_foreground)
                        .child(format!("Both have the same safety: {}.", safety_summary(&m.safety_of(&m.kept)).trim_end_matches('.'))),
                )
                .child(bullets(m.merge_lines(), theme))
                .children(password)
                .into_any_element();
        }
        let mut rows: Vec<AnyElement> = Vec::new();
        if strict.is_none() {
            rows.push(choice(rows.len(), SafetyPick::Stricter, "The stricter of each.".into(), safety_summary(&m.stricter()), cx).into_any_element());
        }
        rows.push(
            choice(rows.len(), SafetyPick::Kept, format!("{}’s.", m.kept.display_name()), safety_summary(&m.safety_of(&m.kept)), cx).into_any_element(),
        );
        rows.push(
            choice(rows.len(), SafetyPick::Dropped, format!("{}’s.", m.dropped.display_name()), safety_summary(&m.safety_of(&m.dropped)), cx)
                .into_any_element(),
        );
        let each = match &m.each {
            None => Button::new("merge-choose-each")
                .ghost()
                .xsmall()
                .label("Choose each setting…")
                .text_color(theme.primary)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set(
                        |m| {
                            let strict = m.stricter();
                            m.each = Some(
                                m.each_differences()
                                    .into_iter()
                                    .map(|d| {
                                        let use_dropped = match &d {
                                            Difference::ReadOnly { dropped, .. } => *dropped == strict.read_only,
                                            Difference::ConfirmCommits { dropped, .. } => *dropped == strict.confirm_commits,
                                            Difference::AgentAccess { dropped, .. } => *dropped == strict.access,
                                            Difference::Tls { .. } => strict.tls_from == m.dropped.id,
                                            Difference::Environment { .. } => false,
                                        };
                                        (d, use_dropped)
                                    })
                                    .collect(),
                            )
                        },
                        cx,
                    )
                }))
                .into_any_element(),
            Some(list) => self.render_each(list, theme, cx),
        };
        let password = self.render_password(theme, cx);
        v_flex()
            .gap_2()
            .child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(theme.muted_foreground).child("Safety"))
            .child(v_flex().id("merge-safety").rounded(theme.radius).border_1().border_color(theme.border).overflow_hidden().children(rows))
            .child(each)
            .child(bullets(m.merge_lines(), theme))
            .children(password)
            .into_any_element()
    }

    /// Which copy's password, when both sign in with different ones.
    fn render_password(&self, theme: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        let m = &self.model;
        m.asks_password().then(|| {
            let opt = |ix: usize, pick: PasswordPick, name: String, cx: &mut Context<Self>| {
                Radio::new(("merge-password", ix))
                    .label(format!("{name}’s"))
                    .checked(m.password_choice() == pick)
                    .on_click(cx.listener(move |this, _, _, cx| this.set(|m| m.password = pick, cx)))
            };
            h_flex()
                .id("merge-password")
                .gap_3()
                .text_sm()
                .child(div().text_xs().text_color(theme.muted_foreground).child("Password"))
                .child(opt(0, PasswordPick::Kept, m.kept.display_name(), cx))
                .child(opt(1, PasswordPick::Dropped, m.dropped.display_name(), cx))
                .child(div().text_xs().text_color(theme.muted_foreground).child("Both sign in."))
                .into_any_element()
        })
    }

    /// "Choose each setting…": one row per difference, each copy's value.
    fn render_each(&self, list: &[(Difference, bool)], theme: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let m = &self.model;
        let rows = list.iter().enumerate().map(|(ix, (d, use_dropped))| {
            let (a, b) = difference_values(d);
            let pick = |side: usize, text: String, on: bool, cx: &mut Context<Self>| {
                Radio::new(("merge-each", ix * 2 + side)).label(text).checked(on).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(
                        |m| {
                            if let Some(each) = &mut m.each {
                                each[ix].1 = side == 1;
                            }
                        },
                        cx,
                    )
                }))
            };
            h_flex()
                .gap_3()
                .text_sm()
                .child(div().w(px(120.)).text_xs().text_color(theme.muted_foreground).child(d.label()))
                .child(pick(0, format!("{a} ({})", m.kept.display_name()), !use_dropped, cx))
                .child(pick(1, format!("{b} ({})", m.dropped.display_name()), *use_dropped, cx))
        });
        v_flex().id("merge-each").gap_1p5().children(rows).into_any_element()
    }

    fn render_keep_body(&self, theme: &Theme) -> AnyElement {
        let m = &self.model;
        let rename = m.suggested_rename().map(|_| {
            v_flex()
                .gap_1()
                .child(
                    h_flex()
                        .gap_2()
                        .child(div().text_xs().text_color(theme.muted_foreground).child(format!("Rename {}", m.dropped.display_name())))
                        .child(div().w(px(200.)).child(Input::new(&self.rename).small())),
                )
                .child(div().text_xs().text_color(theme.muted_foreground).child("Suggested, so the two read apart in tabs."))
        });
        v_flex()
            .gap_2()
            .child(muted(m.keep_text(), theme))
            .children(rename)
            .child(bullets(m.keep_lines(), theme))
            .into_any_element()
    }
}

fn muted(text: String, theme: &Theme) -> AnyElement {
    div().text_sm().text_color(theme.muted_foreground).child(text).into_any_element()
}

fn bullets(lines: Vec<String>, theme: &Theme) -> AnyElement {
    v_flex()
        .id("merge-lines")
        .gap_0p5()
        .text_sm()
        .text_color(theme.foreground)
        .children(lines.into_iter().map(|l| h_flex().gap_2().items_start().child("•").child(div().flex_1().child(l))))
        .into_any_element()
}

// ---------------------------------------------------------------------------
// The toast
// ---------------------------------------------------------------------------

/// The one toast of an automatic pass (launch, scan, import): "Merged a
/// second copy of {name}", the dropped copy, and Undo. Nothing merged:
/// no toast.
pub fn toast_pass(window: &mut Window, cx: &mut App) {
    let Some(store) = ProfileStore::try_global(cx) else { return };
    let Some(pass) = store.update(cx, |s, _| s.take_pass()) else { return };
    if pass.merged.is_empty() {
        return;
    }
    let s = store.read(cx);
    // QA D5: each merge as its own record has it: the kept connection by
    // the name it had, the dropped copy by its own name or place.
    let names: Vec<(Uuid, String, String)> = pass
        .merged
        .iter()
        .filter_map(|(kept, dropped)| {
            let undo = s.undo_of_pair(*kept, *dropped)?;
            let name = undo.kept_before.display_name();
            let theirs = undo.dropped_description_beside(&name);
            Some((*kept, name, theirs))
        })
        .collect();
    let Some(text) = toast_text(&names) else { return };
    let kept: Vec<Uuid> = names.iter().map(|(k, _, _)| *k).collect();
    let note = Notification::new()
        .id::<MergeToast>()
        .title(SharedString::from(text.0))
        .message(SharedString::from(text.1))
        .with_type(NotificationType::Success)
        // Clear of the title bar and the Start view's header buttons.
        .placement(gpui_kit::Anchor::BottomRight)
        .action(move |_, _, cx| {
            let kept = kept.clone();
            Button::new("merge-undo").outline().small().label("Undo").on_click(cx.listener(move |this, _, window, cx| {
                let store = ProfileStore::global(cx);
                let mut not_undone = Vec::new();
                for k in &kept {
                    // QA D-B: one undone since (the row menu) is done, not
                    // "edited".
                    if store.read(cx).undo_for(*k).is_none() {
                        continue;
                    }
                    if !store.update(cx, |s, cx| s.undo_merge_of(*k, cx)) {
                        not_undone.extend(store.read(cx).profile(*k).map(|p| p.display_name()));
                    }
                }
                this.dismiss(window, cx);
                say_not_undone(&not_undone, window, cx);
            }))
        });
    window.push_notification(note, cx);
}

/// The "Merged…" toast's id: a merge undone elsewhere (the row menu)
/// takes the toast away with it (QA D-B).
pub struct MergeToast;

/// Takes the "Merged…" toast away, if it is up.
pub fn dismiss_toast(window: &mut Window, cx: &mut App) {
    window.remove_notification::<MergeToast>(cx);
}

/// QA D1: an Undo that can't run says so, never nothing: the connection
/// was edited since the merge (or deleted), and undoing would lose that.
pub fn say_not_undone(names: &[String], window: &mut Window, cx: &mut App) {
    if names.is_empty() {
        return;
    }
    let note = Notification::new()
        .title(SharedString::from(format!("Couldn’t undo the merge into {}", names.join(", "))))
        .message(SharedString::from("It was edited since the merge, and undoing would lose that edit. Both copies stay merged."))
        .with_type(NotificationType::Warning)
        .placement(gpui_kit::Anchor::BottomRight);
    window.push_notification(note, cx);
}

/// The toast's title and line for the merges (kept id, kept name, dropped
/// description).
pub fn toast_text(merged: &[(Uuid, String, String)]) -> Option<(String, String)> {
    match merged {
        [] => None,
        [(_, name, dropped)] => Some((
            format!("Merged a second copy of {name}"),
            format!("{dropped} was the same database and user; they are one connection now. Undo keeps both."),
        )),
        many => Some((
            format!("Merged {} second copies", many.len()),
            many.iter().map(|(_, name, dropped)| format!("{dropped} into {name}")).collect::<Vec<_>>().join("; ") + ".",
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use jnana_db::Engine;

    fn profile(name: &str) -> ConnectionProfile {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = name.into();
        p.host = "db.example.internal".into();
        p.database = "ledger".into();
        p.user = "app_ledger".into();
        p
    }

    fn model(kept: ConnectionProfile, dropped: ConnectionProfile) -> SheetModel {
        let open = OpenState::default();
        let strict = merge::stricter(&kept, &dropped, &open);
        let environment = (kept.environment != dropped.environment).then_some(strict.environment).flatten();
        let mut m = SheetModel {
            plan: MergePlan::Ask { keep: kept.id, drop: dropped.id, differences: Vec::new(), password: PasswordPick::Kept },
            password: merge::password_pick(&kept, &dropped),
            kept,
            dropped,
            open,
            path: SheetPath::Merge,
            environment,
            safety: SafetyPick::Stricter,
            each: None,
            dropped_tabs: 2,
            dropped_terminals: 1,
        };
        m.safety = m.default_safety();
        m
    }

    #[test]
    fn the_environment_question_shows_only_when_the_labels_differ() {
        let mut a = profile("Ledger");
        let mut b = profile("Ledger dev");
        assert!(!model(a.clone(), b.clone()).asks_environment());
        a.environment = Some(Environment::Production);
        b.environment = Some(Environment::Development);
        let m = model(a, b);
        assert!(m.asks_environment());
        assert_eq!(m.environment, Some(Environment::Production), "the stricter answer first");
    }

    #[test]
    fn the_stricter_copy_is_the_default_and_tagged() {
        let mut a = profile("Ledger");
        a.read_only = true;
        a.confirm_commits = true;
        let b = profile("Ledger dev");
        let m = model(a, b);
        assert_eq!(m.stricter_side(), Some(SafetyPick::Kept));
        assert_eq!(m.safety, SafetyPick::Kept);
        assert!(m.chosen_safety().read_only);
        assert!(m.turns_read_only());
        assert_eq!(m.merge_lines()[0], "Ledger dev’s 2 open tabs and its terminal move to Ledger and become read only.");
        assert_eq!(m.stricter_tag(), Some(SafetyPick::Kept));
    }

    /// QA 5: one terminal "moves"; the same safety on both has no tag.
    #[test]
    fn one_terminal_moves_and_equal_safety_has_no_stricter_tag() {
        let mut m = model(profile("Shop"), profile("Shop D copy"));
        m.dropped_tabs = 0;
        m.dropped_terminals = 1;
        assert_eq!(m.merge_lines()[0], "Shop D copy’s terminal moves to Shop.");
        assert_eq!(m.stricter_tag(), None);
    }

    #[test]
    fn mixed_safety_offers_the_stricter_of_each() {
        let mut a = profile("Ledger");
        a.read_only = true;
        let mut b = profile("Ledger dev");
        b.confirm_commits = true;
        let m = model(a, b);
        assert_eq!(m.stricter_side(), None);
        assert_eq!(m.safety, SafetyPick::Stricter);
        let s = m.chosen_safety();
        assert!(s.read_only && s.confirm_commits);
    }

    #[test]
    fn the_password_picker_shows_only_when_both_sign_in() {
        let a = profile("Ledger");
        let b = profile("Ledger dev");
        let m = model(a.clone(), b.clone());
        assert_eq!(m.asks_password(), merge::password_pick(&a, &b) == PasswordPick::Ask);
        assert_ne!(m.password_choice(), PasswordPick::Ask, "an unanswered picker keeps a real pick");
    }

    #[test]
    fn the_after_tabs_follow_the_path() {
        let mut a = profile("Ledger");
        a.environment = Some(Environment::Production);
        let mut b = profile("Ledger dev");
        b.environment = Some(Environment::Development);
        let mut m = model(a, b);
        assert_eq!(m.primary_label(), "Merge into Ledger");
        m.path = SheetPath::Keep;
        assert_eq!(m.primary_label(), "Keep both as variants");
        assert_eq!(m.env_choice(), EnvChoice::Both(Some(Environment::Production)));
        assert!(m.keep_text().contains("Ledger dev becomes Production"));
        assert_eq!(m.keep_lines().last().map(String::as_str), Some("Jnana remembers the pair and won’t ask about it again."));
    }

    #[test]
    fn the_toast_names_the_copy() {
        let id = Uuid::new_v4();
        let (title, line) = toast_text(&[(id, "Local Oracle".into(), "APP@localhost/FREEPDB1, found in SQL Developer".into())]).expect("a toast");
        assert_eq!(title, "Merged a second copy of Local Oracle");
        assert!(line.starts_with("APP@localhost/FREEPDB1, found in SQL Developer was the same database and user;"), "{line}");
        assert!(line.ends_with("Undo keeps both."), "{line}");
        assert!(toast_text(&[]).is_none());
    }
}
