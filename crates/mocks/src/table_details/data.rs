//! The tables of board `table-details`: their columns, keys, use and size, and
//! the connection's list of them. All made up.
//!
//! Not here: how any of it is drawn, or which table is shown (`super`).

use std::rc::Rc;

use gpui_kit::SharedString;
use jnana_db::ObjectKind;

/// The schemas the list goes through, the session's first.
pub(super) const SCHEMAS: [&str; 3] = ["public", "audit", "archive"];

pub(super) struct Column {
    pub name: SharedString,
    pub data_type: &'static str,
    pub nullable: bool,
    pub primary: bool,
    /// The table and column its foreign key leads to.
    pub leads: Option<(&'static str, &'static str)>,
    pub default: &'static str,
    pub comment: &'static str,
}

impl Column {
    fn new(name: impl Into<SharedString>, data_type: &'static str) -> Self {
        Self { name: name.into(), data_type, nullable: false, primary: false, leads: None, default: "", comment: "" }
    }

    fn null(mut self) -> Self {
        self.nullable = true;
        self
    }

    fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    fn to(mut self, table: &'static str) -> Self {
        self.leads = Some((table, "id"));
        self
    }

    fn default(mut self, default: &'static str) -> Self {
        self.default = default;
        self
    }

    fn comment(mut self, comment: &'static str) -> Self {
        self.comment = comment;
        self
    }
}

/// What a line of "Keys & indexes" is about.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Group {
    LeadsTo,
    PointsHere,
    Index,
    Check,
}

pub(super) struct Key {
    pub group: Group,
    /// Its columns, or a check's condition.
    pub over: &'static str,
    /// The table at the other end of a foreign key.
    pub table: Option<&'static str>,
    pub said: &'static str,
    pub primary: bool,
    pub size: &'static str,
}

const fn key(group: Group, over: &'static str, table: Option<&'static str>, said: &'static str, size: &'static str) -> Key {
    Key { group, over, table, said, primary: false, size }
}

const ORDER_KEYS: &[Key] = &[
    key(Group::LeadsTo, "customer_id", Some("customers"), "orders_customer_id_fkey · refuses a delete there", ""),
    key(Group::LeadsTo, "courier_id", Some("couriers"), "orders_courier_id_fkey · set to null on a delete there", ""),
    key(Group::PointsHere, "order_id", Some("order_lines"), "order_lines_order_id_fkey", ""),
    key(Group::PointsHere, "order_id", Some("refunds"), "refunds_order_id_fkey", ""),
    Key { group: Group::Index, over: "id", table: None, said: "orders_pkey · primary key", primary: true, size: "720 kB" },
    key(Group::Index, "customer_id, placed_at DESC", None, "orders_customer_placed_idx", "1.1 MB"),
    key(Group::Index, "external_ref", None, "orders_external_ref_key · unique", "640 kB"),
    key(Group::Check, "total >= 0", None, "orders_total_check", ""),
];

pub(super) struct Table {
    pub schema: &'static str,
    pub name: SharedString,
    pub kind: ObjectKind,
    pub columns: Vec<Column>,
    /// The columns used most and how often, most first.
    pub used: Vec<(&'static str, u32)>,
    pub facts: &'static [&'static str],
    pub keys: &'static [Key],
}

impl Table {
    fn new(name: &str, columns: Vec<Column>) -> Self {
        let (schema, kind) = LISTED.iter().find(|l| l.name == name).map_or(("archive", ObjectKind::Table), |l| (l.schema, l.kind));
        Self { schema, name: SharedString::from(name.to_string()), kind, columns, used: Vec::new(), facts: &["1.2k rows", "180 kB"], keys: &[] }
    }

