//! Headless tests of the Edit schema tab, through the screen: typing and
//! moving on, a new column, drop and undo, the closing question and the kept
//! draft, the question on Production, a refused statement, and a table the
//! user may not change.
//!
//! Not here: the statements themselves (`jnana_db::alter`), the parts' own
//! look and keys (`jnana_ui::system`), the tab in the window (the app's
//! tests).

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use gpui_kit::component::h_flex;
use gpui_kit::test::{TestQueryExt as _, TestWindowExt as _};
use gpui_kit::{
    App, AppContext as _, Context, ElementId, Entity, EntityId, IntoElement, ParentElement as _, Render, Role, SharedString, Styled as _, Subscription,
    TestAppContext, VisualTestContext, Window, div, px, size,
};
use jnana_connections::{ConnectionRegistry, ProfileStore};
use jnana_ui::system::DraftShare;
use jnana_db::alter::{
    AlterPlan, ApplyEvent, ApplyOutcome,ApplyReport, CheckAnswer, Dependent, DependentKind, Draft, DraftCheck,Identity,KeyColumn, KeyKind, KeyTarget, Rights, SchemaColumn, SchemaKey,
    StepState, TableSchema,
};
use jnana_db::{ConnectionProfile, Engine, Environment, MetaError};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use super::server::{Answer, Pressed, Read, Running, Server};
use super::tab::{EditSchemaEvent, EditSchemaTab};

const SECONDARY: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

/// A server that holds one table and takes what is applied to it.
#[derive(Default)]
struct Shop {
    table: RefCell<Option<TableSchema>>,
    reads: Cell<usize>,
    applied: RefCell<Vec<String>>,
    answer: RefCell<Option<oneshot::Sender<ApplyReport>>>,
    taken: Cell<bool>,
    steps: Cell<usize>,
    events: RefCell<Option<mpsc::UnboundedSender<ApplyEvent>>>,
    targets: RefCell<Vec<KeyTarget>>,
    /// What every check answers; nothing in the way, unless set.
    found: RefCell<Option<CheckAnswer>>,
    /// Cancels asked of the run, and what each is answered.
    stops: Rc<Cell<usize>>,
    refusal: RefCell<Option<String>>,
    /// The name the table has on the server now, where it was renamed.
    renamed: RefCell<Option<String>>,
}

fn ready<T: 'static>(value: T) -> Option<Read<T>> {
    Some(Box::pin(std::future::ready(Ok(Arc::new(value)))))
}

impl Server for Shop {
    fn connected(&self, _: Uuid, _: &App) -> bool {
        true
    }

    fn table(&self, _: Uuid, _: &str, name: &str, _: &App) -> Option<Read<TableSchema>> {
        self.reads.set(self.reads.get() + 1);
        if self.renamed.borrow().as_deref().is_some_and(|new| new != name) {
            let gone: Result<Arc<TableSchema>, MetaError> = Err(MetaError::Failed(format!("{name} isn’t there")));
            return Some(Box::pin(std::future::ready(gone)));
        }
        ready(self.table.borrow().clone()?)
    }

    fn new_table(&self, connection: Uuid, schema: &str, cx: &App) -> Option<Read<TableSchema>> {
        self.table(connection, schema, "", cx)
    }

    fn key_targets(&self, _: Uuid, _: &App) -> Option<Read<Vec<KeyTarget>>> {
        ready(self.targets.borrow().clone())
    }

    fn name_taken(&self, _: Uuid, _: &str, name: &str, _: &App) -> Option<Answer<Result<bool, MetaError>>> {
        let taken = self.renamed.borrow().as_deref().map_or(self.taken.get(), |new| new == name);
        Some(Box::pin(std::future::ready(Ok(taken))))
    }

    fn check(&self, _: Uuid, _: &DraftCheck, _: &App) -> Option<Read<CheckAnswer>> {
        ready(self.found.borrow().clone().unwrap_or(CheckAnswer::Count(0)))
    }

    fn apply(&self, _: Uuid, plan: AlterPlan, _: EntityId, _: SharedString, _: &mut App) -> Running {
        self.applied.borrow_mut().push(plan.script());
        let (sender, events) = mpsc::unbounded_channel();
        *self.events.borrow_mut() = Some(sender);
        let (answer, report) = oneshot::channel();
        *self.answer.borrow_mut() = Some(answer);
        let steps = plan.steps.len();
        self.steps.set(steps);
        let report = Box::pin(async move {
            report.await.unwrap_or(ApplyReport { outcome: ApplyOutcome::Stopped, steps: vec![StepState::NotRun; steps], left_over: None })
        });
        let (stops, refusal) = (self.stops.clone(), self.refusal.borrow().clone());
        let stop = Rc::new(move |_: &mut App| {
            stops.set(stops.get() + 1);
            // The first press is told why; those on its heels are ignored.
            let pressed = match (&refusal, stops.get()) {
                (Some(words), 1) => Pressed::Said(words.clone()),
                (Some(_), _) => Pressed::Ignored,
                (None, _) => Pressed::Stopping,
            };
            let answer: Answer<Pressed> = Box::pin(std::future::ready(pressed));
            Some(answer)
        });
        Running { events, report, stop }
    }

    fn cancel_unavailable(&self, _: Uuid, _: &App) -> Option<(String, Vec<String>)> {
        None
    }
}

fn column(name: &str, kind: &str) -> SchemaColumn {
    SchemaColumn { name: name.into(), type_sql: kind.into(), nullable: true, ..SchemaColumn::default() }
}

fn orders(rights: Rights) -> TableSchema {
    let id = SchemaColumn { nullable: false, identity: Some(Identity::ByDefault), ..column("id", "bigint") };
    TableSchema {
        engine: Engine::Postgres,
        version: "17.2".into(),
        schema: "public".into(),
        name: "orders".into(),
        comment: None,
        columns: vec![id, column("total", "numeric(10,2)"), column("note", "text")],
        keys: vec![SchemaKey {
            name: "orders_pkey".into(),
            kind: KeyKind::Primary,
            columns: vec![KeyColumn { name: "id".into(), descending: false }],
            drop_only: None,
        }],
        row_estimate: Some(48_200),
        size_bytes: None,
        own_types: Vec::new(),
        rights,
        backslash_escapes: false,
        limits: Default::default(),
    }
}

