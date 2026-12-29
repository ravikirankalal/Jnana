//! Preferences (⌘; and ⌘,): General, Editor, Results, History, Terminal, Agents, Scripts, Keyboard shortcuts, About.

#[cfg(unix)]
mod agents;
mod always_allow;
mod history;
mod names;
mod suggestions;
mod terminal;
mod privacy;
mod updates;

use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    form::{Field, Form},
    h_flex,
    input::{InputEvent, InputState, NumberInput},
    kbd::Kbd,
    list::ListItem,
    radio::{Radio, RadioGroup},
    switch::Switch,
    v_flex,
};
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render, SharedString,
    InteractiveElement as _, StatefulInteractiveElement as _, Styled as _, Subscription, Window, div, prelude::FluentBuilder as _, rems,
};
use jnana_db::{ThemeMode, fmt, store::PasswordStorage};
use gpui_kit::AsKeystroke as _;
use gpui_kit::base::TestSupportExt as _;
use jnana_ui::system::{Keycap, SectionHeader};
use jnana_ui::{AppPrefs, actions::shortcut_reference};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Section {
    General,
    Editor,
    Results,
    History,
    Terminal,
    #[cfg(unix)]
    Agents,
    Scripts,
    Shortcuts,
    About,
}

const SECTIONS: &[(Section, &str)] = &[
    (Section::General, "General"),
    (Section::Editor, "Editor"),
    (Section::Results, "Results"),
    (Section::History, "History"),
    (Section::Terminal, "Terminal"),
    #[cfg(unix)]
    (Section::Agents, "Agents"),
    (Section::Scripts, "Scripts"),
    (Section::Shortcuts, "Keyboard shortcuts"),
    (Section::About, "About"),
];

struct PreferencesView {
    section: Section,
    row_limit: Entity<InputState>,
    font_size: Entity<InputState>,
    /// Preferences › Agents › Terminals per agent per connection (14k).
    agent_terminals: Entity<InputState>,
    /// Preferences › History (phase 7).
    history: Entity<history::HistoryPane>,
    /// Preferences › Terminal (phase 6, decision 14).
    terminal: Entity<terminal::TerminalPane>,
    /// The dialog's own focus: where the keyboard stays when a focused
    /// field goes away (switching section), so it never falls to the tab
    /// behind (the user, 15 Dec).
    focus: gpui_kit::FocusHandle,
    _subscriptions: Vec<Subscription>,
}

/// The Preferences open last; it is open while its view lives (the dialog
/// holds it).
struct PreferencesOpen(gpui_kit::WeakEntity<PreferencesView>);

impl gpui_kit::Global for PreferencesOpen {}

/// Preferences is open (the user's rule: no agent action starts until it
/// closes).
pub(crate) fn preferences_open(cx: &App) -> bool {
    cx.try_global::<PreferencesOpen>().is_some_and(|p| p.0.upgrade().is_some())
}

pub fn open_preferences(window: &mut Window, cx: &mut App) {
    open_at(Section::Shortcuts, window, cx);
}

/// Preferences opened at Agents (Always allow: the chips' "Preferences ›
/// Agents…").
pub fn open_agent_preferences(window: &mut Window, cx: &mut App) {
    open_at(Section::Agents, window, cx);
}

/// Preferences opened at About (the title bar's mark opens it).
pub fn open_about(window: &mut Window, cx: &mut App) {
    open_at(Section::About, window, cx);
}

/// Preferences opened at Terminal, on the engine of the connection in
/// front (the palette's Terminal defaults command).
pub fn open_terminal_preferences(window: &mut Window, cx: &mut App) {
    open_at(Section::Terminal, window, cx);
}

/// Preferences opened at Terminal on `engine`'s tab (a terminal's settings
/// sheet: "Defaults: Preferences › Terminal").
pub fn open_terminal_preferences_for(engine: jnana_db::Engine, window: &mut Window, cx: &mut App) {
    let view = open_at(Section::Terminal, window, cx);
    let pane = view.read(cx).terminal.clone();
    pane.update(cx, |pane, cx| pane.select_engine(engine, window, cx));
}

