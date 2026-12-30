//! MySQL's types and values (8.0, 8.4, 26.10), and the forms of the runner's
//! SQL that MariaDB shares.
//!
//! Not here: MariaDB's own types (`mariadb`), the runner (`run`).
//!
//! Version numbers (`since`) are the major version. The named time zone of the
//! variant `clock change` needs the server's zone tables
//! (`mysql_tzinfo_to_sql`); without them that variant is noted as skipped.

use super::report::Way;
use super::spec::{Expected, Same, SameName, Spec, Type, Variant, ty};

pub fn spec() -> Spec {
    Spec {
        types: TYPES,
        excluded: &[],
        catalog_types: "",
        documented: DOCUMENTED,
        major_version: "SELECT CAST(SUBSTRING_INDEX(VERSION(), '.', 1) AS UNSIGNED)",
        schema: "SELECT DATABASE()",
        setup: &[],
        teardown: &["DROP TABLE IF EXISTS jnana_ty_offer, jnana_ty_same"],
        // Zero dates need a mode that is not strict; a TIMESTAMP's fixture is
        // written as UTC.
        fixture_set: &["SET SESSION sql_mode = ''", "SET SESSION time_zone = '+00:00'"],
        fixture_reset: &["SET SESSION sql_mode = DEFAULT", "SET SESSION time_zone = DEFAULT"],
        variants: VARIANTS,
        same_name_setup: &["SET SESSION time_zone = '+00:00'"],
        same_names: SAME_NAMES,
        expected: EXPECTED,
        misfits: MISFITS,
        text: |v| format!("CAST({v} AS CHAR)"),
        same,
        drop_table: |name| format!("DROP TABLE IF EXISTS {name}"),
        stored: |name| name.to_string(),
        column_type,
        name_is: |server, said| server == said,
        offered_is,
        grid_name_is,
    }
}

/// Strings are compared by their bytes: a collation takes `a` for `A`.
fn same(ty: &Type, column: &str, other: &str) -> String {
    match ty.same {
        Same::Text => format!("BINARY CAST({column} AS CHAR) <=> BINARY CAST({other} AS CHAR)"),
        Same::Json => format!("{column} <=> CAST({other} AS JSON)"),
        Same::Value | Same::Lob => format!("{column} <=> {other}"),
    }
}

fn column_type(schema: &str, table: &str, column: &str) -> String {
    format!(
        "SELECT COLUMN_TYPE, DATA_TYPE FROM information_schema.COLUMNS \
         WHERE TABLE_SCHEMA = '{schema}' AND TABLE_NAME = '{table}' AND COLUMN_NAME = '{column}'"
    )
}

/// MariaDB and MySQL 8.0 write a display width the offer doesn't (`int(11)`).
fn offered_is(server: &str, offered: &str) -> bool {
    server == offered || (!offered.contains('(') && server.split('(').next() == Some(offered))
}

/// The protocol's names: `tinyint(1)` as BOOLEAN, UNSIGNED after the number.
fn grid_name_is(grid: &str, bare: &str) -> bool {
    let grid = grid.to_ascii_lowercase().replace(" unsigned", "");
    grid == bare.to_ascii_lowercase() || (grid == "boolean" && bare == "tinyint")
}

pub const VARIANTS: &[Variant] = &[
    Variant { name: "default", set: &[], reset: &[], sql: false, keys: false },
    Variant {
        name: "sql modes",
        set: &["SET SESSION sql_mode = 'STRICT_TRANS_TABLES,NO_BACKSLASH_ESCAPES,ANSI_QUOTES'"],
        reset: &["SET SESSION sql_mode = DEFAULT"],
        sql: true,
        keys: true,
    },
    Variant {
        name: "zone",
        set: &["SET SESSION time_zone = '+05:30'"],
        reset: &["SET SESSION time_zone = DEFAULT"],
        sql: true,
        keys: true,
    },
    Variant {
        name: "clock change",
        set: &["SET SESSION time_zone = 'Europe/London'"],
        reset: &["SET SESSION time_zone = DEFAULT"],
        sql: true,
        keys: true,
    },
];

pub const MISFITS: &[(&str, &str)] = &[
    ("tinyint", "300"),
    ("int unsigned", "-1"),
    ("decimal(10,2)", "1.005"),
    ("float", "16777217"),
    ("varchar", "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz"),
    ("char(5)", "abcdefgh"),
    ("char(5)", "ab   "),
    ("binary(4)", "0x01"),
    ("enum", "zz"),
    ("set", "a,zz"),
    ("datetime", "2026-01-02 03:04:05.6"),
    ("year", "69"),
    ("date", "2026-02-30"),
];

const GEOMETRY_HEADER: &str = "the protocol says GEOMETRY for every spatial type";