struct Page {
    tab: Entity<EditSchemaTab>,
    shop: Rc<Shop>,
    /// How often the tab asked for its panel.
    shows: Rc<Cell<usize>>,
    vcx: VisualTestContext,
}

/// The tab beside its "What runs", as the window has them.
struct Beside {
    tab: Entity<EditSchemaTab>,
    _subscription: Subscription,
}

impl Render for Beside {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.tab.read(cx).panel().map(|(_, view)| view);
        h_flex()
            .size_full()
            .child(div().flex_1().min_w_0().h_full().child(self.tab.clone()))
            .child(div().w(px(PANEL)).h_full().children(panel))
    }
}

const PANEL: f32 = 420.;

fn setup(cx: &mut TestAppContext) {
    static CONFIG: OnceLock<PathBuf> = OnceLock::new();
    CONFIG.get_or_init(|| {
        let dir = std::env::temp_dir().join(format!("jnana-schema-tests-{}", std::process::id()));
        // SAFETY: set once, before any App of this process reads them.
        unsafe {
            std::env::set_var("JNANA_CONFIG_DIR", &dir);
            std::env::set_var("JNANA_NO_KEYCHAIN", "1");
            std::env::set_var("JNANA_NO_DISCOVERY", "1");
        }
        dir
    });
    cx.update(|cx| {
        gpui_kit::init(cx);
        jnana_ui::init(cx);
        jnana_connections::init(cx);
    });
}

/// public.orders' Edit schema tab, drawn and read.
fn page(cx: &mut TestAppContext, table: TableSchema, environment: Option<Environment>) -> Page {
    page_of(cx, "orders", table, environment)
}

/// Esc is the Cancel button, and a Cancel that stopped nothing says so.
#[gpui_kit::test]
fn esc_cancels_a_running_change_and_a_refusal_is_said(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    *p.shop.refusal.borrow_mut() = Some("app may not cancel on this server. Press Cancel again to close the connection.".into());
    p.rename(2, "customer_note");
    p.click("edit-schema-bar-apply");
    assert_eq!(p.shop.stops.get(), 0);
    p.press("escape");
    assert_eq!(p.shop.stops.get(), 1);
    assert!(p.said("edit-schema-bar-says").contains("may not cancel on this server"), "{:?}", p.said("edit-schema-bar-says"));
    // More presses at once change nothing.
    let told = p.said("edit-schema-bar-says");
    p.press("escape");
    p.press("escape");
    assert_eq!(p.said("edit-schema-bar-says"), told);
}

/// "Not known until the table is read" goes once it has been read; a
/// statement the server may still be running stays said.
#[gpui_kit::test]
fn what_is_unknown_is_cleared_by_the_read(cx: &mut TestAppContext) {
    for (message, after) in [
        ("The connection was lost.", None),
        ("The connection was closed. The statement may still run on the server.", Some("The statement may still run on the server")),
    ] {
        let mut p = page(cx, orders(Rights::Allowed), None);
        p.rename(2, "customer_note");
        p.click("edit-schema-bar-apply");
        let answer = p.shop.answer.borrow_mut().take().expect("running");
        let outcome = ApplyOutcome::Unknown { message: message.into() };
        assert!(answer.send(ApplyReport { outcome, steps: vec![StepState::Unknown], left_over: None }).is_ok());
        p.frames();
        let said = if p.there("edit-schema-bar-says") { p.said("edit-schema-bar-says") } else { String::new() };
        assert!(!said.contains("is not known until"), "{said:?}");
        let step = p.said("edit-schema-plan-step-0");
        assert!(!step.contains("is read again to see"), "read by now: {step:?}");
        assert!(after.is_none_or(|words| said.contains(words)), "{said:?}");
    }
}

/// A rename whose outcome isn't known took effect: the old name can't be
/// read, and the tab goes on with the new one.
#[gpui_kit::test]
fn a_rename_that_took_effect_unanswered_is_found_by_its_new_name(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click("edit-schema-title-0");
    p.input("order_lines");
    p.press("tab");
    p.press("escape");
    p.press("escape");
    p.click("edit-schema-bar-apply");
    *p.shop.table.borrow_mut() = Some(TableSchema { name: "order_lines".into(), ..orders(Rights::Allowed) });
    *p.shop.renamed.borrow_mut() = Some("order_lines".into());
    let answer = p.shop.answer.borrow_mut().take().expect("running");
    let outcome = ApplyOutcome::Unknown { message: "The connection was lost.".into() };
    assert!(answer.send(ApplyReport { outcome, steps: vec![StepState::Unknown], left_over: None }).is_ok());
    p.frames();
    assert_eq!(p.tab.read_with(&p.vcx, |tab, _| tab.title()), "order_lines");
    assert!(!p.there("edit-schema-failed"), "read by its new name");
}

/// The tab called `name`; an empty name is a new table.
fn page_of(cx: &mut TestAppContext, name: &'static str, table: TableSchema, environment: Option<Environment>) -> Page {
    setup(cx);
    cx.executor().allow_parking();
    let mut profile = ConnectionProfile::new(Engine::Postgres);
    profile.environment = environment;
    let id = profile.id;
    cx.update(|cx| ProfileStore::global(cx).update(cx, |s, cx| s.insert_for_test(profile, cx)));
    cx.update(|cx| ConnectionRegistry::global(cx).update(cx, |r, _| r.simulate_metadata(id)));
    let shop = Rc::new(Shop::default());
    *shop.table.borrow_mut() = Some(table);
    let server = shop.clone();
    let shows = Rc::new(Cell::new(0));
    let heard = shows.clone();
    let (handle, holder) = cx
        .update(|cx| {
            gpui_kit::open_window(Default::default(), cx, move |window, cx| {
                let tab = cx.new(|cx| EditSchemaTab::with_server(id, "public".into(), name.into(), server, window, cx));
                tab.update(cx, |tab, cx| tab.set_panel_shown(true, cx));
                cx.new(|cx| {
                    let _subscription = cx.subscribe(&tab, move |_, _, event, _| {
                        if *event == EditSchemaEvent::ShowRuns {
                            heard.set(heard.get() + 1);
                        }
                    });
                    Beside { tab, _subscription }
                })
            })
        })
        .expect("open the test window");
    let tab = cx.update(|cx| holder.read(cx).tab.clone());
    let vcx = VisualTestContext::from_window(handle, cx);
    vcx.simulate_resize(size(px(1400. + PANEL), px(900.)));
    let mut page = Page { tab, shop, shows, vcx };
    page.frames();
    page
}