fn open_at(section: Section, window: &mut Window, cx: &mut App) -> Entity<PreferencesView> {
    let view = cx.new(|cx| {
        let mut view = PreferencesView::new(window, cx);
        view.section = section;
        view
    });
    // While it is open no agent action starts (Workspace::user_is_deciding).
    cx.set_global(PreferencesOpen(view.downgrade()));
    let dialog_view = view.clone();
    // 940×712 as the phase 6 and 7 canvases draw it (Terminal's four-column
    // table needs the width), at Jnana's 15px rem, centred on the scrim; a
    // short window keeps a margin.
    let width = rems(62.5).to_pixels(window.rem_size());
    window.open_dialog(cx, move |dialog, _, _| dialog.w(width).p_0().centered().close_button(false).child(dialog_view.clone()));
    view
}

impl PreferencesView {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let prefs = AppPrefs::global(cx).prefs().clone();
        let row_limit = cx.new(|cx| InputState::new(window, cx).default_value(prefs.row_limit.to_string()));
        // Half steps: SQL's size is 12.5 px unless changed.
        let font_size = cx.new(|cx| InputState::new(window, cx).default_value(format!("{}", prefs.editor_font_size)).step(0.5).min(8.).max(32.));
        let range = jnana_db::AgentPrefs::TERMINALS_PER_CONNECTION;
        let agent_terminals = cx.new(|cx| {
            InputState::new(window, cx)
                .min(f64::from(*range.start()))
                .max(f64::from(*range.end()))
                .step(1.)
                .default_value(prefs.agents.terminals_per_connection().to_string())
        });
        let subscriptions = vec![
            // About's Updates group follows the updater.
            cx.observe(&crate::update::updater(cx), |_, _, cx| cx.notify()),
            // And its Privacy group the reporting state.
            cx.observe(&crate::reporting::reporting(cx), |_, _, cx| cx.notify()),
            cx.subscribe(&agent_terminals, |_, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(n) = state.read(cx).value().trim().parse::<u8>()
                    && jnana_db::AgentPrefs::TERMINALS_PER_CONNECTION.contains(&n)
                {
                    AppPrefs::update(cx, move |p| p.agents.max_terminals_per_connection = n);
                }
            }),
            cx.subscribe(&row_limit, |_, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(n) = state.read(cx).value().replace([',', '_', ' '], "").parse::<usize>()
                    && n > 0
                {
                    AppPrefs::update(cx, |p| p.row_limit = n);
                }
            }),
            cx.subscribe(&font_size, |_, state, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change)
                    && let Ok(n) = state.read(cx).value().trim().parse::<f32>()
                    && (8.0..=32.0).contains(&n)
                {
                    AppPrefs::update(cx, |p| p.editor_font_size = n);
                }
            }),
        ];
        let history = cx.new(|cx| history::HistoryPane::new(window, cx));
        let terminal = cx.new(|cx| terminal::TerminalPane::new(window, cx));
        Self { section: Section::Shortcuts, row_limit, font_size, agent_terminals, history, terminal, focus: cx.focus_handle(), _subscriptions: subscriptions }
    }

    fn render_nav(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .w(rems(12.5))
            .flex_none()
            .gap_1()
            .p_3()
            .bg(cx.theme().sidebar)
            .border_r_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .px_2()
                    .pb_2()
                    .text_sm()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child("Preferences"),
            )
            .children(SECTIONS.iter().map(|(section, label)| {
                let section = *section;
                ListItem::new(SharedString::from(format!("pref-{label}")))
                    .rounded(cx.theme().radius)
                    .px_2()
                    .text_sm()
                    .selected(self.section == section)
                    .child(*label)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.section = section;
                        // Run 6: the dialog takes the keyboard now, before
                        // the focused field of the old section goes away, so
                        // no frame is left with nothing (or the editor
                        // behind) focused and a key typed at once stays here.
                        this.focus.focus(window, cx);
                        cx.notify();
                    }))
            }))
    }

    fn heading(text: &'static str) -> impl IntoElement {
        SectionHeader::new(format!("prefs-{}", text.to_lowercase().replace(' ', "-")), text).large()
    }

    fn render_general(&self, cx: &mut Context<Self>) -> AnyElement {
        let prefs = AppPrefs::global(cx);
        let theme_ix = match prefs.prefs().theme {
            ThemeMode::System => 0,
            ThemeMode::Light => 1,
            ThemeMode::Dark => 2,
        };
        let show_internal = prefs.is_show_internal();
        let confirm = prefs.is_confirm_unsafe_dml();
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_5()
            .child(Self::heading("General"))
            .child(
                Form::new()
                    .child(
                        Field::new()
                            .label("Row limit")
                            .description(
                                "Jnana stops fetching here and asks the server to cancel the rest, so a big SELECT never floods memory.",
                            )
                            .child(div().id("pref-row-limit").test_support().w(rems(10.)).child(NumberInput::new(&self.row_limit))),
                    )
                    .child(
                        Field::new().label("Appearance").child(
                            RadioGroup::horizontal("appearance")
                                .selected_index(Some(theme_ix))
                                .on_change(cx.listener(|_, ix: &usize, window, cx| {
                                    let mode = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark][*ix];
                                    AppPrefs::update(cx, |p| p.theme = mode);
                                    jnana_ui::apply_theme_mode(mode, Some(window), cx);
                                }))
                                .children(["System", "Light", "Dark"]),
                        ),
                    )
                    .child(
                        Field::new().label_indent(false).child(
                            Checkbox::new("show-internal")
                                .label("Show statements Jnana runs for itself in Activity")
                                .checked(show_internal)
                                .on_change(|v: &bool, _, cx| AppPrefs::update(cx, |p| p.show_internal_activity = *v)),
                        ),
                    )
                    .child(
                        Field::new().label_indent(false).child(
                            Checkbox::new("confirm-dml")
                                .label("Ask before running UPDATE or DELETE without WHERE")
                                .checked(confirm)
                                .on_change(|v: &bool, _, cx| AppPrefs::update(cx, |p| p.confirm_unbounded_writes = *v)),
                        ),
                    )
                    // 14l: board EntryPoints, Preferences › General.
                    .child(
                        Field::new()
                            .label("Reopen a connection\u{2019}s tabs")
                            .description("Opening a connection brings back the tabs it had when it closed.")
                            .child(
                                Switch::new("reopen-tabs")
                                    .checked(prefs.prefs().reopen_tabs)
                                    .accessibility_label("Reopen a connection\u{2019}s tabs")
                                    .on_change(|v: &bool, _, cx| {
                                        let on = *v;
                                        AppPrefs::update(cx, move |p| p.reopen_tabs = on)
                                    }),
                            ),
                    ),
            )
            .child(div().text_xs().text_color(muted).children(prefs.load_error().map(String::from)))
            .into_any_element()
    }

    fn render_editor(&self, window: &Window, cx: &App) -> AnyElement {
        v_flex()
            .gap_5()
            .child(Self::heading("Editor"))
            .child(Form::new().child(
                Field::new()
                    .label("Font size")
                    .description("Size of SQL everywhere: the editors, the Terminal, Activity and a table's query.")
                    .child(div().w(rems(10.)).child(NumberInput::new(&self.font_size))),
            ))
            // Phase 13: Suggestions (board Prefs).
            .child(suggestions::render(cx))
            // Phase 12: Query names (board Prefs).
            .child(names::render(window, cx))
            .into_any_element()
    }

    fn render_results(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = cx.theme().muted_foreground;
        v_flex()
            .gap_3()
            .child(Self::heading("Results"))
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("NULL is shown in italics, distinct from an empty string. Numbers are right-aligned."),
            )
            .child(
                Field::new().label_indent(false).child(
                    Checkbox::new("show-column-types")
                        .label("Show column types in result headers")
                        .checked(AppPrefs::global(cx).is_show_column_types())
                        .on_change(|v: &bool, _, cx| AppPrefs::update(cx, |p| p.show_column_types = *v)),
                ),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("When hidden, hover a column’s name to see its type."),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(muted)
                    .child("The row limit is under General."),
            )
            .into_any_element()
    }

    /// Where a new script is saved, and the Jnana folder's root.
    fn render_scripts(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let mode = crate::scripts::save_new_mode(cx);
        let root = crate::scripts::jnana_root(cx);
        let root_label = jnana_scripts::display_path(&root);
        let hint = |text: String| div().text_xs().text_color(theme.muted_foreground).child(text);
        let choice = |id: &'static str, checked: bool, label: &'static str, mode: crate::scripts::SaveNewMode| {
            Radio::new(id)
                .label(label)
                .checked(checked)
                .on_click(move |_, _, cx| crate::scripts::set_save_new_mode(mode, cx))
        };
        v_flex()
            .gap_5()
            .child(
                v_flex()
                    .gap_1()
                    .child(Self::heading("Scripts"))
                    .child(div().text_sm().text_color(theme.muted_foreground).child("Scripts save automatically as you edit.")),
            )
            .child(
                v_flex()
                    .gap_2p5()
                    .child(div().text_xs().font_weight(gpui_kit::FontWeight::MEDIUM).child("When saving a new script"))
                    .child(
                        v_flex()
                            .gap_0p5()
                            .child(choice(
                                "save-new-jnana",
                                mode == crate::scripts::SaveNewMode::JnanaFolder,
                                "Save to the Jnana folder",
                                crate::scripts::SaveNewMode::JnanaFolder,
                            ))
                            .child(div().pl(rems(1.5)).child(hint(format!("{root_label}/<connection>, named after the tab")))),
                    )
                    .child(choice(
                        "save-new-ask",
                        mode == crate::scripts::SaveNewMode::Ask,
                        "Ask where to save",
                        crate::scripts::SaveNewMode::Ask,
                    ))
                    .child(
                        h_flex()
                            .flex_wrap()
                            .gap_x_1()
                            .items_baseline()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .child(jnana_ui::Shortcut::new(Box::new(jnana_ui::actions::SaveScriptAs), None).plain())
                            .child("always asks.")
                            .child(hint(
                                "Table tabs always save as <database>/<schema>/<table>.sql in the Jnana folder.".into(),
                            )),
                    ),
            )
            .child(
                v_flex()
                    .gap_1p5()
                    .child(div().text_xs().font_weight(gpui_kit::FontWeight::MEDIUM).child("Jnana folder"))
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                div()
                                    .id("pref-jnana-root")
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .font_family(theme.mono_font_family.clone())
                                    .child(root_label),
                            )
                            .child(Button::new("pref-jnana-root-change").small().label("Change…").on_click(cx.listener(
                                |_, _, window, cx| {
                                    let picked = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                                        files: false,
                                        directories: true,
                                        multiple: false,
                                        prompt: Some("Choose".into()),
                                    });
                                    cx.spawn_in(window, async move |this, cx| {
                                        let Some(mut paths) = picked.await.ok().and_then(Result::ok).flatten() else {
                                            return;
                                        };
                                        let Some(root) = paths.pop() else { return };
                                        _ = this.update(cx, |_, cx| {
                                            crate::scripts::set_jnana_root(root, cx);
                                            cx.notify();
                                        });
                                    })
                                    .detach();
                                },
                            ))),
                    )
                    .child(hint("Each connection keeps its scripts in a folder of its own here.".into())),
            )
            .into_any_element()
    }

    fn render_shortcuts(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let border = cx.theme().border;
        v_flex()
            .gap_3()
            .child(Self::heading("Keyboard shortcuts"))
            // Each row and each cap in it has an id of its own: a keycap's
            // accessibility id comes from its keys, and two rows share keys.
            .child(v_flex().children(shortcuts().into_iter().enumerate().map(|(ix, (label, action, context))| {
                let keys = all_bindings(action.as_ref(), context, window, cx).into_iter().enumerate();
                h_flex()
                    .id(("pref-shortcut", ix))
                    .py_1p5()
                    .border_b_1()
                    .border_color(border)
                    .justify_between()
                    .child(div().text_sm().child(label))
                    .child(h_flex().gap_2().children(keys.map(|(n, cap)| div().id(("pref-shortcut-cap", n)).child(cap))))
            })))
            .into_any_element()
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let store = AppPrefs::global(cx).store().cloned();
        let commit = env!("JNANA_GIT_COMMIT");
        let version = if commit.is_empty() {
            format!("Jnana {}", env!("CARGO_PKG_VERSION"))
        } else {
            format!("Jnana {} ({commit})", env!("CARGO_PKG_VERSION"))
        };
        let profiles = jnana_connections::ProfileStore::global(cx).read(cx);
        // The keychain refused: say why, and offer Try again (it asks again).
        let refused = profiles.keychain_error();
        let keychain_failed = refused.is_some();
        let passwords = match profiles.password_storage() {
            _ if profiles.is_loading() => "Loading from the keychain…".to_string(),
            Some(PasswordStorage::File) if keychain_failed => profiles.load_error().unwrap_or_default().to_string(),
            _ if keychain_failed => format!(
                "Kept until you quit Jnana, never written to a file: {}",
                refused.unwrap_or_default()
            ),
            Some(PasswordStorage::ThisRun) => "Kept until you quit Jnana, never written to a file".to_string(),
            Some(PasswordStorage::Keychain) => format!("In {}", PasswordStorage::Keychain.label()),
            Some(PasswordStorage::File) => "In the connections file, readable only by your user".to_string(),
            None => "Not saved: the settings folder is unavailable".to_string(),
        };
        let history = match (&store, jnana_connections::StatementLog::global(cx).read(cx).history()) {
            (Some(store), Some(history)) => format!(
                "{} · {} statements",
                store.history_path().display(),
                fmt::count(history.len() as u64)
            ),
            _ => "Unavailable".to_string(),
        };
        let dir = store.as_ref().map(|s| s.dir().to_path_buf());
        let row = |label: &'static str, value: String| {
            v_flex()
                .gap_0p5()
                .child(div().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child(label))
                .child(div().text_sm().text_color(theme.muted_foreground).child(value))
        };
        let mono_row = |label: &'static str, value: String| {
            v_flex()
                .gap_0p5()
                .child(div().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child(label))
                .child(
                    div()
                        .text_xs()
                        .font_family(theme.mono_font_family.clone())
                        .text_color(theme.muted_foreground)
                        .child(value),
                )
        };
        v_flex()
            .gap_5()
            .child(
                v_flex()
                    .gap_1()
                    .child(div().pb_3().child(jnana_ui::BrandMark::new("about-mark", gpui_kit::px(48.))))
                    .child(Self::heading("About"))
                    .child(div().text_sm().child(version))
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.muted_foreground)
                            .child("ज्ञान, “knowledge”. A SQL client for PostgreSQL, MySQL and Oracle."),
                    ),
            )
            .child(updates::render(cx))
            .child(privacy::render(cx))
            .child(
                v_flex()
                    .gap_3()
                    .child(SectionHeader::new("prefs-data-lives", "Where your data lives").large())
                    .child(mono_row(
                        "Settings and connections",
                        dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "Unavailable".into()),
                    ))
                    .child(row("Passwords", passwords))
                    .when(keychain_failed, |this| {
                        this.child(
                            h_flex().child(
                                Button::new("retry-keychain")
                                    .small()
                                    .label("Try again")
                                    .on_click(|_, _, cx| {
                                        jnana_connections::ProfileStore::global(cx).update(cx, |s, cx| {
                                            s.retry_keychain(cx);
                                        })
                                    }),
                            ),
                        )
                    })
                    .child(mono_row("History", history))
                    .children(dir.map(|dir| {
                        h_flex().child(
                            Button::new("show-in-folder")
                                .small()
                                .label(jnana_ui::reveal_label())
                                .on_click(move |_, _, cx| cx.reveal_path(&dir)),
                        )
                    })),
            )
            .into_any_element()
    }
}

