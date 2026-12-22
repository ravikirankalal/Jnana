//! Phase 26, updating the app in place (docs/PHASE26.md): the states the user
//! sees. The quiet "Update ready" item in the status bar, its popover, the
//! confirmation when restarting would end open work, Preferences > About's
//! Updates group, and what each failure says.
//!
//! Not here: checking, downloading, verifying and swapping (`crates/update`),
//! or wiring it into the app (not built until this board is approved).
//!
//! Design plan (the frontend-design process, inside Jnana's tokens):
//! - Colour: none new. The ready item is the success tone, the one colour in
//!   the bar that is not an agent's (blue) or a warning's (ochre). A failed
//!   check of the download is danger; offline and "can't update here" are
//!   warnings.
//! - Type: the status bar's and settings rows' own sizes; the install command
//!   in mono.
//! - Layout: the item is at the right end of the status bar, which never
//!   clips its right side and shows under every kind of tab; its popover
//!   opens upward from it.
//! - Principles: one bold idea, the word "ready" appears only after the
//!   download passed its checks; everything else is a settings row. Nothing
//!   claims a state or a time that was not observed: no percentage, no
//!   "offline", and an old check is dated, never called current.
//!
//! When nothing is open, Restart to update restarts at once: the confirmation
//! is only for work it would end. A failed automatic check or download shows
//! only in Preferences; the status bar item appears only for a ready update.

use gpui_kit::component::link::Link;
use gpui_kit::component::label::Label;
use gpui_kit::component::status_bar::StatusBar;
use gpui_kit::component::switch::Switch;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::{
    AnyElement, App, InteractiveElement as _, IntoElement, ParentElement as _, SharedString, Styled as _, TestSupportExt as _, Window, div, rems,
};
use jnana_ui::AppIcon;
use jnana_ui::system::{ActionCard, CopyLine, IconButton, SectionHeader, SettingGroup, SettingRow, Tone};

use crate::{Board, EntryPoint};

const OPENS: &[EntryPoint] = &[
    EntryPoint { place: "the status bar's right end: Update ready (only once a download passed its checks)", opens: "the popover: What's new, Restart to update, Later", new: true },
    EntryPoint { place: "Preferences (⌘; or ⌘,) > About", opens: "the Updates group: the state of the last check, Check now, and the automatic-check switch", new: true },
    EntryPoint { place: "the rail's foot: About Jnana", opens: "Preferences > About, where the Updates group now is", new: false },
    EntryPoint { place: "the palette: Check for updates", opens: "Preferences > About and checks at once (no shortcut; no new key)", new: true },
    EntryPoint { place: "the palette: Preferences…, then About", opens: "the same group", new: false },
    EntryPoint { place: "an app menu", opens: "nothing: Jnana sets no menus, so none is added", new: false },
];

pub const APP_UPDATE: Board = Board {
    id: "app-update",
    phase: "26",
    title: "Updating in place: ready, restart, Preferences and failures",
    note: "A quiet Update ready item in the status bar, only after the download passed its checks. Nothing installs until Restart to update; the confirmation shows only when work is open. Preferences > About says what the last check found and when.",
    entry_points: OPENS,
    size: (760., 2260.),
    root: "app-update",
    render: app_update,
};

const NOTES_URL: &str = "https://github.com/ravikirankalal/Jnana/releases/tag/v0.1.0-alpha.18";
const INSTALL: &str = "curl -fsSL https://raw.githubusercontent.com/ravikirankalal/Jnana/main/script/install-macos.sh | bash";

/// One state: its heading, what to know, and the drawing.
fn state(id: &'static str, title: &'static str, meta: &'static str, body: impl IntoElement) -> AnyElement {
    v_flex()
        .w_full()
        .child(SectionHeader::new(id, title).meta(meta))
        .child(div().w_full().px_4().py_2().child(body))
        .into_any_element()
}

/// The status bar's foot of a window, with the ready item at its right end.
fn status_bar(scope: &'static str, open: bool, cx: &App) -> AnyElement {
    let muted = cx.theme().muted_foreground;
    let segment = |id: &'static str, text: &'static str| {
        div().px_2().text_xs().text_color(muted).child(Label::new(text).id(SharedString::from(format!("{scope}-{id}"))))
    };
    let item = IconButton::labelled(SharedString::from(format!("{scope}-ready")), AppIcon::Refresh, "Update ready")
        .tone(Tone::Success)
        .pressed(open)
        .expanded(open)
        .tooltip("Jnana 0.1.0-alpha.18 is ready")
        .named("Update ready: Jnana 0.1.0-alpha.18");
    let left = h_flex().w_full().min_w_0().gap_2().child(segment("engine", "PostgreSQL 16.15")).child(segment("db", "shop")).child(segment("user", "postgres"));
    StatusBar::new()
        .child(left)
        .child(div().flex_none().child(segment("cursor", "Ln 4, Col 18")))
        .child(div().flex_none().child(segment("limit", "Limit 500 rows")))
        .child(div().flex_none().child(item))
        .into_any_element()
}

