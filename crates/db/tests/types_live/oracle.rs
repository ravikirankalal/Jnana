//! Oracle Free 23's types and values, and its forms of the runner's SQL.
//!
//! Not here: the runner (`run`), other engines.
//!
//! Oracle has no one cast to text that writes what a client shows. Temporal,
//! RAW, BOOLEAN and ROWID columns name theirs (`shown_as`); for the rest the
//! server's "own text" is the cell itself, so the way `shown` says nothing for
//! them and `literal`, `edit` and `sql` (compared on the server) decide.

use super::report::Way;
use super::spec::{Expected, Same, SameName, Spec, Type, Variant, ty};

pub fn spec() -> Spec {
    Spec {
        types: TYPES,
        excluded: &[
            ("LONG", "deprecated; no WHERE can compare it"),
            ("LONG RAW", "deprecated; no WHERE can compare it"),
        ],
        catalog_types: "",
        documented: DOCUMENTED,
        major_version: "SELECT TO_NUMBER(REGEXP_SUBSTR(version, '^[0-9]+')) FROM product_component_version \
                        WHERE product LIKE 'Oracle%' AND ROWNUM = 1",
        schema: "SELECT SYS_CONTEXT('USERENV', 'CURRENT_SCHEMA') FROM dual",
        setup: &[
            "CREATE TYPE jnana_ty_pt AS OBJECT (x NUMBER, y NUMBER);",
            "CREATE TYPE jnana_ty_va AS VARRAY(10) OF NUMBER;",
            "CREATE TYPE jnana_ty_nt AS TABLE OF NUMBER;",
        ],
        teardown: &[
            "DROP TABLE IF EXISTS jnana_ty_offer PURGE",
            "DROP TABLE IF EXISTS jnana_ty_same PURGE",
            "DROP TYPE IF EXISTS jnana_ty_pt FORCE",
            "DROP TYPE IF EXISTS jnana_ty_va FORCE",
            "DROP TYPE IF EXISTS jnana_ty_nt FORCE",
        ],
        // Every fixture names its formats and zones.
        fixture_set: &[],
        fixture_reset: &[],
        variants: &[
            Variant { name: "default", set: &[], reset: &[], sql: false, keys: false },
            Variant {
                name: "nls",
                set: &[
                    "ALTER SESSION SET NLS_LANGUAGE = 'GERMAN'",
                    "ALTER SESSION SET NLS_DATE_FORMAT = 'DD/MM/YY'",
                    "ALTER SESSION SET NLS_TIMESTAMP_FORMAT = 'DD/MM/YY HH24:MI'",
                    "ALTER SESSION SET NLS_NUMERIC_CHARACTERS = ',.'",
                ],
                reset: &[
                    "ALTER SESSION SET NLS_LANGUAGE = 'AMERICAN'",
                    "ALTER SESSION SET NLS_DATE_FORMAT = 'DD-MON-RR'",
                    "ALTER SESSION SET NLS_TIMESTAMP_FORMAT = 'DD-MON-RR HH.MI.SSXFF AM'",
                    "ALTER SESSION SET NLS_NUMERIC_CHARACTERS = '.,'",
                ],
                sql: true,
                keys: true,
            },
            Variant {
                name: "zone",
                set: &["ALTER SESSION SET TIME_ZONE = 'Europe/London'"],
                reset: &["ALTER SESSION SET TIME_ZONE = LOCAL"],
                sql: true,
                keys: true,
            },
        ],
        same_name_setup: &[],
        same_names: SAME_NAMES,
        expected: EXPECTED,
        misfits: &[
            ("number(10,2)", "1.005"),
            ("number(19,0)", "1.5"),
            ("binary_float", "0.1000000001"),
            ("char(5)", "abcdefgh"),
            ("char(5)", ""),
            ("varchar2", ""),
            ("date", "2026-01-02 03:04:05.9"),
            ("timestamp(0)", "2026-01-02 03:04:05.6"),
        ],
        text: |v| v.to_string(),
        same,
        drop_table: |name| format!("DROP TABLE IF EXISTS {name} PURGE"),
        stored: |name| name.to_ascii_uppercase(),
        column_type,
        name_is,
        offered_is,
        grid_name_is,
    }
}