impl Page {
    fn frames(&mut self) {
        for _ in 0..3 {
            self.vcx.update(|window, cx| window.render_frame(cx));
            self.vcx.run_until_parked();
        }
    }

    fn there(&mut self, id: &str) -> bool {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, _| window.try_find(id).is_some())
    }

    /// What a screen reader is told: a row or a cell by its label, words by
    /// their value.
    fn said(&mut self, id: &str) -> String {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, _| {
            let found = window.find(id);
            found.label().or_else(|| found.value()).unwrap_or_default().to_string()
        })
    }

    fn click(&mut self, id: &str) {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, cx| window.click(id, cx));
        self.frames();
    }

    fn double_click(&mut self, id: &str) {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, cx| window.double_click(id, cx));
        self.frames();
    }

    fn press(&mut self, key: &str) {
        self.vcx.update(|window, cx| window.press(key, cx));
        self.frames();
    }

    fn input(&mut self, text: &str) {
        self.vcx.update(|window, cx| window.input(text, cx));
        self.frames();
    }

    /// The name of column line `row` typed over and kept.
    fn rename(&mut self, row: usize, name: &str) {
        self.double_click(&cell(row, 1));
        self.input(name);
        self.press("tab");
        self.press("escape");
        self.press("escape");
    }

    fn question(&mut self) -> Option<SharedString> {
        self.tab.read_with(&self.vcx, |tab, _| tab.close_question())
    }

    /// A new line under the tab: 0 foreign keys, 1 indexes, 2 unique.
    fn add(&mut self, tab: usize) {
        self.click(&format!("edit-schema-kinds-tab-{tab}"));
        self.click("edit-schema-kinds-add");
    }

    /// What the tabs say of themselves.
    fn tabs(&mut self) -> Vec<String> {
        self.vcx.update(|window, _| window.find_all_by_role(Role::Tab).iter().filter_map(|tab| tab.label().map(str::to_string)).collect())
    }

    fn height(&mut self, id: &str) -> f32 {
        let id = ElementId::Name(id.to_string().into());
        self.vcx.update(|window, _| f32::from(window.find(id).bounds().size.height))
    }

    /// The words of the list's headings, in order.
    fn headings(&mut self) -> Vec<String> {
        (0..300).map(|n| format!("edit-schema-list-heading-{n}")).filter_map(|id| self.there(&id).then(|| self.said(&id))).collect()
    }
}

fn cell(row: usize, at: usize) -> String {
    format!("edit-schema-columns-cell-{row}-{at}")
}

#[gpui_kit::test]
fn typing_drop_and_undo_change_the_draft_and_the_statements_follow(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    assert_eq!(p.question(), None);
    p.rename(2, "customer_note");
    assert_eq!(p.said(&cell(2, 1)), "Name: customer_note, was note");
    assert_eq!(p.said("edit-schema-draft-says"), "1 change");
    assert!(p.said("edit-schema-plan-step-0").contains("Rename note to customer_note"));
    assert_eq!(p.question().as_deref(), Some("Discard 1 change to orders?"));
    p.click(&cell(1, 1));
    p.press(&format!("{SECONDARY}-backspace"));
    assert!(p.said("edit-schema-columns-row-1").starts_with("To be dropped. "));
    p.press(&format!("{SECONDARY}-z"));
    assert!(!p.said("edit-schema-columns-row-1").starts_with("To be dropped. "));
    p.press(&format!("{SECONDARY}-shift-z"));
    assert!(p.said("edit-schema-columns-row-1").starts_with("To be dropped. "));
}

#[gpui_kit::test]
fn on_oracle_a_plain_typed_name_shows_as_the_draft_holds_it(cx: &mut TestAppContext) {
    let table = TableSchema { engine: Engine::Oracle, version: "23.4".into(), ..orders(Rights::Allowed) };
    let mut p = page(cx, table, None);
    p.rename(2, "customer_note");
    assert_eq!(p.said(&cell(2, 1)), "Name: CUSTOMER_NOTE, was note");
}

#[gpui_kit::test]
fn enter_on_the_last_column_adds_one_which_goes_without_a_name(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(2, 1));
    p.press("enter");
    assert!(p.there("edit-schema-columns-row-3") && p.there("edit-schema-open"));
    p.press("escape");
    assert!(!p.there("edit-schema-columns-row-3"));
    assert_eq!(p.question(), None, "nothing left to undo or discard");
}

/// The sequence a real try lost a type in.
#[gpui_kit::test]
fn one_enter_takes_the_lit_type_and_keeps_it(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(2, 1));
    p.press("enter");
    p.input("packed_on");
    p.press("tab");
    p.input("date");
    p.press("enter");
    p.press("escape");
    assert_eq!(p.said(&cell(3, 1)), "Name: packed_on");
    assert_eq!(p.said(&cell(3, 2)), "Type: date");
    assert!(!p.there("edit-schema-columns-row-4"), "the line Enter went on to had no name");
}

