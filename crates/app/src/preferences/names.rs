//! Preferences › Editor › Query names (Phase 12, board Prefs).

use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Sizable as _, WindowExt as _,
    button::Button,
    h_flex,
    switch::Switch,
    v_flex,
};
use gpui_kit::{AnyElement, App, Focusable as _, IntoElement, ParentElement as _, SharedString, Styled as _, Window, div, prelude::FluentBuilder as _};
use jnana_db::Preferences;
use jnana_ui::AppPrefs;

/// One switch row: its id, title, description, and the preference it sets.
pub(crate) struct NameSwitch {
    pub id: &'static str,
    pub title: &'static str,
    pub description: &'static str,
    pub get: fn(&AppPrefs) -> bool,
    pub set: fn(&mut Preferences, bool),
}

/// The four switches, in the board's order and copy.
pub(crate) const SWITCHES: [NameSwitch; 4] = [
    NameSwitch {
        id: "names-on-run",
        title: "Name queries when you run them",
        description: "Only queries with no comment directly above. Other comments are never changed.",
        get: AppPrefs::names_on_run,
        set: |p, on| p.names.on_run = on,
    },
    NameSwitch {
        id: "names-rename-on-change",
        title: "Rename a query when it changes",
        description: "Edited and run: a new name from the new SQL. Names you changed are kept.",
        get: AppPrefs::rename_on_change,
        set: |p, on| p.names.rename_on_change = on,
    },
    NameSwitch {
        id: "names-in-files",
        title: "In .sql files too",
        description: "The name goes into the file like any edit: saved when you save. Off: query and scratch tabs only.",
        get: AppPrefs::names_in_files,
        set: |p, on| p.names.in_files = on,
    },
    NameSwitch {
        id: "names-in-terminal",
        title: "Name terminal runs in History",
        description: "Terminals have no file, so the name is kept with the run, for yours and agents’.",
        get: AppPrefs::names_in_terminal,
        set: |p, on| p.names.in_terminal = on,
    },
];

/// The Query names section, under the Editor's other settings.
pub(crate) fn render(window: &Window, cx: &App) -> AnyElement {
    let theme = cx.theme().clone();
    let muted = theme.muted_foreground;
    let prefs = AppPrefs::global(cx);
    let has_query_tab = front_query(window, cx).is_some();

    let row = |title: &'static str, description: &'static str, control: AnyElement| {
        h_flex()
            .gap(gpui_kit::rems(1.2))
            .py(gpui_kit::rems(0.7333))
            .border_t_1()
            .border_color(theme.border)
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(div().text_sm().font_weight(gpui_kit::FontWeight::MEDIUM).child(title))
                    .child(div().text_xs().text_color(muted).child(description)),
            )
            .child(div().flex_none().child(control))
    };

    let switches = SWITCHES.iter().map(|s| {
        let set = s.set;
        let control = Switch::new(s.id)
            .checked((s.get)(prefs))
            .accessibility_label(s.title)
            .on_change(move |on: &bool, _, cx| {
                let on = *on;
                AppPrefs::update(cx, move |p| set(p, on));
            })
            .into_any_element();
        row(s.title, s.description, control).into_any_element()
    });

    let name_them = Button::new("names-name-them")
        .outline()
        .small()
        .label("Name them")
        .disabled(!has_query_tab)
        .when(!has_query_tab, |b| b.tooltip("Open a query tab or a .sql file first"))
        .on_click(|_, window, cx| name_front_file(window, cx))
        .into_any_element();

    v_flex()
        .gap_1()
        .child(div().text_sm().font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Query names"))
        .child(
            h_flex()
                .flex_wrap()
                .text_xs()
                .text_color(muted)
                .child("A name is a comment on the line above a query: ")
                // The code sample and its period are one unit, so they never
                // wrap apart (a lone "." starting a line).
                .child(
                    h_flex()
                        .flex_none()
                        .child(
                            div()
                                .font_family(theme.mono_font_family.clone())
                                .text_color(theme.foreground)
                                .child(SharedString::from(format!("{} Revenue by country this month", jnana_db::names::PREFIX))),
                        )
                        .child(".\u{a0}"),
                )
                .child("Search finds queries by it everywhere."),
        )
        .child(
            v_flex()
                .mt_2()
                .children(switches)
                .child(row(
                    "Name the queries in this file now",
                    "Without running them. Also in the command palette: “Name queries in this file”.",
                    name_them,
                )),
        )
        .child(div().mt_3().text_xs().text_color(muted).child("Names are made on this computer from the SQL. Nothing is sent anywhere."))
        .into_any_element()
}

fn front_query(window: &Window, cx: &App) -> Option<gpui_kit::Entity<jnana_query::QueryTab>> {
    let workspace = crate::import_dbeaver::workspace_of(window, cx)?.upgrade()?;
    workspace.read(cx).front_query()
}

/// "Name them": closes Preferences and has the front query tab name every
/// unnamed statement in it, without running them (the palette's "Name
/// queries in this file").
fn name_front_file(window: &mut Window, cx: &mut App) {
    let Some(tab) = front_query(window, cx) else { return };
    window.close_dialog(cx);
    tab.focus_handle(cx).focus(window, cx);
    tab.update(cx, |tab, cx| tab.name_queries_in_file(window, cx));
}