/// DECODE takes NULL as equal to NULL.
fn same(ty: &Type, column: &str, other: &str) -> String {
    match ty.same {
        Same::Value => format!("DECODE({column}, {other}, 1, 0) = 1"),
        Same::Text => {
            let form = |v: &str| ty.shown.map_or_else(|| v.to_string(), |s| s.replace("{v}", v));
            format!("DECODE({}, {}, 1, 0) = 1", form(column), form(&format!("CAST({other} AS {})", ty.sql)))
        }
        Same::Json => format!("JSON_EQUAL({column}, {other})"),
        Same::Lob => format!("DBMS_LOB.COMPARE({column}, {other}) = 0"),
    }
}

/// The column's line in the DDL the server writes, and the dictionary's name.
fn column_type(schema: &str, table: &str, column: &str) -> String {
    let column = column.to_ascii_uppercase();
    format!(
        "SELECT REGEXP_REPLACE(TRIM(TO_CHAR(REGEXP_SUBSTR(DBMS_METADATA.GET_DDL('TABLE', '{table}', '{schema}'), \
         '\"{column}\" (.*)', 1, 1, NULL, 1))), ',? *$', ''), data_type \
         FROM all_tab_columns WHERE owner = '{schema}' AND table_name = '{table}' AND column_name = '{column}'"
    )
}

/// Without quotes, spacing and the BYTE that DBMS_METADATA always writes.
fn plain(name: &str) -> String {
    name.to_ascii_uppercase().replace(" BYTE", "").replace('"', "").split_whitespace().collect()
}

fn name_is(server: &str, said: &str) -> bool {
    let (server, said) = (plain(server), plain(said));
    // A type of the schema's own is named with its owner in the DDL.
    server == said || server.split_once('.').is_some_and(|(_, bare)| bare == said)
}

fn offered_is(server: &str, offered: &str) -> bool {
    let (server, offered) = (plain(server), plain(offered));
    server == offered || server == offered.replace(')', ",0)") || (offered == "TIMESTAMP" && server == "TIMESTAMP(6)")
}

/// The header has no sizes: the names without their brackets.
fn grid_name_is(grid: &str, bare: &str) -> bool {
    fn base(name: &str) -> String {
        let mut depth = 0;
        let kept: String = name
            .chars()
            .filter(|&c| {
                depth += i32::from(c == '(') - i32::from(c == ')');
                depth == 0 && c != ')'
            })
            .collect();
        plain(&kept)
    }
    base(grid) == base(bare)
}

const OBJECT_HEADER: &str = "the protocol names every object OBJECT";
const INLINE_CLOB: &str = "a CLOB comes with its row, where an empty one can't be told from NULL";

const EXPECTED: &[Expected] = &[
    Expected { ty: "timestamp tz", way: Way::Shown, value: "region", why: "a zone by region shows its moment in UTC, then the region's name" },
    Expected { ty: "float", way: Way::Grid, value: "header", why: "a FLOAT is sent as NUMBER" },
    Expected { ty: "clob", way: Way::Shown, value: "empty", why: INLINE_CLOB },
    Expected { ty: "clob", way: Way::Literal, value: "empty", why: INLINE_CLOB },
    Expected { ty: "clob", way: Way::Edit, value: "empty", why: INLINE_CLOB },
    Expected { ty: "clob", way: Way::Sql, value: "empty", why: INLINE_CLOB },
    Expected { ty: "object", way: Way::Grid, value: "header", why: OBJECT_HEADER },
    Expected { ty: "varray", way: Way::Grid, value: "header", why: OBJECT_HEADER },
    Expected { ty: "nested table", way: Way::Grid, value: "header", why: OBJECT_HEADER },
    Expected { ty: "xmltype", way: Way::Grid, value: "header", why: OBJECT_HEADER },
    Expected { ty: "timestamp ltz", way: Way::Shown, value: "first 01:30", why: "the repeated hour carries its offset" },
    Expected { ty: "timestamp ltz", way: Way::Shown, value: "second 01:30", why: "the repeated hour carries its offset" },
];

const fn same_name(name: &'static str, sql: &'static str, input: &'static str, shown: Option<&'static str>, note: &'static str) -> SameName {
    SameName { name, sql, input, shown, note }
}