impl Render for PreferencesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let content = match self.section {
            Section::General => self.render_general(cx),
            Section::Editor => self.render_editor(window, cx),
            Section::Results => self.render_results(cx),
            Section::History => self.history.clone().into_any_element(),
            Section::Terminal => self.terminal.clone().into_any_element(),
            #[cfg(unix)]
            Section::Agents => agents::render(&self.agent_terminals, cx),
            Section::Scripts => self.render_scripts(cx),
            Section::Shortcuts => self.render_shortcuts(window, cx),
            Section::About => self.render_about(cx),
        };
        // 712 px tall as drawn, less in a short window.
        let height = rems(47.5).to_pixels(window.rem_size()).min(window.viewport_size().height * 0.85);
        // A focused field that went away (another section) leaves nothing
        // focused: the dialog keeps the keyboard.
        if window.focused(cx).is_none() {
            let focus = self.focus.clone();
            cx.defer_in(window, move |_, window, cx| {
                if window.focused(cx).is_none() {
                    focus.focus(window, cx);
                }
            });
        }
        h_flex()
            .id("preferences-view")
            .track_focus(&self.focus)
            .items_stretch()
            .h(height)
            .child(self.render_nav(cx))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().id("pref-content").flex_1().min_h_0().p_5().overflow_y_scroll().child(content))
                    .child(
                        h_flex().justify_end().p_3().child(
                            Button::new("pref-done").primary().small().label("Done").on_click(|_, window, cx| {
                                window.close_dialog(cx)
                            }),
                        ),
                    ),
            )
    }
}

