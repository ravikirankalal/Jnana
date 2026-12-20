//! Headless UI test for Frequently opened: a table the user opens counts once
//! per open, whichever way it was opened (the sidebar's and palette's intent,
//! the automation driver), and the tab's own table query adds no run to it.
//! No display and no database: see `common` for the fixtures.
//!
//! Run: `cargo test -p jnana --test app frequently_opened::`.

use crate::common::*;
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn each_open_of_a_table_counts_once_by_any_path(cx: &mut TestAppContext) {
    let ui = boot(cx);
    let history = ui
        .workspace
        .read_with(cx, |_, cx| jnana_connections::StatementLog::global(cx).read(cx).history())
        .expect("History is open in the test process");
    let table = "freq_opened_probe";
    let uses = |history: &jnana_db::History| {
        history.flush();
        history
            .frequently_opened(profile().id, 30, 500)
            .expect("read")
            .into_iter()
            .find(|o| o.table == table)
            .map_or(0, |o| o.uses)
    };
    assert_eq!(uses(&history), 0, "nothing is counted before an open");

    // The sidebar's double-click and the palette's pick.
    ui.open_table(cx, "public", table);
    ui.open_table(cx, "public", table);
    assert_eq!(uses(&history), 2, "each open adds one, a tab already open or not");

    // The driver's explorer_open and a reopened tab call the workspace directly.
    let workspace = ui.workspace.clone();
    ui.act(cx, move |window, cx| workspace.update(cx, |ws, cx| ws.open_table(profile().id, "public".into(), table.into(), window, cx)));
    assert_eq!(uses(&history), 3, "the direct path counts too, once, with no run added by the tab's own table query");
}