const SAME_NAMES: &[SameName] = &[
    same_name("DATE", "DATE", "DATE '2026-01-02'", Some("2026-01-02 00:00:00"), "has a time of day; the others' DATE has none"),
    same_name("TIMESTAMP", "TIMESTAMP", "TIMESTAMP '2026-01-02 03:04:05'", Some("2026-01-02 03:04:05.000000"), "no zone, 6 digits"),
    same_name(
        "TIMESTAMPTZ",
        "TIMESTAMP WITH TIME ZONE",
        "TIMESTAMP '2026-01-02 03:04:05 +05:30'",
        Some("2026-01-02 03:04:05.000000 +05:30"),
        "keeps the offset; PostgreSQL converts",
    ),
    same_name("FLOAT", "FLOAT", "0.1", Some("0.1"), "a NUMBER with binary precision, exact 0.1"),
    same_name("REAL", "REAL", "0.1", Some("0.1"), "a NUMBER too"),
    same_name("DECIMAL", "DECIMAL", "1.5", Some("2"), "NUMBER(38,0), so it rounds as MySQL's does"),
    same_name("BOOLEAN", "BOOLEAN", "TRUE", Some("true"), "23's own type"),
    same_name("CHAR", "CHAR(4)", "'a'", Some("a   "), "padded"),
    same_name("VARCHAR empty", "VARCHAR2(5)", "''", None, "'' is NULL; elsewhere it is a value"),
];

const DOCUMENTED: &[&str] = &[
    "NUMBER", "FLOAT", "BINARY_FLOAT", "BINARY_DOUBLE", "CHAR", "NCHAR", "VARCHAR2", "NVARCHAR2", "CLOB", "NCLOB", "BLOB", "BFILE",
    "RAW", "LONG", "LONG RAW", "DATE", "TIMESTAMP", "TIMESTAMP WITH TIME ZONE", "TIMESTAMP WITH LOCAL TIME ZONE",
    "INTERVAL YEAR TO MONTH", "INTERVAL DAY TO SECOND", "ROWID", "UROWID", "BOOLEAN", "JSON", "VECTOR", "XMLTYPE", "OBJECT", "VARRAY",
    "NESTED TABLE",
];

const DATE_FORM: &str = "LTRIM(TO_CHAR({v}, 'SYYYY-MM-DD HH24:MI:SS'))";