#[gpui_kit::test]
fn tab_and_a_click_keep_the_entry_too_and_escape_keeps_what_was_typed(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(1, 2));
    p.input("bool");
    p.press("tab");
    p.press("escape");
    p.press("escape");
    // After the value, a type that can't be converted to says why.
    let said = p.said(&cell(1, 2));
    assert!(said.starts_with("Type: boolean, was numeric(10,2)"), "{said:?}");
    p.double_click(&cell(2, 2));
    p.input("uu");
    p.click("edit-schema-list-0");
    let said = p.said(&cell(2, 2));
    assert!(said.starts_with("Type: uuid, was text"), "{said:?}");
    p.double_click(&cell(2, 2));
    p.input("int");
    // The list closes and the text stays; the next Enter keeps it as typed.
    p.press("escape");
    p.press("enter");
    let said = p.said(&cell(2, 2));
    assert!(said.starts_with("Type: int, was text"), "{said:?}");
}

#[gpui_kit::test]
fn an_entry_that_needs_a_length_waits_for_it(cx: &mut TestAppContext) {
    let table = TableSchema { engine: Engine::MySql, version: "8.4.0".into(), ..orders(Rights::Allowed) };
    let mut p = page(cx, table, None);
    p.double_click(&cell(2, 2));
    p.input("varchar");
    p.press("enter");
    assert!(p.there("edit-schema-open"), "the field stays for the length");
    assert_eq!(p.question(), None, "nothing changes until it is kept");
    p.input("40");
    p.press("enter");
    assert_eq!(p.said(&cell(2, 2)), "Type: varchar(40), was text");
    // Left without its number, the old type comes back and the cell says why.
    p.double_click(&cell(2, 2));
    p.input("varchar");
    p.press("enter");
    p.press("tab");
    assert_eq!(p.said(&cell(2, 2)), "Type: varchar(40), was text. varchar(n) needs a number for n, so it is varchar(40) again.");
    assert!(p.question().is_some(), "only the change that was kept");
}

#[gpui_kit::test]
fn what_goes_with_a_dropped_column_and_what_refuses_it_are_said(cx: &mut TestAppContext) {
    let mut table = orders(Rights::Allowed);
    let hangs = |column: &str, kind, name: &str, refuses| Dependent { column: column.into(), kind, name: name.into(), refuses };
    table.limits.dependents = vec![
        hangs("total", DependentKind::Index, "orders_open_idx", false),
        hangs("note", DependentKind::Policy, "tenant_only", true),
    ];
    let mut p = page(cx, table, None);
    p.click(&cell(1, 1));
    p.press(&format!("{SECONDARY}-backspace"));
    let step = p.said("edit-schema-plan-step-0");
    assert!(step.contains("Also drops the index orders_open_idx, which uses it."), "the statement says {step:?}");
    p.press(&format!("{SECONDARY}-z"));
    p.click(&cell(2, 1));
    p.press(&format!("{SECONDARY}-backspace"));
    let refused = "Will be refused: the policy tenant_only uses it.";
    let warnings: Vec<String> = (0..3)
        .map(|n| format!("edit-schema-plan-warns-0-{n}"))
        .filter_map(|id| p.there(&id).then(|| p.said(&id)))
        .collect();
    assert!(warnings.iter().any(|words| words == refused), "the statement warns {warnings:?}");
}

/// A page over a server that offers couriers' key.
fn with_couriers(cx: &mut TestAppContext) -> Page {
    let mut p = page(cx, orders(Rights::Allowed), None);
    *p.shop.targets.borrow_mut() =
        vec![KeyTarget { schema: "public".into(), table: "couriers".into(), columns: vec!["id".into()], types: vec!["bigint".into()], primary: true }];
    p.tab.update(&mut p.vcx, |tab, cx| tab.refresh(cx));
    p.frames();
    p
}

#[gpui_kit::test]
fn a_target_typed_with_its_schema_is_found(cx: &mut TestAppContext) {
    let mut p = with_couriers(cx);
    p.double_click(&cell(1, 5));
    p.input("public.cour");
    p.press("enter");
    p.press("escape");
    assert!(p.said(&cell(1, 5)).starts_with("Points to: couriers.id"), "{:?}", p.said(&cell(1, 5)));
}

#[gpui_kit::test]
fn a_text_that_is_no_target_is_not_dropped_without_a_word(cx: &mut TestAppContext) {
    let mut p = with_couriers(cx);
    p.double_click(&cell(1, 5));
    p.input("nowhere");
    p.press("enter");
    p.press("enter");
    p.press("escape");
    let said = p.said(&cell(1, 5));
    assert!(said.contains("No key can point to “nowhere”"), "the cell says {said:?}");
}

#[gpui_kit::test]
fn a_new_table_opens_with_its_name_to_be_typed(cx: &mut TestAppContext) {
    let context = TableSchema { name: String::new(), columns: Vec::new(), keys: Vec::new(), ..orders(Rights::Allowed) };
    let mut p = page_of(cx, "", context, None);
    assert!(p.there("edit-schema-open"));
    p.input("gifts");
    p.press("tab");
    assert_eq!(p.tab.read_with(&p.vcx, |tab, _| tab.title()), "gifts");
}

/// What the server did otherwise, and what it said, stay to be read after the
/// run until the next edit.
#[gpui_kit::test]
fn what_the_server_said_and_made_otherwise_stays_until_the_next_edit(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(1, 2));
    p.input("numeric(12,2)");
    p.press("enter");
    p.press("escape");
    p.press("escape");
    p.click("edit-schema-bar-apply");
    let mut now = orders(Rights::Allowed);
    now.columns[1].type_sql = "numeric(12,4)".into();
    *p.shop.table.borrow_mut() = Some(now);
    let events = p.shop.events.borrow().clone().expect("running");
    assert!(events.send(ApplyEvent::Said { index: 0, messages: vec!["the value was rounded".into()] }).is_ok());
    let answer = p.shop.answer.borrow_mut().take().expect("running");
    let done = StepState::Done { elapsed: Duration::ZERO };
    assert!(answer.send(ApplyReport { outcome: ApplyOutcome::Applied, steps: vec![done], left_over: None }).is_ok());
    p.frames();
    assert_eq!(p.said("edit-schema-bar-says"), "Applied 1 change.");
    let differs = p.said("edit-schema-differs-0");
    assert!(differs.starts_with("total was made differently: the server has numeric(12,4)"), "{differs:?}");
    assert_eq!(p.said("edit-schema-plan-said-0-0"), "The server says: the value was rounded");
    p.click(&cell(2, 3));
    assert!(!p.there("edit-schema-differs-0"), "gone with the next edit");
}

