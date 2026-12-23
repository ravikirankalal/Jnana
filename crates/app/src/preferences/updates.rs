//! Preferences > About > Updates (board "app-update"): what the updater's
//! last check found, its button, and the automatic-check switch.
//!
//! Not here: the state and its words (`update.rs`, `update/words.rs`) or
//! restarting (`workspace/update_ui.rs`).

use gpui_kit::component::link::Link;
use gpui_kit::component::{Sizable as _, WindowExt as _, h_flex, label::Label, switch::Switch, v_flex};
use gpui_kit::{AnyElement, App, IntoElement, ParentElement as _, SharedString, Styled as _};
use jnana_ui::AppIcon;
use jnana_ui::system::{CopyLine, IconButton, ProgressBar, SettingGroup, SettingRow};

use crate::update::{Control, INSTALL_COMMAND, INSTALL_SAYS, RestartRequested, Updater, updater};

pub(super) fn render(cx: &App) -> AnyElement {
    let state = updater(cx).read(cx);
    let row = state.row();
    let title = SharedString::from(row.title);
    let mut status = SettingRow::new("prefs-update", title.clone()).hint(row.hint).hint_tone(row.tone);
    status = match row.control {
        Some(Control::Check { label, loading }) => status.control(
            IconButton::labelled("prefs-update-check", AppIcon::Refresh, label)
                .outline()
                .loading(loading)
                .on_click(|_, _, cx| updater(cx).update(cx, |u, cx| u.check_now(cx))),
        ),
        Some(Control::Restart) => status.control(IconButton::labelled("prefs-update-restart", AppIcon::Refresh, "Restart to update").primary().on_click(
            |_, window, cx| {
                // Preferences closes first: the restart asks its own questions.
                window.close_dialog(cx);
                updater(cx).update(cx, |_, cx| cx.emit(RestartRequested));
            },
        )),
        None => status,
    };
    if let Some(share) = row.progress {
        let bar = ProgressBar::new("prefs-update-bar", title);
        status = status.below(match share {
            Some(share) => bar.value(share),
            None => bar,
        });
    }
    if let Some((label, url)) = row.notes {
        status = status.below(h_flex().child(Link::new("prefs-update-notes").href(url).child(Label::new(SharedString::from(label)).id("prefs-update-notes-words"))));
    }
    if row.command {
        status = status.below(v_flex().w_full().child(Label::new(INSTALL_SAYS).id("prefs-update-says"))).below(CopyLine::new("prefs-update-command", INSTALL_COMMAND));
    }
    let mut group = SettingGroup::new("prefs-updates").title("Updates").row(status);
    if state.unavailable().is_none() {
        group = group.row(automatic(state));
    }
    group.into_any_element()
}

fn automatic(state: &Updater) -> SettingRow {
    let on = state.automatic();
    let hint = match state.save_error() {
        Some(why) => why.to_string(),
        None if on => "At launch and once a day. Downloads and checks; you choose when to install.".to_string(),
        None => "Off. Check now still works.".to_string(),
    };
    SettingRow::new("prefs-update-auto", "Check for updates automatically").hint(hint).control(
        Switch::new("prefs-update-auto-switch")
            .accessibility_label("Check for updates automatically")
            .checked(on)
            .small()
            .on_change(|on: &bool, _, cx| {
                let on = *on;
                updater(cx).update(cx, |u, cx| u.set_automatic(on, cx));
            }),
    )
}