const TYPES: &[Type] = &[
    ty(
        "number",
        &[
            ("zero", "0"), ("negative half", "-0.5"), ("38 digits", "99999999999999999999999999999999999999"),
            ("39 digits", "123456789012345678901234567890.123456789"), ("third", "1/3"), ("1e125", "1e125"), ("1e-130", "1e-130"),
            // An odd count of zeros after the point.
            ("hundredths", "0.05"), ("negative small", "-0.0001"),
        ],
    )
    .covers("NUMBER"),
    ty("number(10,2)", &[("largest", "99999999.99"), ("zero", "0")]).covers("NUMBER"),
    ty("number(19,0)", &[("large", "9223372036854775807"), ("next", "9223372036854775806")]).covers("NUMBER"),
    ty("float", &[("tenth", "0.1"), ("large", "1e100")]).covers("FLOAT"),
    ty(
        "binary_float",
        &[
            ("tenth", "0.1f"), ("largest", "3.40282347e38f"), ("smallest", "1.4e-45f"), ("minus zero", "-0f"),
            ("nan", "BINARY_FLOAT_NAN"), ("infinity", "BINARY_FLOAT_INFINITY"), ("minus infinity", "-BINARY_FLOAT_INFINITY"),
        ],
    )
    .covers("BINARY_FLOAT"),
    ty(
        "binary_double",
        &[
            ("sum", "0.1d + 0.2d"), ("largest", "1.7976931348623157e308d"), ("smallest", "4.9e-324d"),
            ("nan", "BINARY_DOUBLE_NAN"), ("infinity", "BINARY_DOUBLE_INFINITY"),
        ],
    )
    .covers("BINARY_DOUBLE"),
    ty("char(5)", &[("one letter", "'a'"), ("two", "'ab'"), ("spaces after", "'b  '"), ("leading space", "' a'"), ("full", "'abcde'")])
        .covers("CHAR"),
    ty("nchar(5)", &[("letter", "N'a'"), ("accent", "N'é'")]).covers("NCHAR"),
    ty(
        "varchar2",
        &[
            ("plain", "'a'"), ("spaces after", "'a '"), ("quotes", "'O''Brien \"x\"'"), ("backslashes", "'a\\b\\\\c\\'"),
            ("lines", "'a' || CHR(10) || 'b' || CHR(13) || CHR(9)"), ("emoji", "'😀 日本語 é ß'"), ("zero byte", "'a' || CHR(0) || 'b'"),
            ("word NULL", "'NULL'"), ("like signs", "'50%_off!'"), ("marker words", "'<not shown: x>'"),
        ],
    )
    .written("VARCHAR2(40)")
    .covers("VARCHAR2"),
    // Bound values: over 252 bytes they go in chunks, over 1000 characters
    // each way of announcing them is one.
    ty("varchar2(4000)", &[("253", "RPAD('a', 253, 'a')"), ("1000", "RPAD('b', 1000, 'b')"), ("huge", "RPAD('x', 4000, 'x')")])
        .covers("VARCHAR2"),
    ty("nvarchar2(20)", &[("plain", "N'日本'"), ("spaces after", "N'a '")]).covers("NVARCHAR2"),
    ty("raw(2000)", &[("zero", "HEXTORAW('00')"), ("bytes", "HEXTORAW('DEADBEEF00')"), ("huge", "HEXTORAW(RPAD('AB', 4000, 'AB'))")])
        .covers("RAW")
        .shown_as("RAWTOHEX({v})"),
    ty(
        "date",
        &[
            ("with time", "TO_DATE('2026-12-04 18:31:49', 'YYYY-MM-DD HH24:MI:SS')"), ("midnight", "DATE '2026-12-04'"),
            ("first", "DATE '0001-01-01'"), ("last", "TO_DATE('9999-12-31 23:59:59', 'YYYY-MM-DD HH24:MI:SS')"),
            ("bc", "TO_DATE('-0044-03-15', 'SYYYY-MM-DD')"),
        ],
    )
    .covers("DATE")
    .shown_as(DATE_FORM),
    ty("timestamp(0)", &[("seconds", "TIMESTAMP '2026-01-02 03:04:05'")]).covers("TIMESTAMP").shown_as(DATE_FORM),
    ty("timestamp(3)", &[("millis", "TIMESTAMP '2026-01-02 03:04:05.123'")])
        .covers("TIMESTAMP")
        .shown_as("LTRIM(TO_CHAR({v}, 'SYYYY-MM-DD HH24:MI:SS.FF3'))"),
    ty("timestamp(6)", &[("micros", "TIMESTAMP '2026-01-02 03:04:05.123456'"), ("autumn hour", "TIMESTAMP '2026-10-25 01:30:00'")])
        .covers("TIMESTAMP")
        .shown_as("LTRIM(TO_CHAR({v}, 'SYYYY-MM-DD HH24:MI:SS.FF6'))"),
    // Two keys a microsecond apart only after the sixth digit.
    ty("timestamp(9)", &[("micros", "TIMESTAMP '2026-01-02 03:04:05.123456000'"), ("nanos", "TIMESTAMP '2026-01-02 03:04:05.123456789'")])
        .covers("TIMESTAMP")
        .shown_as("LTRIM(TO_CHAR({v}, 'SYYYY-MM-DD HH24:MI:SS.FF9'))"),
    ty(
        "timestamp tz",
        &[
            ("first 01:30", "TIMESTAMP '2026-10-25 01:30:00 +01:00'"), ("second 01:30", "TIMESTAMP '2026-10-25 01:30:00 +00:00'"),
            ("region", "TIMESTAMP '2026-07-01 12:00:00 Europe/London'"), ("west", "TIMESTAMP '2026-12-31 23:30:00 -03:30'"),
        ],
    )
    .written("TIMESTAMP(6) WITH TIME ZONE")
    .covers("TIMESTAMP WITH TIME ZONE")
    .by_text()
    .shown_as("LTRIM(TO_CHAR({v}, 'SYYYY-MM-DD HH24:MI:SS.FF6 TZR'))"),
    ty(
        "timestamp ltz",
        &[
            ("first 01:30", "TIMESTAMP '2026-10-25 00:30:00 +00:00'"), ("second 01:30", "TIMESTAMP '2026-10-25 01:30:00 +00:00'"),
            ("summer", "TIMESTAMP '2026-07-01 12:00:00.5 +00:00'"),
        ],
    )
    .written("TIMESTAMP(6) WITH LOCAL TIME ZONE")
    .covers("TIMESTAMP WITH LOCAL TIME ZONE")
    .shown_as("LTRIM(TO_CHAR({v}, 'SYYYY-MM-DD HH24:MI:SS.FF6'))"),
    ty("interval ym", &[("plain", "INTERVAL '1-2' YEAR TO MONTH"), ("negative", "INTERVAL '-1234-11' YEAR(4) TO MONTH")])
        .written("INTERVAL YEAR(9) TO MONTH")
        .covers("INTERVAL YEAR TO MONTH"),
    ty(
        "interval ds",
        &[("plain", "INTERVAL '1 02:03:04.5' DAY TO SECOND"), ("negative nanos", "INTERVAL '-100 00:00:00.000000001' DAY(3) TO SECOND(9)")],
    )
    .written("INTERVAL DAY(9) TO SECOND(9)")
    .covers("INTERVAL DAY TO SECOND"),
    ty("rowid", &[("one", "(SELECT ROWID FROM dual)")]).covers("ROWID").shown_as("ROWIDTOCHAR({v})"),
    ty("urowid", &[("one", "(SELECT ROWID FROM dual)")]).covers("UROWID").no_key().shown_as("ROWIDTOCHAR({v})"),
    ty("boolean", &[("true", "TRUE"), ("false", "FALSE")]).covers("BOOLEAN").shown_as("LOWER(TO_CHAR({v}))"),
    ty(
        "clob",
        &[
            ("empty", "EMPTY_CLOB()"), ("plain", "TO_CLOB('a ''b'' ' || CHR(10) || '😀')"),
            ("huge 100k", "RPAD(TO_CLOB('x'), 100000, 'x')"), ("huge 300k", "RPAD(TO_CLOB('x'), 300000, 'x')"),
            ("4000", "RPAD(TO_CLOB('y'), 4000, 'y')"), ("32767", "RPAD(TO_CLOB('z'), 32767, 'z')"),
        ],
    )
    .covers("CLOB")
    .compared(Same::Lob)
    .no_key(),
    ty("nclob", &[("plain", "TO_NCLOB('日本')")]).covers("NCLOB").compared(Same::Lob).no_key(),
    ty("blob", &[("empty", "EMPTY_BLOB()"), ("bytes", "TO_BLOB(HEXTORAW('00FF27'))"), ("huge", "TO_BLOB(HEXTORAW(RPAD('AB', 4000, 'AB')))")])
        .covers("BLOB")
        .compared(Same::Lob)
        .no_key(),
    ty("json", &[("object", "JSON('{\"a\":1.5,\"b\":[null,\"x\"]}')"), ("json null", "JSON('null')"), ("string", "JSON('\"text\"')")])
        .covers("JSON")
        .compared(Same::Json)
        .no_key(),
    ty("vector", &[("three", "TO_VECTOR('[1.5,-2,0]', 3, FLOAT32)")]).written("VECTOR(3, FLOAT32)").covers("VECTOR").no_key(),
    ty("xmltype", &[("element", "XMLTYPE('<a b=\"1\">x</a>')")]).covers("XMLTYPE").no_key(),
    ty("bfile", &[("file", "BFILENAME('DATA_PUMP_DIR', 'a.txt')")]).covers("BFILE").no_key(),
    ty("object", &[("point", "jnana_ty_pt(1, 2)")]).written("jnana_ty_pt").covers("OBJECT").no_key(),
    ty("varray", &[("two", "jnana_ty_va(1, 2)")]).written("jnana_ty_va").covers("VARRAY").no_key(),
    ty("nested table", &[("two", "jnana_ty_nt(1, 2)")])
        .written("jnana_ty_nt")
        .covers("NESTED TABLE")
        .no_key()
        .with_clause("NESTED TABLE v STORE AS {t}_n"),
];
