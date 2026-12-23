//! Preferences > About's Privacy group and the sent reports (board
//! "crash-reports"): the switch, Report a problem, and each report sent.
//!
//! Not here: the reporting state or the dialogs (`reporting.rs`).

use chrono::Local;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, v_flex};
use gpui_kit::{AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _};
use jnana_ui::AppIcon;
use jnana_ui::system::{EmptyState, IconButton, ListRow, SettingGroup, SettingRow};

use crate::reporting::{Off, kind_glyph, report_problem, reporting, show_sent};

pub(super) fn render(cx: &App) -> AnyElement {
    let entity = reporting(cx);
    let state = entity.read(cx);
    let group = SettingGroup::new("prefs-privacy").title("Privacy");
    if let Some(off) = state.off() {
        let mut row = SettingRow::new("prefs-privacy-off", "Reporting is off in this build");
        if off == Off::Automation {
            row = row.hint("The automation driver is on.");
        }
        return group.row(row).into_any_element();
    }
    let on = state.consent() == Some(true);
    let hint: SharedString = match state.save_error() {
        Some(why) => why.to_string().into(),
        None if on => "Crashes and Jnana's own errors.".into(),
        None => "Off. Report a problem still works.".into(),
    };
    let set = entity.clone();
    let switch = Switch::new("prefs-privacy-switch")
        .accessibility_label("Send crash reports")
        .checked(on)
        .small()
        .on_click(move |on: &bool, _, cx| {
            let on = *on;
            set.update(cx, |r, cx| r.set_consent(on, cx));
        });
    let report = IconButton::labelled("prefs-privacy-report-open", AppIcon::Bug, "Report…").outline().on_click(|_, window, cx| report_problem(window, cx));
    let group = group
        .row(SettingRow::new("prefs-privacy-send", "Send crash reports").hint(hint).control(switch))
        .row(SettingRow::new("prefs-privacy-report", "Report a problem").control(report));

    let muted = cx.theme().muted_foreground;
    let mut sent = SettingGroup::new("prefs-sent").title("Sent reports");
    if state.sent().is_empty() {
        sent = sent.row(EmptyState::new("prefs-sent-empty", AppIcon::Send, "No reports sent"));
    }
    for report in state.sent() {
        let (icon, what) = kind_glyph(report.kind);
        let mut when = crate::update::when(report.sent_at, Local::now());
        if let Some(first) = when.get_mut(0..1) {
            first.make_ascii_uppercase();
        }
        let shown = report.clone();
        sent = sent.row(
            ListRow::new(format!("prefs-sent-{}", report.id.simple()), what)
                .leading(Icon::new(icon).small().text_color(muted))
                .meta([when])
                .trailing(Icon::new(AppIcon::Forward).small().text_color(muted))
                .on_click(move |_, window, cx| show_sent(&shown, window, cx)),
        );
    }
    v_flex().gap_4().child(group).child(sent).into_any_element()
}