pub const EXPECTED: &[Expected] = &[
    Expected { ty: "point", way: Way::Grid, value: "header", why: GEOMETRY_HEADER },
    Expected { ty: "linestring", way: Way::Grid, value: "header", why: GEOMETRY_HEADER },
    Expected { ty: "polygon", way: Way::Grid, value: "header", why: GEOMETRY_HEADER },
    Expected { ty: "multipoint", way: Way::Grid, value: "header", why: GEOMETRY_HEADER },
    Expected { ty: "multilinestring", way: Way::Grid, value: "header", why: GEOMETRY_HEADER },
    Expected { ty: "multipolygon", way: Way::Grid, value: "header", why: GEOMETRY_HEADER },
    Expected { ty: "geometrycollection", way: Way::Grid, value: "header", why: GEOMETRY_HEADER },
];

const fn same_name(name: &'static str, sql: &'static str, input: &'static str, shown: &'static str, note: &'static str) -> SameName {
    SameName { name, sql, input, shown: Some(shown), note }
}

pub const SAME_NAMES: &[SameName] = &[
    same_name("DATE", "date", "'2026-01-02'", "2026-01-02", "no time of day; Oracle's DATE has one"),
    same_name("TIMESTAMP", "timestamp", "'2026-01-02 03:04:05'", "2026-01-02 03:04:05", "kept in UTC, shown in the session's zone; PostgreSQL's keeps what was written"),
    same_name("TIME", "time", "'-838:59:59'", "-838:59:59", "±838 hours; PostgreSQL's is 00:00 to 24:00"),
    same_name("FLOAT", "float", "0.1", "0.1", "single precision; PostgreSQL's FLOAT is double"),
    same_name("REAL", "real", "0.1", "0.1", "double precision; PostgreSQL's REAL is single"),
    same_name("DECIMAL", "decimal", "1.5", "2", "(10,0), so it rounds; PostgreSQL's is unlimited"),
    same_name("BOOLEAN", "boolean", "TRUE", "1", "tinyint(1)"),
    same_name("CHAR", "char(4)", "'a '", "a", "spaces at the end are dropped; PostgreSQL and Oracle show the padding"),
    same_name("VARCHAR empty", "varchar(5)", "''", "", "'' is not NULL; in Oracle it is"),
    same_name("BIT", "bit(3)", "b'101'", "5", "a number; PostgreSQL's is a string of bits"),
    same_name("JSON", "json", "'{\"b\":1,  \"a\":2}'", "{\"a\": 2, \"b\": 1}", "normalised; PostgreSQL's json and MariaDB's keep the text"),
];

const DOCUMENTED: &[&str] = &[
    "tinyint", "smallint", "mediumint", "int", "bigint", "decimal", "float", "double", "bit", "date", "datetime", "timestamp", "time",
    "year", "char", "varchar", "binary", "varbinary", "tinyblob", "blob", "mediumblob", "longblob", "tinytext", "text", "mediumtext",
    "longtext", "enum", "set", "json", "geometry", "point", "linestring", "polygon", "multipoint", "multilinestring", "multipolygon",
    "geometrycollection", "vector",
];

/// Bytes as Jnana writes them.
const HEX: &str = "IF({v} IS NULL, NULL, CONCAT('0x', HEX({v})))";