/// Keyboard shortcuts as Preferences lists them: [`shortcut_reference`],
/// with New terminal (⌃`) after New query tab and the terminal's own keys
/// before Quit. Their actions live in the terminal crate, which `jnana_ui`
/// can't name (terminal discovery, A).
fn shortcuts() -> Vec<(&'static str, Box<dyn gpui_kit::Action>, Option<&'static str>)> {
    let mut all = shortcut_reference();
    let at = all.iter().position(|(label, ..)| *label == "New query tab").map_or(all.len(), |i| i + 1);
    all.insert(at, (crate::workspace::NEW_TERMINAL, Box::new(jnana_terminal::OpenTerminal), None));
    let at = all.iter().position(|(label, ..)| *label == "Quit").unwrap_or(all.len());
    all.splice(at..at, terminal_shortcuts());
    all
}

/// The keys that work in a terminal tab (`jnana_terminal::init` binds them).
fn terminal_shortcuts() -> Vec<(&'static str, Box<dyn gpui_kit::Action>, Option<&'static str>)> {
    use jnana_terminal as t;
    let (tab, prompt) = (Some(t::CONTEXT), Some(t::PROMPT_KEYS));
    vec![
        ("Run the prompt (terminal)", Box::new(t::Submit), prompt),
        ("New line in the prompt (terminal)", Box::new(t::NewLine), prompt),
        ("Complete (terminal)", Box::new(t::Complete), prompt),
        ("Earlier statement (terminal)", Box::new(t::HistoryUp), prompt),
        ("Later statement (terminal)", Box::new(t::HistoryDown), prompt),
        ("Search history (terminal)", Box::new(t::SearchHistory), tab),
        ("Show suggestions (terminal)", Box::new(t::SuggestOpen), prompt),
        ("Take the suggestion at the line’s end (terminal)", Box::new(t::SuggestRight), prompt),
        ("Take the whole suggestion (terminal)", Box::new(t::SuggestTakeAll), prompt),
        ("Cancel or clear (terminal)", Box::new(t::Interrupt), tab),
        ("Previous block (terminal)", Box::new(t::PrevBlock), tab),
        ("Next block (terminal)", Box::new(t::NextBlock), tab),
        ("Block menu (terminal)", Box::new(t::OpenBlockMenu), tab),
        ("Copy block (terminal)", Box::new(t::CopyBlock), tab),
        ("Clear terminal", Box::new(t::ClearBlocks), tab),
        ("Open a block’s result (Activity)", Box::new(t::OpenBlockResult), Some(jnana_ui::actions::RESULTS_CONTEXT)),
    ]
}

