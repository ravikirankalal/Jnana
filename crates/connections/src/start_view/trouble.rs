//! What the user is told when saved connections couldn't be read or couldn't
//! be saved (board "unread-connections"): the words of the first page's note,
//! of the panel's count and of the status bar. Names of connections only, never
//! anything else of the file.
//!
//! Not here: which case it is (`jnana_db::store`, held by `ProfileStore`), the
//! note's look (`jnana_ui::system::ErrorNote`), and where each is placed (the
//! page here, the Connections panel, the app's status bar).

use std::path::Path;

use gpui_kit::{AnyElement, App, IntoElement as _, ParentElement as _, Styled as _, div, rems};
use jnana_db::store::{ConnectionsTrouble, FileWhy};
use jnana_ui::system::ErrorNote;
use jnana_ui::{Tone, reveal_label};

use crate::ProfileStore;

/// How many names a note lists before it counts the rest.
const NAMED: usize = 6;

const NOT_ALL_READ: &str = "Your saved connections couldn’t be read";
const NOT_SAVED: &str = "Your connections couldn’t be saved";
const KEPT_UNTIL_QUIT: &str = "What you added or changed is kept only until you quit Jnana.";
const NOTHING_NEW: &str = "Until it does, nothing new can be saved.";

/// The system that refuses, as a sentence starts.
fn system() -> &'static str {
    if cfg!(target_os = "macos") {
        "macOS"
    } else if cfg!(target_os = "windows") {
        "Windows"
    } else {
        "Your system"
    }
}

/// "Billing, Archive and one without a name"; empty when none has a name.
fn listed(names: &[Option<String>]) -> String {
    let named: Vec<&str> = names.iter().flatten().map(String::as_str).filter(|n| !n.trim().is_empty()).collect();
    if named.is_empty() {
        return String::new();
    }
    let unnamed = names.len() - named.len();
    let mut items: Vec<String> = named.iter().take(NAMED).map(|n| n.to_string()).collect();
    let more = named.len().saturating_sub(NAMED);
    if more > 0 {
        items.push(format!("{} more", more + unnamed));
    } else {
        match unnamed {
            0 => {}
            1 => items.push("one without a name".into()),
            n => items.push(format!("{n} without a name")),
        }
    }
    match items.split_last() {
        Some((last, first)) if !first.is_empty() => format!("{} and {last}", first.join(", ")),
        Some((last, _)) => last.clone(),
        None => String::new(),
    }
}

/// The system's own words, without their full stop.
fn said(why: &str) -> &str {
    why.trim().trim_end_matches('.')
}

/// The note's title and body.
fn words_of(trouble: &ConnectionsTrouble) -> (String, String) {
    match trouble {
        ConnectionsTrouble::SomeUnread { names } if names.len() == 1 => {
            let title = match names[0].as_deref().filter(|n| !n.trim().is_empty()) {
                Some(name) => format!("{name} couldn’t be read"),
                None => "A saved connection couldn’t be read".into(),
            };
            (title, "This saved connection is still in the file connections.json, and stays there.".into())
        }
        ConnectionsTrouble::SomeUnread { names } => {
            let there = "are still in the file connections.json, and stay there.";
            let body = match listed(names) {
                list if list.is_empty() => format!("They have no names. They {there}"),
                list => format!("{list}. They {there}"),
            };
            (format!("{} saved connections couldn’t be read", names.len()), body)
        }
        ConnectionsTrouble::Damaged { line } => (
            NOT_ALL_READ.into(),
            format!("The file connections.json is damaged at line {line}. Jnana hasn’t changed it, and keeps a copy of it before it saves anything new."),
        ),
        ConnectionsTrouble::Unreadable(why) => {
            let body = match why {
                FileWhy::NotAllowed => format!("{} doesn’t let Jnana read the file connections.json. {NOTHING_NEW}", system()),
                FileWhy::DiskFull => "The disk is full. Until there is room, nothing new can be saved.".into(),
                FileWhy::Other(why) => format!("Jnana couldn’t read the file connections.json: {}. Until it can, nothing new can be saved.", said(why)),
            };
            (NOT_ALL_READ.into(), body)
        }
        ConnectionsTrouble::KeptBeside { copy } => {
            let copy = Path::new(copy).file_name().map_or_else(|| copy.clone(), |n| n.to_string_lossy().into_owned());
            ("Your earlier connections couldn’t be read".into(), format!("They are kept in the file {copy}. New connections are saved as usual."))
        }
        ConnectionsTrouble::NotSaved(why) => {
            let why = match why {
                FileWhy::NotAllowed => format!("{} doesn’t let Jnana write the file connections.json.", system()),
                FileWhy::DiskFull => "The disk is full.".into(),
                FileWhy::Other(why) => format!("Jnana couldn’t write the file connections.json: {}.", said(why)),
            };
            (NOT_SAVED.into(), format!("{why} {KEPT_UNTIL_QUIT}"))
        }
    }
}