    fn used(mut self, used: &[(&'static str, u32)]) -> Self {
        self.used = used.to_vec();
        self
    }

    fn facts(mut self, facts: &'static [&'static str]) -> Self {
        self.facts = facts;
        self
    }

    fn keys(mut self, keys: &'static [Key]) -> Self {
        self.keys = keys;
        self
    }

    pub fn column(&self, name: &str) -> Option<&Column> {
        self.columns.iter().find(|c| c.name == name)
    }
}

/// The parts names of the wide tables are put together from.
const LEGS: [&str; 6] = ["pickup", "hub", "transfer", "customs", "delivery", "return"];

fn shipments() -> Vec<Column> {
    let mut columns = vec![
        Column::new("id", "bigint").primary(),
        Column::new("order_id", "bigint").to("orders"),
        Column::new("courier_id", "bigint").to("couriers").null(),
        Column::new("tracking_code", "text"),
    ];
    for leg in LEGS {
        columns.push(Column::new(format!("{leg}_planned_at"), "timestamp with time zone").null());
        columns.push(Column::new(format!("{leg}_at"), "timestamp with time zone").null());
        columns.push(Column::new(format!("{leg}_city"), "text").null());
        columns.push(Column::new(format!("{leg}_cost"), "numeric(10,2)").null());
        columns.push(Column::new(format!("{leg}_signed"), "boolean").default("false"));
        columns.push(Column::new(format!("{leg}_note"), "text").null());
    }
    columns
}

fn readings() -> Vec<Column> {
    let mut columns = vec![Column::new("id", "bigint").primary(), Column::new("taken_at", "timestamp with time zone")];
    columns.extend((1..199).map(|n| Column::new(format!("sensor_{n:03}"), if n % 9 == 0 { "boolean" } else { "double precision" }).null()));
    columns
}

/// The table of that name.
pub(super) fn table(name: &str) -> Rc<Table> {
    Rc::new(match name {
        "orders" => Table::new(
            name,
            vec![
                Column::new("id", "bigint").primary().default("nextval('orders_id_seq')"),
                Column::new("customer_id", "bigint").to("customers"),
                Column::new("courier_id", "bigint").to("couriers").null(),
                Column::new("status", "text").default("'pending'").comment("pending, paid, packed, shipped or held"),
                Column::new("total", "numeric(10,2)").comment("Tax included"),
                Column::new("currency", "character(3)").default("'EUR'"),
                Column::new("is_gift", "boolean").default("false"),
                Column::new("shipping_address", "jsonb").null(),
                Column::new("note", "text").null(),
                Column::new("external_ref", "uuid").null(),
                Column::new("placed_at", "timestamp with time zone").default("now()"),
                Column::new("delivered_at", "timestamp with time zone").null(),
            ],
        )
        .used(&[("status", 48), ("placed_at", 31), ("customer_id", 22), ("total", 17), ("id", 9)])
        .facts(&["12k rows", "2.4 MB"])
        .keys(ORDER_KEYS),
        "customers" => Table::new(
            name,
            vec![
                Column::new("id", "bigint").primary(),
                Column::new("full_name", "text"),
                Column::new("email", "text").comment("Unique, without case"),
                Column::new("country", "character(2)"),
                Column::new("is_active", "boolean").default("true"),
                Column::new("created_at", "timestamp with time zone").default("now()"),
            ],
        )
        .used(&[("email", 14), ("country", 6)])
        .facts(&["3.2k rows", "610 kB"]),
        "shipments" => Table::new(name, shipments()).used(&[("tracking_code", 12), ("delivery_at", 7), ("order_id", 2)]).facts(&["41k rows", "18 MB"]),
        "sensor_readings" => Table::new(name, readings()).used(&[("taken_at", 85), ("sensor_014", 40), ("sensor_015", 40), ("sensor_120", 4), ("id", 1)]).facts(&["9.6M rows", "7.1 GB"]),
        "order_totals" => Table::new(
            name,
            vec![
                Column::new("order_id", "bigint").null(),
                Column::new("lines", "bigint").null(),
                Column::new("net", "numeric").null(),
                Column::new("tax", "numeric").null(),
                Column::new("gross", "numeric").null(),
            ],
        )
        .facts(&[]),
        "order_lines" | "refunds" => {
            Table::new(name, vec![Column::new("id", "bigint").primary(), Column::new("order_id", "bigint").to("orders"), Column::new("amount", "numeric(10,2)")])
        }
        _ => Table::new(name, vec![Column::new("id", "bigint").primary(), Column::new("name", "text"), Column::new("created_at", "timestamp with time zone")]),
    })
}

/// A line of the connection's list.
#[derive(Clone)]
pub(super) struct Listed {
    pub schema: &'static str,
    pub name: &'static str,
    pub kind: ObjectKind,
    /// It is open in a tab.
    pub open: bool,
    /// Opens and runs in the last 30 days.
    pub opened: u32,
}

const fn listed(schema: &'static str, name: &'static str, kind: ObjectKind, open: bool, opened: u32) -> Listed {
    Listed { schema, name, kind, open, opened }
}

pub(super) const LISTED: &[Listed] = &[
    listed("public", "addresses", ObjectKind::Table, false, 0),
    listed("public", "couriers", ObjectKind::Table, false, 4),
    listed("public", "customers", ObjectKind::Table, true, 21),
    listed("public", "order_lines", ObjectKind::Table, false, 2),
    listed("public", "order_totals", ObjectKind::View, false, 14),
    listed("public", "orders", ObjectKind::Table, true, 38),
    listed("public", "refund_reasons", ObjectKind::Table, false, 0),
    listed("public", "refunds", ObjectKind::Table, false, 9),
    listed("public", "revenue_by_month", ObjectKind::MaterializedView, false, 1),
    listed("public", "sensor_readings", ObjectKind::Table, false, 1),
    listed("public", "shipments", ObjectKind::Table, false, 3),
    listed("audit", "orders", ObjectKind::Table, false, 0),
    listed("audit", "refund_changes", ObjectKind::Table, false, 0),
];

/// Tables of the archive, numbered: enough that the list must be virtual.
pub(super) const ARCHIVED: usize = 1200;

pub(super) fn archived(n: usize) -> SharedString {
    format!("orders_{}_{:02}_part_{:02}", 2016 + n / 120, n / 10 % 12 + 1, n % 10 + 1).into()
}