#[gpui_kit::test]
fn a_type_postgres_wont_convert_is_said_beforehand(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(2, 2));
    p.input("integer");
    p.press("enter");
    let warnings: Vec<String> = (0..3)
        .map(|n| format!("edit-schema-plan-warns-0-{n}"))
        .filter_map(|id| p.there(&id).then(|| p.said(&id)))
        .collect();
    let words = "PostgreSQL can’t turn text into integer by itself; it needs a USING, which can be run in a terminal.";
    assert!(warnings.iter().any(|said| said == words), "the statement warns {warnings:?}");
}

#[gpui_kit::test]
fn an_index_mariadb_will_cut_is_said_beforehand(cx: &mut TestAppContext) {
    let mut table = TableSchema { engine: Engine::MySql, version: "11.4.2-MariaDB".into(), ..orders(Rights::Allowed) };
    table.columns[2].type_sql = "varchar(1000)".into();
    table.limits.index_key_bytes = Some(3072);
    table.limits.char_bytes = Some(4);
    let mut p = page(cx, table, None);
    p.add(1);
    p.input("note");
    p.press("enter");
    let warnings: Vec<String> = (0..3)
        .map(|n| format!("edit-schema-plan-warns-0-{n}"))
        .filter_map(|id| p.there(&id).then(|| p.said(&id)))
        .collect();
    let words = "MariaDB will index only the first 768 characters of note.";
    assert!(warnings.iter().any(|said| said == words), "the statement warns {warnings:?}");
}

/// What the first statement warns of.
fn warnings(p: &mut Page) -> Vec<String> {
    (0..4).map(|n| format!("edit-schema-plan-warns-0-{n}")).filter_map(|id| p.there(&id).then(|| p.said(&id))).collect()
}

/// A cell of a tab's sheet ("foreign", "indexes").
fn key_cell(sheet: &str, row: usize, at: usize) -> String {
    format!("edit-schema-{sheet}-cell-{row}-{at}")
}

#[gpui_kit::test]
fn a_comma_takes_the_lit_column_and_the_next_follows(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.add(1);
    p.input("tot,");
    p.input("no");
    p.press("enter");
    let said = p.said(&key_cell("indexes", 0, 0));
    assert!(said.starts_with("Columns: total, note"), "{said:?}");
}

#[gpui_kit::test]
fn a_foreign_key_goes_on_to_what_it_points_to_and_takes_a_rule_as_sql(cx: &mut TestAppContext) {
    let mut p = with_couriers(cx);
    p.add(0);
    p.input("total");
    p.press("enter");
    assert!(p.there("edit-schema-open"), "Points to is open");
    assert_eq!(p.said("edit-schema-plan-nothing-description"), "Choose what it points to.");
    p.input("cour");
    p.press("enter");
    p.double_click(&key_cell("foreign", 0, 2));
    p.input("cascade");
    p.press("enter");
    let said = p.said(&key_cell("foreign", 0, 2));
    assert!(said.starts_with("On delete: delete too (CASCADE)"), "{said:?}");
}

#[gpui_kit::test]
fn tab_rests_on_not_null_and_space_turns_it(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(2, 2));
    p.press("escape");
    p.double_click(&cell(2, 2));
    p.press("tab");
    assert!(!p.there("edit-schema-open"), "nothing to type at Not null");
    p.press("space");
    assert_eq!(p.said(&cell(2, 3)), "Not null: yes, was no");
    // On the closed box Tab is bound by the window to "next control": the
    // page has to take it, both ways.
    p.press("tab");
    assert!(p.there("edit-schema-open"), "on into the default");
    p.press("escape");
    p.click(&cell(2, 3));
    p.press("shift-tab");
    assert!(p.there("edit-schema-open"), "back into the type");
    p.press("enter");
    assert!(p.said(&cell(2, 2)).starts_with("Type: text"));
}

#[gpui_kit::test]
fn a_new_column_takes_the_type_of_the_key_it_points_to(cx: &mut TestAppContext) {
    let mut p = with_couriers(cx);
    p.double_click(&cell(2, 1));
    p.press("enter");
    p.input("courier_id");
    p.press("tab");
    p.press("escape");
    p.double_click(&cell(3, 5));
    p.input("cour");
    p.press("enter");
    p.press("escape");
    assert_eq!(p.said(&cell(3, 2)), "Type: bigint");
}

#[gpui_kit::test]
fn a_type_written_as_a_column_fills_its_cells(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(2, 2));
    p.input("varchar(40) not null default 'x y'");
    p.press("enter");
    assert_eq!(p.said(&cell(2, 2)), "Type: varchar(40), was text");
    assert_eq!(p.said(&cell(2, 3)), "Not null: yes, was no");
    assert!(p.said(&cell(2, 4)).starts_with("Default: 'x y'"));
}

/// A column with values: the types stand by what becomes of them. One just
/// added has none, so its list is plain.
#[gpui_kit::test]
fn types_are_grouped_by_fit_for_a_column_with_values_only(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(1, 2));
    let groups = p.headings();
    assert_eq!(groups.first().map(String::as_str), Some("Every value fits"), "{groups:?}");
    assert!(groups.iter().any(|group| group == "Can’t be converted as it is"), "{groups:?}");
    p.press("escape");
    p.press("escape");
    p.double_click(&cell(2, 1));
    p.press("enter");
    p.input("gift");
    p.press("tab");
    p.press("escape");
    p.press("escape");
    p.double_click(&cell(3, 2));
    let groups = p.headings();
    assert_eq!(groups.first().map(String::as_str), Some("In this table"), "{groups:?}");
    assert!(!groups.iter().any(|group| group == "Every value fits"), "{groups:?}");
}