fn popover(cx: &App) -> AnyElement {
    v_flex()
        .w_full()
        .gap_1()
        .items_end()
        .child(
            ActionCard::popover("au-popover", "Jnana 0.1.0-alpha.18 is ready")
                .app_mark()
                .line("Downloaded and checked. You have 0.1.0-alpha.17.")
                .line("It installs only when you restart to update.")
                .link("What's new in 0.1.0-alpha.18", NOTES_URL)
                .quiet("Later")
                .primary("Restart to update"),
        )
        .child(div().w_full().child(status_bar("au-popover-bar", true, cx)))
        .into_any_element()
}

fn restart() -> AnyElement {
    h_flex()
        .w_full()
        .justify_center()
        .child(
            ActionCard::dialog("au-restart", "Restart to update to 0.1.0-alpha.18?")
                .app_mark()
                .line("Jnana closes, installs the update and opens again. Your tabs and unsaved text are kept, as when you quit.")
                .ends("Open transaction on Shop, in orders.sql", "Jnana asks you to Commit, Roll back or Cancel before it closes.")
                .ends("A statement is running on Billing, in report.sql", "The connection closes; the server may still finish it.")
                .ends("Claude Code is running code on Shop", "The run stops. Steps not yet run won't run, and Claude is told Jnana quit.")
                .quiet("Cancel")
                .primary("Restart to update"),
        )
        .into_any_element()
}

/// The "Check now" button of a status row.
fn check(id: &'static str, label: &'static str, loading: bool) -> IconButton {
    IconButton::labelled(id, AppIcon::Refresh, label).outline().loading(loading)
}

fn automatic(id: &'static str, on: bool) -> SettingRow {
    let hint = if on {
        "At launch and once a day. Downloads and checks; you choose when to install."
    } else {
        "Off. Check now still works."
    };
    SettingRow::new(id, "Check for updates automatically")
        .hint(hint)
        .control(Switch::new(SharedString::from(format!("{id}-switch"))).accessibility_label("Check for updates automatically").checked(on).small())
}

fn updates(id: &'static str) -> SettingGroup {
    SettingGroup::new(id).title("Updates")
}

fn preferences() -> AnyElement {
    v_flex()
        .w_full()
        .gap_4()
        .child(
            updates("au-current")
                .row(
                    SettingRow::new("au-current-row", "Jnana 0.1.0-alpha.17 is up to date")
                        .hint("Last checked today at 09:12")
                        .control(check("au-current-check", "Check now", false)),
                )
                .row(automatic("au-current-auto", true)),
        )
        .child(updates("au-checking").row(
            SettingRow::new("au-checking-row", "Checking for updates…")
                .hint("You have 0.1.0-alpha.17")
                .control(check("au-checking-check", "Check now", true)),
        ))
        .child(updates("au-downloading").row(
            SettingRow::new("au-downloading-row", "Downloading Jnana 0.1.0-alpha.18…").hint("It is checked next. Nothing installs until you restart to update."),
        ))
        .child(updates("au-ready").row(
            SettingRow::new("au-ready-row", "Jnana 0.1.0-alpha.18 is ready")
                .hint("Downloaded and checked. You have 0.1.0-alpha.17.")
                .control(IconButton::labelled("au-ready-restart", AppIcon::Refresh, "Restart to update").primary())
                .below(h_flex().child(Link::new("au-ready-notes").href(NOTES_URL).child(Label::new("What's new in 0.1.0-alpha.18").id("au-ready-notes-words")))),
        ))
        .child(
            updates("au-off")
                .row(
                    SettingRow::new("au-off-row", "No newer version when last checked")
                        .hint("Last checked 19 Dec at 18:40")
                        .control(check("au-off-check", "Check now", false)),
                )
                .row(automatic("au-off-auto", false)),
        )
        .child(
            updates("au-never").row(
                SettingRow::new("au-never-row", "Not checked yet")
                    .hint("You have 0.1.0-alpha.17. Automatic checks are off.")
                    .control(check("au-never-check", "Check now", false)),
            ),
        )
        .into_any_element()
}