/// Warning where nothing is lost, danger where something will be.
fn tone_of(trouble: &ConnectionsTrouble) -> Tone {
    match trouble {
        ConnectionsTrouble::Unreadable(_) | ConnectionsTrouble::NotSaved(_) => Tone::Danger,
        _ => Tone::Warning,
    }
}

/// What the status bar says, with tabs open.
pub fn status_words(trouble: &ConnectionsTrouble) -> (Tone, String) {
    let words = match trouble {
        ConnectionsTrouble::SomeUnread { names } if names.len() == 1 => "1 connection couldn’t be read".into(),
        ConnectionsTrouble::SomeUnread { names } => format!("{} connections couldn’t be read", names.len()),
        ConnectionsTrouble::Damaged { .. } | ConnectionsTrouble::Unreadable(_) => "Saved connections couldn’t be read".into(),
        ConnectionsTrouble::KeptBeside { .. } => "Earlier connections couldn’t be read".into(),
        ConnectionsTrouble::NotSaved(_) => "Connections couldn’t be saved".into(),
    };
    (tone_of(trouble), words)
}

/// The count of "All connections" where the list isn't the whole truth, for
/// the `shown` connections; `None` where the usual count is.
pub fn trouble_count(trouble: Option<&ConnectionsTrouble>, shown: usize) -> Option<String> {
    Some(match trouble? {
        ConnectionsTrouble::KeptBeside { .. } => return None,
        ConnectionsTrouble::SomeUnread { .. } | ConnectionsTrouble::Damaged { .. } | ConnectionsTrouble::Unreadable(_) if shown == 0 => "not read".into(),
        ConnectionsTrouble::SomeUnread { names } => format!("{shown} shown, {} not read", names.len()),
        ConnectionsTrouble::Damaged { .. } | ConnectionsTrouble::Unreadable(_) | ConnectionsTrouble::NotSaved(_) => format!("{shown}, not saved"),
    })
}

/// The first page's note, on the rows' mark line, while there is one to tell.
pub(super) fn note(cx: &App) -> Option<AnyElement> {
    let store = ProfileStore::global(cx);
    let trouble = store.read(cx).trouble()?;
    let (title, body) = words_of(trouble);
    let mut note = ErrorNote::new("start-unread", title).body(body).tone(tone_of(trouble)).announced();
    // The old file was replaced: there is nothing to read again.
    let copy = match trouble {
        ConnectionsTrouble::KeptBeside { copy } => Some(copy.clone()),
        _ => None,
    };
    if copy.is_none() {
        note = note.fix("Try again", |_, _, cx| ProfileStore::global(cx).update(cx, |s, cx| s.try_again(cx)));
    }
    note = note.quiet_action(reveal_label(), move |_, _, cx| {
        let Some(file) = ProfileStore::global(cx).read(cx).connections_file() else { return };
        // The file that holds what couldn't be read.
        let file = copy.as_deref().and_then(|c| Path::new(c).file_name()).map_or_else(|| file.clone(), |name| file.with_file_name(name));
        cx.reveal_path(&file);
    });
    // Where every connection is kept, the note can be put away.
    if matches!(trouble, ConnectionsTrouble::SomeUnread { .. } | ConnectionsTrouble::KeptBeside { .. }) {
        note = note.quiet_action("Hide", |_, _, cx| ProfileStore::global(cx).update(cx, |s, cx| s.hide_trouble(cx)));
    }
    Some(div().w_full().px(rems(0.5)).child(note).into_any_element())
}