#[gpui_kit::test]
fn a_type_that_wont_do_is_marked_and_counted_in_the_path_row(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.double_click(&cell(2, 2));
    p.input("integer");
    p.press("enter");
    p.press("escape");
    let said = p.said(&cell(2, 2));
    assert!(said.contains("USING"), "{said:?}");
    p.click(&cell(0, 1));
    p.click("edit-schema-draft-refusal");
    p.press("enter");
    assert!(p.there("edit-schema-open"), "the press went to the type, which opens");
}

/// A kept draft can hold what no cell lets be typed: a column with no type.
#[gpui_kit::test]
fn a_new_table_with_a_typeless_column_says_so_and_sends_nothing(cx: &mut TestAppContext) {
    let context = TableSchema { name: String::new(), columns: Vec::new(), keys: Vec::new(), ..orders(Rights::Allowed) };
    let mut draft = Draft::new_table(context.clone());
    draft.set_name("gifts");
    let column = draft.add_column();
    draft.set_column_name(column, "label");
    let mut p = page_of(cx, "", context, None);
    p.tab.update(&mut p.vcx, |tab, cx| {
        tab.set_panel_shown(false, cx);
        tab.set_kept_draft(&draft.to_saved(), cx);
    });
    p.frames();
    assert_eq!(p.said("edit-schema-draft-says"), "New table");
    assert!(p.there("edit-schema-draft-refusal") && p.there("edit-schema-draft-discard") && p.there("edit-schema-draft-review"));
    assert_eq!(p.said("edit-schema-plan-nothing-description"), "It needs a type.");
    assert!(p.tab.read_with(&p.vcx, |tab, _| tab.draft_to_save().is_some() && tab.changes() == 1));
    assert!(p.question().is_some());
    p.click(&cell(1, 1));
    p.press(&format!("{SECONDARY}-enter"));
    assert_eq!(p.shows.get(), 1);
    p.tab.update(&mut p.vcx, |tab, cx| tab.set_panel_shown(true, cx));
    p.frames();
    p.press(&format!("{SECONDARY}-enter"));
    p.click("edit-schema-bar-apply");
    assert!(p.shop.applied.borrow().is_empty());
}

#[gpui_kit::test]
fn a_table_that_exists_counts_a_change_that_has_no_plan(cx: &mut TestAppContext) {
    let mut draft = Draft::of(orders(Rights::Allowed));
    let column = draft.add_column();
    draft.set_column_name(column, "label");
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.tab.update(&mut p.vcx, |tab, cx| tab.set_kept_draft(&draft.to_saved(), cx));
    p.frames();
    assert_eq!(p.said("edit-schema-draft-says"), "1 change");
    assert!(p.there("edit-schema-draft-refusal") && p.there("edit-schema-draft-discard"));
    assert_eq!(p.said("edit-schema-plan-nothing-description"), "It needs a type.");
}

#[gpui_kit::test]
fn an_untouched_new_table_says_nothing(cx: &mut TestAppContext) {
    let context = TableSchema { name: String::new(), columns: Vec::new(), keys: Vec::new(), ..orders(Rights::Allowed) };
    let mut p = page_of(cx, "", context, None);
    assert!(!p.there("edit-schema-draft-says") && !p.there("edit-schema-bar-apply"));
    assert_eq!(p.tab.read_with(&p.vcx, |tab, _| (tab.draft_to_save(), tab.changes())), (None, 0));
}

#[gpui_kit::test]
fn a_bin_drops_a_line_and_the_way_back_stands_in_its_place(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.click("edit-schema-columns-drop-2");
    assert!(p.said("edit-schema-columns-row-2").starts_with("To be dropped. "));
    assert!(!p.there("edit-schema-columns-drop-2"));
    p.click("edit-schema-columns-undo-2");
    assert!(!p.said("edit-schema-columns-row-2").starts_with("To be dropped. "));
    assert!(p.there("edit-schema-columns-drop-2"));
    assert_eq!(p.question(), None);
}

/// A new index keeps a column that is then dropped, says so, and has it back
/// whole when the column is kept.
#[gpui_kit::test]
fn a_dropped_column_stays_in_a_new_index_until_it_is_kept(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.add(1);
    p.input("total,");
    p.input("note");
    p.press("enter");
    p.press("escape");
    let whole = p.said(&key_cell("indexes", 0, 0));
    p.click("edit-schema-columns-drop-2");
    let said = p.said(&key_cell("indexes", 0, 0));
    assert!(said.starts_with("Columns: total, note") && said.contains("note is dropped."), "{said:?}");
    assert!(p.there("edit-schema-draft-refusal"));
    let tabs = p.tabs();
    assert!(tabs.iter().any(|tab| tab == "Indexes, 1, changed, will be refused"), "{tabs:?}");
    assert_eq!(p.said("edit-schema-plan-nothing-description"), "note is dropped.");
    p.click("edit-schema-columns-undo-2");
    assert_eq!(p.said(&key_cell("indexes", 0, 0)), whole);
    assert!(!p.there("edit-schema-draft-refusal"));
}

#[gpui_kit::test]
fn a_tab_behind_says_what_changed_and_what_will_be_refused(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    *p.shop.found.borrow_mut() = Some(CheckAnswer::Count(2));
    p.add(2);
    p.input("note");
    p.press("enter");
    p.press("escape");
    p.click("edit-schema-kinds-tab-0");
    let tabs = p.tabs();
    assert!(tabs.iter().any(|tab| tab == "Unique, 1, changed, will be refused"), "{tabs:?}");
}

#[gpui_kit::test]
fn a_statement_brings_its_tab_forward(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.add(1);
    p.input("total");
    p.press("enter");
    p.press("escape");
    p.click("edit-schema-kinds-tab-0");
    assert!(!p.there("edit-schema-indexes-cell-0-0"));
    p.click("edit-schema-plan-does-0-0");
    assert!(p.there("edit-schema-indexes-cell-0-0"));
}

