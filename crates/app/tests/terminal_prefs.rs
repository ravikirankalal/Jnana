//! Preferences › Terminal: one tab per engine in the app's tab style, and the
//! client each engine's terminal works like said on its page.
//!
//! Run: `cargo test -p jnana --test app terminal_prefs::`.

use crate::common::*;
use gpui_kit::TestAppContext;
#[allow(unused_imports)]
use gpui_kit::test::{TestEventExt as _, TestQueryExt as _, TestWindowExt as _};

#[gpui_kit::test]
fn each_engine_has_a_tab_and_its_page_names_the_client(cx: &mut TestAppContext) {
    let ui = boot(cx);
    ui.press(cx, "secondary-,");
    ui.click(cx, "pref-Terminal");
    cx.run_until_parked();
    ui.look(cx, |w, _| {
        for (n, name) in ["Postgres", "MariaDB", "Oracle"].into_iter().enumerate() {
            let tab = w.find_all_by_role(gpui_kit::Role::Tab).iter().any(|tab| tab.label() == Some(name));
            assert!(tab && shown(w, gpui_kit::SharedString::from(format!("terminal-engines-tab-{n}"))), "{name}");
        }
    });
    ui.click(cx, "terminal-engines-tab-2");
    cx.run_until_parked();
    ui.look(cx, |w, _| assert_eq!(w.find("terminal-client").label(), Some("A terminal here works like SQL*Plus / SQLcl.")));
}