#[cfg(test)]
mod tests {
    use gpui_kit::test::TestWindowExt as _;
    use gpui_kit::{AnyWindowHandle, AppContext as _, Bounds, TestAppContext, Window, WindowBounds, WindowOptions, px, size};
    use jnana_db::{ConnectionProfile, Engine};

    use super::*;
    use crate::StartView;

    fn open(cx: &mut TestAppContext) -> AnyWindowHandle {
        cx.update(|cx| {
            gpui_kit::init(cx);
            jnana_ui::init(cx);
            crate::model::init_for_test(cx);
            cx.set_reduce_motion(true);
        });
        let handle = cx.update(|cx| {
            let options = WindowOptions { window_bounds: Some(WindowBounds::Windowed(Bounds::new(Default::default(), size(px(1200.), px(800.))))), ..Default::default() };
            gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| StartView::new(window, cx))).expect("open the test window").0
        });
        cx.run_until_parked();
        handle.into()
    }

    fn look<R>(cx: &mut TestAppContext, window: AnyWindowHandle, f: impl FnOnce(&mut Window, &mut App) -> R) -> R {
        let out = cx
            .update_window(window, |_, window, cx| {
                window.render_frame(cx);
                f(window, cx)
            })
            .unwrap();
        cx.run_until_parked();
        out
    }

    fn tell(cx: &mut TestAppContext, trouble: Option<ConnectionsTrouble>) {
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.set_trouble_for_test(trouble, cx)));
        cx.run_until_parked();
    }

    fn save(cx: &mut TestAppContext, name: &str) {
        let mut p = ConnectionProfile::new(Engine::Postgres);
        p.name = name.into();
        cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.save(p, cx)));
        cx.run_until_parked();
    }

    /// The words of `id`, however it gives them.
    fn said(window: &Window, id: &'static str) -> String {
        let found = window.find(id);
        found.label().or_else(|| found.value()).unwrap_or_default().to_string()
    }

    fn names(names: &[Option<&str>]) -> ConnectionsTrouble {
        ConnectionsTrouble::SomeUnread { names: names.iter().map(|n| n.map(str::to_string)).collect() }
    }

    /// Each case's note: its title, its body, and which buttons it has.
    #[gpui_kit::test]
    fn each_trouble_is_told_over_the_list_with_its_buttons(cx: &mut TestAppContext) {
        let window = open(cx);
        save(cx, "Shop");
        let there = "They are still in the file connections.json, and stay there.";
        let cases: Vec<(ConnectionsTrouble, &str, String, bool, bool)> = vec![
            (names(&[Some("Billing")]), "Billing couldn’t be read", "This saved connection is still in the file connections.json, and stays there.".into(), true, true),
            (names(&[None]), "A saved connection couldn’t be read", "This saved connection is still in the file connections.json, and stays there.".into(), true, true),
            (names(&[Some("Billing"), Some("Archive")]), "2 saved connections couldn’t be read", format!("Billing and Archive. {there}"), true, true),
            (names(&[Some("Billing"), Some("Archive"), None]), "3 saved connections couldn’t be read", format!("Billing, Archive and one without a name. {there}"), true, true),
            (names(&[None, None]), "2 saved connections couldn’t be read", "They have no names. They are still in the file connections.json, and stay there.".into(), true, true),
            (
                names(&["a", "b", "c", "d", "e", "f", "g", "h"].map(Some)),
                "8 saved connections couldn’t be read",
                format!("a, b, c, d, e, f and 2 more. {there}"),
                true,
                true,
            ),
            (
                ConnectionsTrouble::Damaged { line: 12 },
                NOT_ALL_READ,
                "The file connections.json is damaged at line 12. Jnana hasn’t changed it, and keeps a copy of it before it saves anything new.".into(),
                true,
                false,
            ),
            (
                ConnectionsTrouble::Unreadable(FileWhy::NotAllowed),
                NOT_ALL_READ,
                format!("{} doesn’t let Jnana read the file connections.json. Until it does, nothing new can be saved.", system()),
                true,
                false,
            ),
            (
                ConnectionsTrouble::Unreadable(FileWhy::Other("Input/output error.".into())),
                NOT_ALL_READ,
                "Jnana couldn’t read the file connections.json: Input/output error. Until it can, nothing new can be saved.".into(),
                true,
                false,
            ),
            (
                ConnectionsTrouble::KeptBeside { copy: "connections-unreadable.json".into() },
                "Your earlier connections couldn’t be read",
                "They are kept in the file connections-unreadable.json. New connections are saved as usual.".into(),
                false,
                true,
            ),
            (ConnectionsTrouble::NotSaved(FileWhy::DiskFull), NOT_SAVED, format!("The disk is full. {KEPT_UNTIL_QUIT}"), true, false),
            (
                ConnectionsTrouble::NotSaved(FileWhy::NotAllowed),
                NOT_SAVED,
                format!("{} doesn’t let Jnana write the file connections.json. {KEPT_UNTIL_QUIT}", system()),
                true,
                false,
            ),
        ];
        for (trouble, title, body, retry, hide) in cases {
            tell(cx, Some(trouble));
            look(cx, window, |window, _| {
                assert_eq!(said(window, "start-unread-error"), title);
                assert_eq!(said(window, "start-unread-error-body"), body);
                assert_eq!(said(window, "start-unread-said"), format!("{title}. {body}"), "announced");
                assert_eq!(window.try_find("start-unread-fix").is_some(), retry, "{title}");
                assert!(window.try_find("start-unread-action-0").is_some(), "{title}");
                assert_eq!(window.try_find("start-unread-action-1").is_some(), hide, "{title}");
                assert!(window.try_find("start-list").is_some());
            });
        }
        tell(cx, None);
        look(cx, window, |window, _| assert!(window.try_find("start-unread-error").is_none()));
    }

    /// With nothing read the page keeps its two ways in and never says there
    /// is nothing.
    #[gpui_kit::test]
    fn with_nothing_read_the_page_is_no_first_start(cx: &mut TestAppContext) {
        let window = open(cx);
        look(cx, window, |window, _| assert!(window.try_find("start-none").is_some()));
        tell(cx, Some(ConnectionsTrouble::Damaged { line: 3 }));
        look(cx, window, |window, _| {
            assert!(window.try_find("start-unread-error").is_some());
            assert!(window.try_find("start-none").is_none());
            assert!(window.try_find("start-paste").is_some() && window.try_find("start-new-connection").is_some());
        });
    }

    #[gpui_kit::test]
    fn try_again_and_hide_reach_the_store(cx: &mut TestAppContext) {
        let window = open(cx);
        save(cx, "Shop");
        tell(cx, Some(names(&[Some("Billing")])));
        look(cx, window, |window, cx| window.click("start-unread-fix", cx));
        assert_eq!(cx.update(|cx| ProfileStore::global(cx).read(cx).tries_for_test()), 1);
        look(cx, window, |window, cx| window.click("start-unread-action-1", cx));
        assert!(cx.update(|cx| ProfileStore::global(cx).read(cx).trouble().is_none()));
        look(cx, window, |window, _| assert!(window.try_find("start-unread-error").is_none()));
    }
}