fn failures() -> AnyElement {
    let command = |id: &'static str| CopyLine::new(id, INSTALL);
    const SCRIPT: &str = "This command quits Jnana and installs the newest release into /Applications, or ~/Applications if you can't write there:";
    let said = |id: &'static str| Label::new(SCRIPT).id(id);
    v_flex()
        .w_full()
        .gap_4()
        .child(updates("au-offline").row(
            SettingRow::new("au-offline-row", "Couldn't check for updates")
                .hint("api.github.com couldn't be reached. Last successful check: today at 09:12.")
                .hint_tone(Tone::Warning)
                .control(check("au-offline-check", "Try again", false)),
        ))
        .child(updates("au-signature").row(
            SettingRow::new("au-signature-row", "0.1.0-alpha.18 failed its check and wasn't installed")
                .hint("Its signature doesn't match Jnana's key. The download was deleted; you still have 0.1.0-alpha.17.")
                .hint_tone(Tone::Danger)
                .control(check("au-signature-check", "Try again", false)),
        ))
        .child(updates("au-checksum").row(
            SettingRow::new("au-checksum-row", "0.1.0-alpha.18 failed its check and wasn't installed")
                .hint("The download's SHA-256 doesn't match the signed one. It was deleted; you still have 0.1.0-alpha.17.")
                .hint_tone(Tone::Danger)
                .control(check("au-checksum-check", "Try again", false)),
        ))
        .child(updates("au-translocated").row(
            SettingRow::new("au-translocated-row", "Jnana can't update itself here")
                .hint("It is running from a temporary copy: it was opened from Downloads without being moved.")
                .hint_tone(Tone::Warning)
                .below(said("au-translocated-says"))
                .below(command("au-translocated-command")),
        ))
        .child(updates("au-readonly").row(
            SettingRow::new("au-readonly-row", "Jnana can't update itself here")
                .hint("You can't write to the folder it is in, /Applications.")
                .hint_tone(Tone::Warning)
                .below(said("au-readonly-says"))
                .below(command("au-readonly-command")),
        ))
        .child(updates("au-dev").row(
            SettingRow::new("au-dev-row", "Updating is off")
                .hint("This is a development build, not running from Jnana.app."),
        ))
        .into_any_element()
}

fn app_update(_: &mut Window, cx: &mut App) -> AnyElement {
    let cx: &App = cx;
    v_flex()
        .id(APP_UPDATE.root)
        .w_full()
        .gap(rems(0.5))
        .child(state("au-s1", "1. Update ready", "at the status bar's right end, under every kind of tab", status_bar("au-bar", false, cx)))
        .child(state("au-s2", "2. Its popover", "Later closes it; the item stays", popover(cx)))
        .child(state("au-s3", "3. Restart, with work open", "with nothing open it restarts without asking", restart()))
        .child(state("au-s4", "4. Preferences > About", "up to date, checking, downloading, ready, switch off, never checked", preferences()))
        .child(state("au-s5", "5. Failures", "nothing is installed; the installed app is untouched", failures()))
        .test_support()
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AppContext as _, Bounds, Context, Render, TestAppContext, WindowBounds, WindowOptions, px, size};

    use super::*;

    struct Host;
    impl Render for Host {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(crate::frame(&APP_UPDATE, window, cx))
        }
    }

    /// Every state is drawn whole inside the board's frame (it clips what
    /// does not fit), and the ready item is named by what it is.
    #[gpui_kit::test]
    fn every_state_fits_the_frame(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            cx.set_reduce_motion(true);
        });
        let (w, h) = APP_UPDATE.size;
        let (window, _host) = cx
            .update(|cx| {
                let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(w), px(h))))), ..Default::default() };
                gpui_kit::open_window(options, cx, |_, cx| cx.new(|_| Host))
            })
            .expect("open the window");
        let window: gpui_kit::AnyWindowHandle = window.into();
        for _ in 0..3 {
            cx.update_window(window, |_, window, cx| window.render_frame(cx)).expect("draw");
            cx.run_until_parked();
        }
        cx.update_window(window, |_, window, _| {
            let last = window.find("au-dev").bounds();
            assert!(last.bottom() <= px(h), "the last state ends at {:?}, past the frame's {h}", last.bottom());
            for id in ["au-popover", "au-restart", "au-translocated-command"] {
                let b = window.find(id).bounds();
                assert!(b.right() <= px(w), "{id} ends at {:?}, past the frame's {w}", b.right());
            }
            assert_eq!(window.find("au-bar-ready").label(), Some("Update ready: Jnana 0.1.0-alpha.18"));
        })
        .expect("the window is open");
    }
}