#[gpui_kit::test]
fn secondary_enter_shows_the_statements_first_and_sends_them_only_in_sight(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.rename(2, "customer_note");
    p.tab.update(&mut p.vcx, |tab, cx| tab.set_panel_shown(false, cx));
    p.frames();
    assert!(p.there("edit-schema-draft-review"));
    p.press(&format!("{SECONDARY}-enter"));
    assert_eq!((p.shows.get(), p.shop.applied.borrow().len()), (1, 0));
    p.tab.update(&mut p.vcx, |tab, cx| tab.set_panel_shown(true, cx));
    p.frames();
    assert!(!p.there("edit-schema-draft-review"));
    assert_eq!(p.tab.read_with(&p.vcx, |tab, _| (tab.statements(), tab.can_copy_sql())), (1, true));
    p.press(&format!("{SECONDARY}-enter"));
    assert_eq!(p.shop.applied.borrow().len(), 1);
}

#[gpui_kit::test]
fn the_keys_have_a_quarter_until_the_window_gives_another_share(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    let share = |p: &mut Page| p.height("edit-schema-split-lower") / p.height("edit-schema-split");
    let quarter = share(&mut p);
    assert!((quarter - 0.25).abs() < 0.02, "{quarter}");
    p.tab.update(&mut p.vcx, |tab, cx| tab.set_split_share(DraftShare::kept(Some(0.5)), cx));
    p.frames();
    let half = share(&mut p);
    assert!((half - 0.5).abs() < 0.02, "{half}");
}

#[gpui_kit::test]
fn enter_on_a_new_tables_name_opens_its_first_new_column(cx: &mut TestAppContext) {
    let context = TableSchema { name: String::new(), columns: Vec::new(), keys: Vec::new(), ..orders(Rights::Allowed) };
    let mut p = page_of(cx, "", context, None);
    p.input("gifts");
    p.press("enter");
    assert!(p.there("edit-schema-columns-row-1") && p.there("edit-schema-open"));
}

#[gpui_kit::test]
fn a_new_required_column_is_said_to_be_refused(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    *p.shop.found.borrow_mut() = Some(CheckAnswer::Count(1));
    p.double_click(&cell(2, 1));
    p.press("enter");
    p.input("gift");
    p.press("tab");
    p.press("escape");
    p.click(&cell(3, 3));
    let words = "orders has rows: give gift a default, or this will be refused.";
    let said = warnings(&mut p);
    assert!(said.iter().any(|said| said == words), "{said:?}");
}

#[gpui_kit::test]
fn mariadb_fills_the_rows_of_a_new_required_column_and_it_is_said(cx: &mut TestAppContext) {
    let table = TableSchema { engine: Engine::MySql, version: "11.4.2-MariaDB".into(), ..orders(Rights::Allowed) };
    let mut p = page(cx, table, None);
    *p.shop.found.borrow_mut() = Some(CheckAnswer::Count(1));
    p.double_click(&cell(2, 1));
    p.press("enter");
    p.input("gift");
    p.press("tab");
    p.press("escape");
    p.click(&cell(3, 3));
    let words = "orders has rows: MariaDB gives them '' in gift. Give it a default to choose the value.";
    let said = warnings(&mut p);
    assert!(said.iter().any(|said| said == words), "{said:?}");
}

#[gpui_kit::test]
fn a_warning_is_asked_about_again_on_refresh(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    *p.shop.found.borrow_mut() = Some(CheckAnswer::Count(2));
    p.click(&cell(2, 3));
    let words = "2 rows have no note, so this will be refused.";
    assert!(warnings(&mut p).iter().any(|said| said == words));
    // Fixed in another tab.
    *p.shop.found.borrow_mut() = None;
    p.tab.update(&mut p.vcx, |tab, cx| tab.refresh(cx));
    p.frames();
    assert!(!warnings(&mut p).iter().any(|said| said == words));
}

#[gpui_kit::test]
fn the_sheets_stay_locked_until_the_table_is_read_after_apply(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.rename(2, "customer_note");
    p.click("edit-schema-bar-apply");
    // The read after it doesn't come.
    *p.shop.table.borrow_mut() = None;
    let answer = p.shop.answer.borrow_mut().take().expect("running");
    let done = StepState::Done { elapsed: Duration::ZERO };
    assert!(answer.send(ApplyReport { outcome: ApplyOutcome::Applied, steps: vec![done], left_over: None }).is_ok());
    p.frames();
    assert!(p.there("edit-schema-columns-row-2"), "the sheets stay");
    assert_eq!(p.question(), None, "nothing waits");
    p.double_click(&cell(2, 1));
    assert!(!p.there("edit-schema-open"), "locked");
}

#[gpui_kit::test]
fn the_draft_is_kept_and_put_back(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.rename(2, "customer_note");
    let saved = p.tab.read_with(&p.vcx, |tab, _| tab.draft_to_save()).expect("a draft to keep");
    p.press(&format!("{SECONDARY}-z"));
    assert_eq!(p.tab.read_with(&p.vcx, |tab, _| tab.draft_to_save()), None);
    p.tab.update(&mut p.vcx, |tab, cx| tab.set_kept_draft(&saved, cx));
    p.frames();
    assert_eq!(p.said(&cell(2, 1)), "Name: customer_note, was note");
}

#[gpui_kit::test]
fn production_is_asked_before_anything_runs(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), Some(Environment::Production));
    p.rename(2, "customer_note");
    p.click("edit-schema-bar-apply");
    assert!(p.shop.applied.borrow().is_empty(), "asked first");
    assert!(p.there("edit-schema-bar-guard-cancel"), "no question; the bar says {:?}", p.said("edit-schema-bar-says"));
}

