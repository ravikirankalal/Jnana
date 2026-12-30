//! A server whose key is not the one on record (board `ssh-new-server`, the
//! refusal): what it means, both fingerprints, the file and line, and no
//! button that goes on.
//!
//! Not here: refusing it (`jnana_db`), or the steps of the try it ends
//! (`dialog`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{AnyElement, App, ClipboardItem, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Role, StatefulInteractiveElement as _, Styled as _, div, rems};
use jnana_db::SshChangedKey;
use jnana_ui::system::{Caption, FactList, LogStep, StatusDot, StepLog, Tone};
use uuid::Uuid;

use super::SshAsks;
use crate::ProfileStore;
use crate::core_api::tilde;

/// Under the step that was refused.
pub(crate) const MEANS: &str = "Another server may be answering in its name. Nothing secret was sent to it. Ask whoever runs the server.";

/// Where the other key is: a line of a file, or nowhere but in this run, when
/// the person connected once.
fn recorded_at(key: &SshChangedKey) -> String {
    if key.file.as_os_str().is_empty() {
        "Key you connected to once".to_string()
    } else {
        format!("Recorded key ({}, line {})", tilde(&key.file), key.line)
    }
}

/// Both fingerprints, where the recorded one is, and what to do.
pub(crate) fn changed_key_facts(key: &SshChangedKey) -> AnyElement {
    let keys = FactList::new("ssh-changed-keys")
        .fact_mono(recorded_at(key), key.recorded.clone())
        .fact_mono("Key it showed now", key.shown.clone());
    let after = if key.file.as_os_str().is_empty() {
        "If its administrator confirms the new key, quit Jnana and connect again.".to_string()
    } else {
        format!("If its administrator confirms the new key, remove line {} from the file and connect again.", key.line)
    };
    v_flex().w_full().gap_3().py_2().child(keys).child(Caption::new("ssh-changed-after", after)).into_any_element()
}

/// The whole refusal, where a connect failed with it and no list of steps
/// stands.
pub fn changed_key_box(profile: Uuid, cx: &App) -> Option<AnyElement> {
    let key = SshAsks::try_global(cx)?.read(cx).changed_key(profile)?;
    let target = ProfileStore::global(cx).read(cx).profile(profile).map(|p| format!("{}:{}", p.host, p.port))?;
    let server = format!("SSH {}", key.host);
    let text = format!(
        "Couldn’t connect\n{server}: Host key changed\n{MEANS}\n{}: {}\nKey it showed now: {}",
        recorded_at(&key),
        key.recorded,
        key.shown
    );
    let theme = cx.theme();
    let (border, radius) = (theme.border, theme.radius);
    let head = h_flex()
        .w_full()
        .px(rems(1.))
        .py_1()
        .gap_3()
        .items_center()
        .bg(Tone::Danger.faint(cx))
        .child(StatusDot::new(Tone::Danger))
        .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Couldn’t connect"))
        .child(div().flex_1())
        .child(Button::new("ssh-changed-copy").ghost().xsmall().label("Copy details").on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        }));
    let steps = StepLog::chain("ssh-changed-steps", "Steps of the tunnel")
        .step(LogStep::failed(server).detail("Host key changed").help(MEANS))
        .step(LogStep::waiting(format!("Tunnel to {target}")));
    Some(
        v_flex()
            .id("ssh-changed")
            .test_support()
            .role(Role::Alert)
            .aria_label("Couldn’t connect: the server’s key has changed")
            .flex_none()
            .w_full()
            .border_1()
            .border_color(border)
            .rounded(radius)
            .overflow_hidden()
            .child(head)
            .child(v_flex().w_full().px(rems(1.)).py_3().child(steps).child(changed_key_facts(&key)))
            .into_any_element(),
    )
}