/// Every key binding of `action` visible in `context`, as keycaps.
///
/// Resolved against `context` alone, not the dialog's own focus path, so a
/// binding scoped to a query tab still shows while Preferences has focus.
fn all_bindings(action: &dyn gpui_kit::Action, context: Option<&str>, window: &Window, cx: &App) -> Vec<Keycap> {
    let keycap = |binding: &gpui_kit::KeyBinding| binding.keystrokes().first().map(|k| Keycap::text(Kbd::format(k.as_keystroke())));
    // A context inside another ("TerminalPrompt > Input") can't be asked for
    // by one name; such actions are bound there alone.
    if context.is_some_and(|c| c.contains('>')) {
        return cx.key_bindings().borrow().bindings_for_action(action).rev().filter_map(keycap).collect();
    }
    let context = context.and_then(|c| gpui_kit::KeyContext::parse(c).ok()).unwrap_or_default();
    window.bindings_for_action_in_context(action, context).iter().rev().filter_map(keycap).collect()
}


#[cfg(test)]
mod tests {
    use super::*;

    /// Terminal discovery, A: Keyboard shortcuts lists New terminal (⌃`)
    /// right after New query tab.
    #[test]
    fn shortcuts_list_new_terminal_after_new_query_tab() {
        let all = shortcuts();
        let at = all.iter().position(|(label, ..)| *label == "New query tab").expect("New query tab is listed");
        assert_eq!(all[at + 1].0, "New terminal");
        assert_eq!(all[at + 1].1.name(), gpui_kit::Action::name(&jnana_terminal::OpenTerminal));
        assert_eq!(all.len(), shortcut_reference().len() + 1 + terminal_shortcuts().len());
    }

    /// The keys a user looks for in the list: the window's, the editor's
    /// search, the panel's filter and the terminal's.
    #[test]
    fn shortcuts_list_the_window_the_searches_and_the_terminal() {
        let labels: Vec<&str> = shortcuts().iter().map(|(label, ..)| *label).collect();
        for label in ["Close window", "Find in SQL", "Filter panel", "Run the prompt (terminal)", "Search history (terminal)", "Block menu (terminal)"] {
            assert!(labels.contains(&label), "{label} is listed: {labels:?}");
        }
    }
}