/// Pressed again and again, the key that asks never answers.
#[gpui_kit::test]
fn the_key_does_not_answer_the_question_on_production(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), Some(Environment::Production));
    p.rename(2, "customer_note");
    p.press(&format!("{SECONDARY}-enter"));
    assert!(p.there("edit-schema-bar-guard-confirm"), "asked first");
    for _ in 0..3 {
        p.press(&format!("{SECONDARY}-enter"));
        assert!(p.shop.applied.borrow().is_empty(), "nobody said yes");
    }
}

#[gpui_kit::test]
fn a_refused_statement_says_the_server_words_and_keeps_the_draft(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    p.rename(2, "customer_note");
    p.click("edit-schema-bar-apply");
    assert_eq!(p.shop.applied.borrow().len(), 1);
    assert!(p.tab.read_with(&p.vcx, |tab, _| tab.is_applying()));
    let answer = p.shop.answer.borrow_mut().take().expect("running");
    let failed = StepState::Failed { message: "must be owner of table orders".into(), lock_timeout: false };
    let outcome = ApplyOutcome::Failed { step: Some(0), message: "must be owner of table orders".into(), lock_timeout: false };
    assert!(answer.send(ApplyReport { outcome, steps: vec![failed], left_over: None }).is_ok());
    p.frames();
    assert!(!p.tab.read_with(&p.vcx, |tab, _| tab.is_applying()));
    let (step, bar) = (p.said("edit-schema-plan-step-0"), p.said("edit-schema-bar-says"));
    assert!(step.contains("failed"), "the statement says {step:?}");
    assert!(bar.starts_with("Nothing changed: the table is as it was."), "the bar says {bar:?}");
    assert_eq!(p.question().as_deref(), Some("Discard 1 change to orders?"));
}

#[gpui_kit::test]
fn what_a_check_found_is_said_once_at_a_refused_statement(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::Allowed), None);
    *p.shop.found.borrow_mut() = Some(CheckAnswer::Count(1));
    p.add(2);
    p.input("note");
    p.press("enter");
    p.press("escape");
    let found = |p: &mut Page| warnings(p).iter().filter(|words| words.contains("more than once")).count();
    assert_eq!(found(&mut p), 1);
    p.click("edit-schema-bar-apply");
    let answer = p.shop.answer.borrow_mut().take().expect("running");
    let failed = StepState::Failed { message: "could not create unique index".into(), lock_timeout: false };
    let outcome = ApplyOutcome::Failed { step: Some(0), message: "could not create unique index".into(), lock_timeout: false };
    assert!(answer.send(ApplyReport { outcome, steps: vec![failed], left_over: None }).is_ok());
    p.frames();
    assert_eq!(found(&mut p), 0, "it is what the refusal means now");
}

#[gpui_kit::test]
fn a_new_table_from_a_cut_off_run_is_looked_for_and_not_created_twice(cx: &mut TestAppContext) {
    let context = TableSchema { name: String::new(), columns: Vec::new(), keys: Vec::new(), ..orders(Rights::Allowed) };
    let mut draft = Draft::new_table(context.clone());
    draft.set_name("gifts");
    let saved = format!("unfinished:{}", draft.to_saved());
    let mut p = page_of(cx, "", context, None);
    p.shop.taken.set(true);
    p.tab.update(&mut p.vcx, |tab, cx| tab.set_kept_draft(&saved, cx));
    p.frames();
    assert!(p.said("edit-schema-taken").starts_with("public.gifts exists now."));
    assert_eq!(p.said("edit-schema-bar-says"), "public.gifts exists now: it is not created twice.");
    p.click("edit-schema-bar-apply");
    assert!(p.shop.applied.borrow().is_empty());
    *p.shop.table.borrow_mut() = Some(TableSchema { name: "gifts".into(), ..orders(Rights::Allowed) });
    p.click("edit-schema-open-it");
    assert_eq!(p.tab.read_with(&p.vcx, |tab, _| (tab.name().clone(), tab.changes())), ("gifts".into(), 0));
}

#[gpui_kit::test]
fn after_a_failure_what_ran_is_no_longer_waiting_however_the_server_wrote_it(cx: &mut TestAppContext) {
    let table = TableSchema { engine: Engine::MySql, version: "8.4.0".into(), ..orders(Rights::Allowed) };
    let mut p = page(cx, table.clone(), None);
    // The total's type, then an index on it.
    p.double_click(&cell(1, 2));
    p.input("int");
    p.press("enter");
    p.press("escape");
    p.add(1);
    p.input("total");
    p.press("enter");
    assert_eq!(p.question().as_deref(), Some("Discard 2 changes to orders?"));
    p.click("edit-schema-bar-apply");
    assert_eq!(p.shop.steps.get(), 2);
    // The server writes the type its own way.
    let mut now = table;
    now.columns[1].type_sql = "int(11)".into();
    *p.shop.table.borrow_mut() = Some(now);
    let answer = p.shop.answer.borrow_mut().take().expect("running");
    let done = StepState::Done { elapsed: Duration::ZERO };
    let failed = StepState::Failed { message: "Duplicate key name".into(), lock_timeout: false };
    let outcome = ApplyOutcome::Failed { step: Some(1), message: "Duplicate key name".into(), lock_timeout: false };
    assert!(answer.send(ApplyReport { outcome, steps: vec![done, failed], left_over: None }).is_ok());
    p.frames();
    assert_eq!(p.question().as_deref(), Some("Discard 1 change to orders?"), "only the index is left");
}

#[gpui_kit::test]
fn who_may_not_change_the_table_can_still_draft(cx: &mut TestAppContext) {
    let mut p = page(cx, orders(Rights::NotOwner { owner: "app_owner".into() }), None);
    // Said on opening, before any work.
    assert!(p.said("edit-schema-bar-says").starts_with("Only app_owner can change orders."));
    p.rename(2, "customer_note");
    assert_eq!(p.said("edit-schema-bar-says"), "Only app_owner can change orders. You can draft and copy the SQL.");
    assert_eq!(p.said("edit-schema-draft-says"), "Only app_owner can change orders. You can draft and copy the SQL.");
    p.click("edit-schema-bar-apply");
    assert!(p.shop.applied.borrow().is_empty());
}