pub const TYPES: &[Type] = &[
    ty("tinyint", &[("min", "-128"), ("max", "127"), ("zero", "0")]),
    ty("tinyint unsigned", &[("max", "255")]).covers("tinyint"),
    ty("boolean", &[("false", "0"), ("true", "1"), ("two", "2"), ("negative", "-1")]).written("tinyint(1)").covers("tinyint"),
    ty("smallint", &[("min", "-32768"), ("max", "32767")]),
    ty("smallint unsigned", &[("max", "65535")]).covers("smallint"),
    ty("mediumint", &[("min", "-8388608"), ("max", "8388607")]),
    ty("mediumint unsigned", &[("max", "16777215")]).covers("mediumint"),
    ty("int", &[("min", "-2147483648"), ("max", "2147483647")]),
    ty("int unsigned", &[("max", "4294967295")]).covers("int"),
    ty("bigint", &[("min", "-9223372036854775808"), ("max", "9223372036854775807"), ("below max", "9223372036854775806")]),
    // Neighbours: a key compared as a double finds the other one too.
    ty(
        "bigint unsigned",
        &[("zero", "0"), ("max", "18446744073709551615"), ("below max", "18446744073709551614"), ("past signed", "9223372036854775808")],
    )
    .covers("bigint"),
    ty("decimal", &[("rounded", "1.5"), ("negative", "-9999999999")]),
    ty("decimal(10,2)", &[("largest", "99999999.99"), ("zero", "0"), ("half", "-0.50")]).covers("decimal"),
    ty("decimal(30,0)", &[("one", "123456789012345678901234567890"), ("next", "123456789012345678901234567891")]).covers("decimal"),
    ty("decimal(65,30)", &[("precise", "12345678901234567890123456789012345.123456789012345678901234567891"), ("tiny", "-0.000000000000000000000000000001")])
        .covers("decimal"),
    ty(
        "float",
        &[("tenth", "0.1"), ("exact", "1.5"), ("seven digits", "16777216"), ("large", "3.402823e38"), ("small", "1.17549435e-38"), ("negative", "-1.1")],
    ),
    ty("double", &[("sum", "0.1e0 + 0.2e0"), ("large", "1.7976931348623157e308"), ("small", "2.2250738585072014e-308"), ("zero", "0e0")]),
    ty("bit(1)", &[("zero", "b'0'"), ("one", "b'1'")]).covers("bit").shown_as("CAST({v} + 0 AS CHAR)"),
    ty("bit(8)", &[("letter", "b'01000001'"), ("all", "b'11111111'")]).covers("bit").shown_as("CAST({v} + 0 AS CHAR)"),
    ty("bit(64)", &[("all", "x'FFFFFFFFFFFFFFFF'"), ("below", "x'FFFFFFFFFFFFFFFE'")]).covers("bit").shown_as("CAST({v} + 0 AS CHAR)"),
    ty("date", &[("plain", "'2026-12-29'"), ("first", "'1000-01-01'"), ("last", "'9999-12-31'"), ("zero", "'0000-00-00'"), ("zero day", "'2026-00-00'")]),
    ty(
        "datetime",
        &[("plain", "'2026-01-02 03:04:05'"), ("autumn hour", "'2026-10-25 01:30:00'"), ("zero", "'0000-00-00 00:00:00'")],
    ),
    ty("datetime(3)", &[("millis", "'2026-01-02 03:04:05.123'")]).covers("datetime"),
    ty("datetime(6)", &[("micros", "'2026-01-02 03:04:05.123456'"), ("last", "'9999-12-31 23:59:59.999999'")]).covers("datetime"),
    // Written as UTC: the two 00:30 and 01:30 are both 01:30 in London.
    ty(
        "timestamp",
        &[
            ("first 01:30", "'2026-10-25 00:30:00'"), ("second 01:30", "'2026-10-25 01:30:00'"), ("first", "'1970-01-01 00:00:01'"),
            ("last", "'2038-01-19 03:14:07'"), ("zero", "'0000-00-00 00:00:00'"),
        ],
    ),
    ty("timestamp(6)", &[("micros", "'2026-01-02 03:04:05.123456'")]).covers("timestamp"),
    ty("time", &[("min", "'-838:59:59'"), ("max", "'838:59:59'"), ("midnight", "'00:00:00'")]),
    ty("time(6)", &[("over a day", "'100:00:00.000001'"), ("negative fraction", "'-00:00:00.5'")]).covers("time"),
    ty("year", &[("zero", "0"), ("first", "1901"), ("last", "2155")]),
    ty("char(5)", &[("empty", "''"), ("one letter", "'a'"), ("two", "'ab'"), ("spaces after", "'b  '"), ("leading space", "' a'"), ("full", "'abcde'")])
        .written("char(5) CHARACTER SET utf8mb4")
        .covers("char")
        .by_text(),
    ty("char(5) bin", &[("lower", "'a'"), ("upper", "'A'"), ("hex words", "'0x41'")])
        .written("char(5) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin")
        .covers("char")
        .by_text(),
    ty(
        "varchar",
        &[
            ("empty", "''"), ("plain", "'a'"), ("spaces after", "'b   '"), ("upper", "'C'"), ("quotes", "'O''Brien \"x\" `y`'"),
            ("backslashes", "'a\\\\b\\\\\\\\c\\\\'"), ("lines", "CONCAT('a', CHAR(10 USING utf8mb4), 'b', CHAR(13, 10, 9 USING utf8mb4))"),
            ("emoji", "'😀 日本語 é ß'"), ("zero byte", "CONCAT('a', CHAR(0 USING utf8mb4), 'b')"), ("word NULL", "'NULL'"),
            ("like signs", "'50%_off!'"), ("marker words", "'<not shown: x>'"),
        ],
    )
    .written("varchar(64) CHARACTER SET utf8mb4")
    .by_text(),
    // A `_bin` collation is flagged BINARY by the protocol: text that reads as
    // hex must stay text, and find its own row.
    ty("varchar bin", &[("upper a", "'A'"), ("hex of A", "'0x41'"), ("lower a", "'a'"), ("cut sign", "'more…'")])
        .written("varchar(64) CHARACTER SET utf8mb4 COLLATE utf8mb4_bin")
        .covers("varchar")
        .by_text(),
    // TEXT with `_bin` carries the BINARY flag as a BLOB does.
    ty("text bin", &[("hex of A", "'0x41'"), ("words", "'a b'")])
        .written("text CHARACTER SET utf8mb4 COLLATE utf8mb4_bin")
        .covers("text")
        .no_key()
        .by_text(),
    ty("binary(4)",&[("zero", "X'00'"), ("full", "X'01020304'"), ("text", "'ab'")]).covers("binary").shown_as(HEX),
    ty(
        "varbinary",
        &[("empty", "X''"), ("odd bytes", "X'00FF275C22'"), ("letters", "'AB'"), ("huge", "REPEAT(X'AB', 600)")],
    )
    .written("varbinary(2000)")
    .shown_as(HEX),
    ty("tinyblob", &[("empty", "X''"), ("bytes", "X'00FF'")]).no_key().shown_as(HEX),
    ty("blob", &[("bytes", "X'00FF275C'"), ("huge", "REPEAT(X'AB', 30000)")]).no_key().shown_as(HEX),
    ty("mediumblob", &[("bytes", "X'0102'")]).no_key().shown_as(HEX),
    // Past a mebibyte a value is not read into a cell, and says so: never cut.
    ty("longblob", &[("bytes", "X'0102'"), ("huge", "REPEAT(X'AB', 1100000)")]).no_key().shown_as(HEX),
    ty("tinytext", &[("plain", "'a '")]).written("tinytext CHARACTER SET utf8mb4").no_key().by_text(),
    ty("text", &[("empty", "''"), ("emoji", "'😀'"), ("huge", "REPEAT('é', 30000)")]).written("text CHARACTER SET utf8mb4").no_key().by_text(),
    ty("mediumtext", &[("plain", "'a'")]).written("mediumtext CHARACTER SET utf8mb4").no_key().by_text(),
    ty("longtext", &[("huge", "REPEAT('x', 1000000)")]).written("longtext CHARACTER SET utf8mb4").no_key().by_text(),
    ty("enum", &[("empty", "''"), ("lower", "'a'"), ("upper", "'B'"), ("quote", "'it''s'"), ("digit two", "'2'"), ("digit one", "'1'")])
        .written("enum('', 'a', 'B', 'it''s', '2', '1')")
        .by_text(),
    ty("set", &[("none", "''"), ("one", "'b'"), ("two", "'a,c'")]).written("set('a', 'b', 'c')").by_text(),
    ty(
        "json",
        &[
            ("object", "'{\"b\":1, \"a\":[1,null,\"x\\\\ny \\\\\" \\\\\\\\\"]}'"), ("empty object", "'{}'"), ("empty array", "'[]'"),
            ("json null", "'null'"), ("string", "'\"text\"'"), ("large", "'18446744073709551615'"), ("emoji", "'{\"e\":\"😀\"}'"),
        ],
    )
    .compared(Same::Json)
    .no_key(),
    ty("geometry", &[("point", "ST_GeomFromText('POINT(1 2)')"), ("line", "ST_GeomFromText('LINESTRING(0 0, 1 1, 2 2)')")]).no_key().shown_as(HEX),
    ty("point", &[("plain", "ST_GeomFromText('POINT(1.5 -2)')")]).no_key().shown_as(HEX),
    ty("linestring", &[("plain", "ST_GeomFromText('LINESTRING(0 0, 1 1)')")]).no_key().shown_as(HEX),
    ty("polygon", &[("square", "ST_GeomFromText('POLYGON((0 0, 1 0, 1 1, 0 1, 0 0))')")]).no_key().shown_as(HEX),
    ty("multipoint", &[("two", "ST_GeomFromText('MULTIPOINT(0 0, 1 1)')")]).no_key().shown_as(HEX),
    ty("multilinestring", &[("one", "ST_GeomFromText('MULTILINESTRING((0 0, 1 1))')")]).no_key().shown_as(HEX),
    ty("multipolygon", &[("one", "ST_GeomFromText('MULTIPOLYGON(((0 0, 1 0, 1 1, 0 0)))')")]).no_key().shown_as(HEX),
    ty("geometrycollection", &[("one", "ST_GeomFromText('GEOMETRYCOLLECTION(POINT(0 0))')")]).no_key().shown_as(HEX),
    ty("vector", &[("three", "STRING_TO_VECTOR('[1.5,-2,0]')"), ("huge", "STRING_TO_VECTOR(CONCAT('[', REPEAT('1,', 199), '1]'))")])
        .written("vector(200)")
        .since(9)
        .no_key()
        .shown_as(HEX),
];
