//! PostgreSQL's types and values, and its forms of the runner's SQL.
//!
//! Not here: the runner (`run`), other engines.

use super::report::Way;
use super::spec::{Expected, Same, SameName, Spec, Type, Variant, ty};

pub fn spec() -> Spec {
    Spec {
        types: TYPES,
        excluded: EXCLUDED,
        documented: &[],
        catalog_types: "SELECT typname FROM pg_type WHERE typnamespace = 'pg_catalog'::regnamespace \
                        AND typtype IN ('b', 'r', 'm') AND typname NOT LIKE '\\_%' ORDER BY 1",
        major_version: "SELECT current_setting('server_version_num')::int / 10000",
        schema: "SELECT current_schema()",
        setup: &[
            "CREATE TYPE jnana_ty_mood AS ENUM ('sad', 'ok', 'happy', 'it''s \\ \"so\"', '1')",
            "CREATE DOMAIN jnana_ty_price AS numeric(10,2)",
            "CREATE DOMAIN jnana_ty_flag AS boolean",
            "CREATE TYPE jnana_ty_pair AS (a int, b text)",
            "CREATE TYPE jnana_ty_frange AS RANGE (subtype = float8)",
            "CREATE TYPE jnana_ty_point_state AS ENUM ('on', 'off')",
        ],
        teardown: &[
            "DROP TABLE IF EXISTS jnana_ty_offer, jnana_ty_same",
            "DROP TYPE IF EXISTS jnana_ty_mood CASCADE",
            "DROP DOMAIN IF EXISTS jnana_ty_price CASCADE",
            "DROP DOMAIN IF EXISTS jnana_ty_flag CASCADE",
            "DROP TYPE IF EXISTS jnana_ty_pair CASCADE",
            "DROP TYPE IF EXISTS jnana_ty_frange CASCADE",
            "DROP TYPE IF EXISTS jnana_ty_point_state CASCADE",
        ],
        fixture_set: &[],
        fixture_reset: &[],
        variants: &[
            Variant { name: "default", set: &[], reset: &[], sql: false, keys: false },
            Variant {
                name: "strings",
                set: &["SET standard_conforming_strings = off"],
                reset: &["SET standard_conforming_strings = on"],
                sql: true,
                keys: false,
            },
            Variant {
                name: "dates",
                set: &["SET DateStyle = 'SQL, DMY'", "SET IntervalStyle = 'sql_standard'", "SET TimeZone = 'Europe/London'"],
                reset: &["RESET DateStyle", "RESET IntervalStyle", "RESET TimeZone"],
                sql: true,
                keys: true,
            },
            Variant { name: "bytes", set: &["SET bytea_output = 'escape'"], reset: &["RESET bytea_output"], sql: false, keys: false },
        ],
        misfits: &[
            ("numeric(10,2)", "1.005"),
            ("char(5)", "abcdefgh"),
            ("varchar(40)", "abcdefghijklmnopqrstuvwxyzabcdefghijklmnopqrstuvwxyz"),
            ("timestamp", "2026-01-02 03:04:05.1234567"),
            ("bit(8)", "1"),
            ("int2", "40000"),
        ],
        name_is: |server, said| server == said,
        offered_is: |server, offered| server == offered,
        same_name_setup: &["SET TimeZone = 'UTC'"],
        same_names: SAME_NAMES,
        expected: EXPECTED,
        text,
        same,
        drop_table: |name| format!("DROP TABLE IF EXISTS {name}"),
        stored: |name| name.to_string(),
        column_type,
        grid_name_is,
    }
}

/// The type's output function, which is what the protocol sends; NULL stays
/// NULL (a row of NULL fields is not one).
fn text(v: &str) -> String {
    format!("CASE WHEN num_nulls({v}) = 1 THEN NULL ELSE format('%s', {v}) END")
}

fn same(ty: &Type, column: &str, other: &str) -> String {
    match ty.same {
        Same::Text => format!("format('%s', {column}) IS NOT DISTINCT FROM format('%s', CAST({other} AS {}))", ty.sql),
        // No PostgreSQL type is compared another way.
        Same::Value | Same::Json | Same::Lob => format!("{column} IS NOT DISTINCT FROM {other}"),
    }
}

fn column_type(schema: &str, table: &str, column: &str) -> String {
    format!(
        "SELECT format_type(a.atttypid, a.atttypmod), \
         CASE WHEN t.typcategory = 'A' AND t.typelem <> 0 AND e.oid IS NOT NULL AND t.typname LIKE '\\_%' THEN e.typname || '[]' ELSE t.typname END \
         FROM pg_attribute a JOIN pg_class c ON c.oid = a.attrelid JOIN pg_namespace n ON n.oid = c.relnamespace \
         JOIN pg_type t ON t.oid = a.atttypid LEFT JOIN pg_type e ON e.oid = t.typelem \
         WHERE n.nspname = '{schema}' AND c.relname = '{table}' AND a.attname = '{column}'"
    )
}

/// The driver's names: the catalog's in capitals, `bpchar` as CHAR, the
/// database's own types behind their schema.
fn grid_name_is(grid: &str, bare: &str) -> bool {
    let grid = grid.to_ascii_lowercase();
    let grid = grid.rsplit_once('.').map(|(_, n)| n).unwrap_or(&grid);
    let (base, array) = match bare.strip_suffix("[]") {
        Some(b) => (b, "[]"),
        None => (bare, ""),
    };
    let base = match base {
        "bpchar" => "char",
        "char" => "\"char\"",
        other => other,
    };
    grid == format!("{base}{array}").to_ascii_lowercase()
}

const EXCLUDED: &[(&str, &str)] = &[
    ("pg_node_tree", "no input: only the server makes one"),
    ("pg_ndistinct", "no input: only the server makes one"),
    ("pg_dependencies", "no input: only the server makes one"),
    ("pg_mcv_list", "no input: only the server makes one"),
    ("pg_brin_bloom_summary", "no input: only the server makes one"),
    ("pg_brin_minmax_multi_summary", "no input: only the server makes one"),
    ("gtsvector", "an index's internal form, with no input"),
];

const EXPECTED: &[Expected] = &[
    Expected { ty: "domain numeric", way: Way::Grid, value: "header", why: "PostgreSQL sends a domain's column as its base type" },
    Expected { ty: "domain boolean", way: Way::Grid, value: "header", why: "PostgreSQL sends a domain's column as its base type" },
    Expected { ty: "int2vector", way: Way::Grid, value: "header", why: "the driver names a vector its own way" },
    Expected { ty: "oidvector", way: Way::Grid, value: "header", why: "the driver names a vector its own way" },
    // A filter's "is" is the server's own equality.
    Expected { ty: "box", way: Way::Filter, value: "is ", why: "the server's = compares boxes by area" },
    Expected { ty: "circle", way: Way::Filter, value: "is ", why: "the server's = compares circles by area" },
    Expected { ty: "path", way: Way::Filter, value: "is ", why: "the server's = compares paths by their number of points" },
    Expected { ty: "interval", way: Way::Filter, value: "is ", why: "the server's = takes 1 month as 30 days" },
    Expected { ty: "composite", way: Way::Filter, value: "is ", why: "a composite's = and IS NULL go by its fields" },
];

const fn same_name(name: &'static str, sql: &'static str, input: &'static str, shown: &'static str, note: &'static str) -> SameName {
    SameName { name, sql, input, shown: Some(shown), note }
}

const SAME_NAMES: &[SameName] = &[
    same_name("DATE", "date", "'2026-01-02'", "2026-01-02", "no time of day; Oracle's DATE has one"),
    same_name("TIMESTAMP", "timestamp", "'2026-01-02 03:04:05+05:30'", "2026-01-02 03:04:05", "no zone, the offset written is dropped; MySQL converts by the session's zone"),
    same_name("TIMESTAMPTZ", "timestamptz", "'2026-01-02 03:04:05+05:30'", "2026-01-01 21:34:05+00", "converted to the session's zone; Oracle keeps the offset"),
    same_name("TIME", "time", "'24:00:00'", "24:00:00", "to 24:00; MySQL's goes to 838 hours and below zero"),
    same_name("FLOAT", "float", "'0.1'", "0.1", "double precision; MySQL's FLOAT is single"),
    same_name("REAL", "real", "'0.1'", "0.1", "single; MySQL's REAL is double"),
    same_name("DECIMAL", "decimal", "1.5", "1.5", "unlimited; MySQL's DECIMAL is (10,0) and rounds"),
    same_name("BOOLEAN", "boolean", "TRUE", "true", "a type of its own; MySQL's is tinyint(1)"),
    same_name("CHAR", "char(4)", "'a'", "a   ", "padded as stored; MySQL strips the spaces"),
    same_name("VARCHAR empty", "varchar(5)", "''", "", "'' is not NULL; in Oracle it is"),
    same_name("BIT", "bit(3)", "B'101'", "101", "a string of bits; MySQL's is a number"),
    same_name("INTERVAL", "interval", "'1 month 1 day'", "1 mon 1 day", "months, days and time; Oracle has two kinds"),
    same_name("JSON", "json", "'{\"b\":1,  \"a\":2}'", "{\"b\":1,  \"a\":2}", "kept as written"),
    same_name("JSONB", "jsonb", "'{\"b\":1,  \"a\":2}'", "{\"a\": 2, \"b\": 1}", "normalised, as MySQL's JSON is"),
    same_name("UUID", "uuid", "'A0EEBC999C0B4EF8BB6D6BB9BD380A11'", "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11", "lower case with hyphens"),
    same_name("INET", "inet", "'::FFFF:1.2.3.4'", "::ffff:1.2.3.4", "one type for both families; MariaDB has INET4 and INET6"),
];

const TYPES: &[Type] = &[
    ty("bool", &[("true", "true"), ("false", "false")]).shown_as("{v}::text"),
    ty("int2", &[("min", "'-32768'"), ("max", "32767"), ("zero", "0")]),
    ty("int4", &[("min", "'-2147483648'"), ("max", "2147483647"), ("zero", "0")]),
    ty("int8", &[("min", "'-9223372036854775808'"), ("max", "9223372036854775807")]),
    ty(
        "float4",
        &[
            ("tenth", "'0.1'"), ("zero", "'0'"), ("minus zero", "'-0'"), ("smallest", "'1.17549435e-38'"), ("largest", "'3.4028235e38'"),
            ("nan", "'NaN'"), ("infinity", "'Infinity'"), ("minus infinity", "'-Infinity'"),
        ],
    )
    .by_text(),
    ty(
        "float8",
        &[
            ("sum", "0.1::float8 + 0.2::float8"), ("minus zero", "'-0'"), ("smallest", "'5e-324'"), ("largest", "'1.7976931348623157e308'"),
            ("nan", "'NaN'"), ("infinity", "'Infinity'"), ("minus infinity", "'-Infinity'"),
        ],
    )
    .by_text(),
    ty(
        "numeric",
        &[
            ("zero", "0"), ("trailing zero", "'1.50'"), ("precise", "'123456789012345678901234567890.000000000000000000001'"),
            ("tiny", "'-0.00000000000000000001'"), ("huge", "('1' || repeat('0', 1000))::numeric"), ("nan", "'NaN'"),
            ("infinity", "'Infinity'"), ("minus infinity", "'-Infinity'"),
        ],
    )
    .by_text(),
    ty("numeric(10,2)", &[("largest", "99999999.99"), ("smallest", "-99999999.99"), ("zero", "0")]).covers("numeric").by_text(),
    ty(
        "money",
        &[
            ("zero", "0::money"), ("plain", "'12.34'::numeric::money"), ("thousands", "'-1234567.89'::numeric::money"),
            ("largest", "'92233720368547758.07'::numeric::money"), ("smallest", "'-92233720368547758.08'::numeric::money"),
        ],
    ),
    ty(
        "text",
        &[
            ("empty", "''"), ("plain", "'a'"), ("spaces", "'  a  '"), ("quotes", "'O''Brien \"x\" `y`'"), ("backslashes", "'a\\b\\\\c\\'"),
            ("lines", "'a' || chr(10) || 'b' || chr(13) || chr(10) || chr(9) || 'c'"), ("emoji", "'😀 日本語 é ß'"), ("word NULL", "'NULL'"),
            ("like signs", "'50%_off!'"), ("marker words", "'<not shown: x>'"), ("semicolon", "'a; DROP TABLE x; --'"),
            ("huge", "repeat('é', 300000)"),
        ],
    )
    .no_key(),
    ty("text key", &[("empty", "''"), ("spaces", "'a  '"), ("quotes", "'O''Brien \"x\"'"), ("backslashes", "'a\\b\\\\c'"), ("lines", "'a' || chr(10) || 'b'"), ("emoji", "'😀'")])
        .written("text")
        .covers("text"),
    ty("varchar(40)", &[("empty", "''"), ("spaces", "'a   '"), ("full", "repeat('v', 40)"), ("emoji", "'😀'")]).covers("varchar"),
    // 'a' beside 'ab' and 'abcde': a key cut to its first letter finds another row.
    ty("char(5)", &[("empty", "''"), ("one letter", "'a'"), ("padded", "'ab'"), ("full", "'abcde'"), ("leading space", "' a'")])
        .covers("bpchar")
        .by_text(),
    ty("char(3)[]", &[("two", "ARRAY['abc', 'd']::char(3)[]")]).covers("bpchar").by_text(),
    ty("bit(4)[]", &[("two", "ARRAY[B'1010', B'0001']::bit(4)[]"), ("one", "ARRAY[B'1000']::bit(4)[]")]).covers("bit"),
    // A name holding INT: the kind of a value is guessed from the type's name.
    ty("enum named point", &[("on", "'on'"), ("off", "'off'")]).written("jnana_ty_point_state").covers("jnana_ty_point_state"),
    ty("\"char\"", &[("letter", "'a'"), ("quote", "''''"), ("backslash", "'\\'")]).covers("char"),
    ty("name", &[("plain", "'Abc'"), ("full", "repeat('n', 63)")]),
    ty(
        "bytea",
        &[
            ("empty", "'\\x'::bytea"), ("zero byte", "'\\x00'::bytea"), ("odd bytes", "'\\x00ff275c0a22'::bytea"),
            // Under standard_conforming_strings off, the export's INSERT must still load these.
            ("letters", "'\\x414243'::bytea"), ("backslash bytes", "'\\x5c5c275c'::bytea"),("huge", "decode(repeat('ab', 100000), 'hex')"),
        ],
    ),
    ty(
        "date",
        &[
            ("plain", "'2026-12-29'"), ("first", "'0001-01-01'"), ("bc", "'0001-12-31 BC'"), ("earliest", "'4713-01-01 BC'"),
            ("y9999", "'9999-12-31'"), ("latest", "'5874897-12-31'"), ("infinity", "'infinity'"), ("minus infinity", "'-infinity'"),
        ],
    ),
    ty(
        "time",
        &[("midnight", "'00:00:00'"), ("24h", "'24:00:00'"), ("millis", "'12:34:56.789'"), ("micros", "'23:59:59.999999'")],
    ),
    ty("timetz", &[("utc", "'00:00:00+00'"), ("half hour", "'12:00:00.123456+05:30'"), ("24h", "'24:00:00-12'")]),
    ty(
        "timestamp",
        &[
            ("seconds", "'2026-01-02 03:04:05'"), ("millis", "'2026-01-02 03:04:05.123'"), ("micros", "'2026-01-02 03:04:05.123456'"),
            ("autumn hour", "'2026-10-25 01:30:00'"), ("bc", "'0044-03-15 12:00:00 BC'"), ("y9999", "'9999-12-31 23:59:59.999999'"),
            ("latest", "'294276-12-31 23:59:59'"), ("infinity", "'infinity'"), ("minus infinity", "'-infinity'"),
        ],
    ),
    ty(
        "timestamptz",
        &[
            ("plain", "'2026-01-02 03:04:05.123456+00'"), ("first 01:30", "'2026-10-25 00:30:00+00'"), ("second 01:30", "'2026-10-25 01:30:00+00'"),
            ("old zone", "'1800-01-01 00:00:00+00'"), ("bc", "'0044-03-15 12:00:00+00 BC'"), ("y9999", "'9999-12-31 00:00:00+00'"),
            ("infinity", "'infinity'"), ("minus infinity", "'-infinity'"),
        ],
    ),
    ty(
        "interval",
        &[
            ("zero", "'0'"), ("mixed signs", "'-1 year -2 mons +3 days -04:05:06.789'"), ("over a day", "'100:00:00'"),
            ("negative time", "'-25:00:00'"), ("month", "'1 month'"), ("thirty days", "'30 days'"), ("micro", "'00:00:00.000001'"),
            ("long", "'178000000 years'"),
        ],
    )
    .by_text(),
    ty("uuid", &[("nil", "'00000000-0000-0000-0000-000000000000'"), ("max", "'ffffffff-ffff-ffff-ffff-ffffffffffff'"), ("plain", "'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'")]),
    ty(
        "json",
        &[
            ("object", "'{\"b\":1,  \"a\":[1,null,\"x\\ny \\\" \\\\\"]}'"), ("empty object", "'{}'"), ("empty array", "'[]'"),
            ("json null", "'null'"), ("string", "'\"text\"'"), ("precise", "'12345678901234567890.123456789'"),
            ("lines", "('{' || chr(10) || '\"a\": 1' || chr(10) || '}')::json"),
        ],
    )
    .by_text()
    .no_key(),
    ty(
        "jsonb",
        &[
            ("object", "'{\"b\":1,  \"a\":[1,null,\"x\\ny \\\" \\\\\"]}'"), ("empty object", "'{}'"), ("empty array", "'[]'"),
            ("json null", "'null'"), ("precise", "'12345678901234567890.123456789'"), ("emoji", "'{\"e\":\"😀\"}'"),
        ],
    ),
    ty("jsonpath", &[("filter", "'$.a[*] ? (@ > 1)'"), ("quoted", "'$.\"a b\"'")]).by_text().no_key(),
    ty("xml", &[("element", "'<a b=\"1\">x &amp; y</a>'"), ("empty", "''"), ("lines", "('<a>' || chr(10) || '</a>')::xml")]).by_text().no_key(),
    ty("bit(8)", &[("zeros", "B'00000000'"), ("ones", "B'11111111'")]).covers("bit"),
    ty("varbit", &[("empty", "B''"), ("one", "B'1'"), ("long", "repeat('10', 500)::varbit")]),
    ty(
        "inet",
        &[("v4", "'192.168.0.1'"), ("v4 net", "'192.168.0.1/24'"), ("v6", "'::1'"), ("mapped", "'::ffff:1.2.3.4/128'"), ("link local", "'fe80::1/64'")],
    ),
    ty("cidr", &[("v4", "'10.0.0.0/8'"), ("all v6", "'::/0'"), ("host", "'192.168.0.1/32'")]),
    ty("macaddr", &[("plain", "'08:00:2b:01:02:03'"), ("zero", "'00:00:00:00:00:00'")]),
    ty("macaddr8", &[("plain", "'08:00:2b:01:02:03:04:05'")]),
    ty("point", &[("plain", "'(1.5,-2)'"), ("odd", "'(NaN,Infinity)'")]).by_text().no_key(),
    ty("line", &[("plain", "'{1,-1,0}'")]).by_text().no_key(),
    ty("lseg", &[("plain", "'[(0,0),(1,1.5)]'")]).by_text().no_key(),
    ty("box", &[("unit", "'(1,1),(0,0)'"), ("same area", "'(2,2),(1,1)'")]).by_text().no_key(),
    ty("path", &[("open", "'[(0,0),(1,1),(2,0)]'"), ("closed", "'((0,0),(1,1),(2,0))'")]).by_text().no_key(),
    ty("polygon", &[("triangle", "'((0,0),(1,1),(2,0))'")]).by_text().no_key(),
    ty("circle", &[("unit", "'<(0,0),1>'"), ("same area", "'<(5,5),1>'")]).by_text().no_key(),
    ty("tsvector", &[("empty", "''"), ("weighted", "'fat cat:2A'"), ("quotes", "'''it''''s'' ''a\\\\b'''")]),
    ty("tsquery", &[("plain", "'fat & !cat:*'")]),
    ty("oid", &[("zero", "'0'"), ("largest", "'4294967295'")]),
    ty("xid", &[("zero", "'0'"), ("largest", "'4294967295'")]).no_key(),
    ty("xid8", &[("zero", "'0'"), ("largest", "'18446744073709551615'")]).since(13),
    ty("cid", &[("one", "'1'")]).no_key(),
    ty("tid", &[("first", "'(0,1)'"), ("largest", "'(4294967295,65535)'")]),
    ty("pg_lsn", &[("zero", "'0/0'"), ("largest", "'FFFFFFFF/FFFFFFFF'")]),
    ty("pg_snapshot", &[("list", "'10:20:10,14'"), ("none", "'1:1:'")]).since(13).by_text().no_key(),
    ty("txid_snapshot", &[("list", "'10:20:10,14'")]).by_text().no_key(),
    ty("refcursor", &[("name", "'my cursor'")]).by_text().no_key(),
    ty("aclitem", &[("grant", "makeaclitem(0, (SELECT oid FROM pg_roles WHERE rolname = current_user), 'SELECT', false)")]).by_text().no_key(),
    ty("int2vector", &[("three", "'1 2 3'"), ("empty", "''")]).by_text().no_key(),
    ty("oidvector", &[("three", "'1 2 3'"), ("empty", "''")]).no_key(),
    ty("regproc", &[("now", "'now'")]),
    ty("regprocedure", &[("length", "'length(text)'")]),
    ty("regoper", &[("cube root", "'||/'")]),
    ty("regoperator", &[("plus", "'+(integer,integer)'")]),
    ty("regclass", &[("pg_class", "'pg_class'"), ("none", "'0'")]),
    ty("regtype", &[("integer", "'integer'"), ("array", "'text[]'")]),
    ty("regrole", &[("me", "current_user::text::regrole")]),
    ty("regnamespace", &[("catalog", "'pg_catalog'")]),
    ty("regconfig", &[("english", "'english'")]),
    ty("regdictionary", &[("simple", "'simple'")]),
    ty("regcollation", &[("c", "'\"C\"'")]).since(13),
    ty("regdatabase", &[("template1", "'template1'")]).since(19),
    ty("oid8", &[("one", "'1'")]).since(19),
    ty("int4range", &[("empty", "'empty'"), ("half open", "'[1,5)'"), ("all", "'(,)'")]),
    ty("int8range", &[("large", "'[-9223372036854775808,9223372036854775807)'")]),
    ty("numrange", &[("closed", "'[1.50,NaN]'")]),
    ty("tsrange", &[("to infinity", "'[\"2026-01-01 00:00\",infinity)'")]),
    ty("tstzrange", &[("day", "'[\"2026-01-01 00:00+00\",\"2026-01-02 00:00+00\")'")]),
    ty("daterange", &[("from", "'[2026-01-01,)'"), ("empty", "'empty'")]),
    ty("int4multirange", &[("empty", "'{}'"), ("two", "'{[1,3),[5,7)}'")]).since(14),
    ty("int8multirange", &[("one", "'{[1,3)}'")]).since(14),
    ty("nummultirange", &[("one", "'{[1.5,2.5]}'")]).since(14),
    ty("tsmultirange", &[("one", "'{[\"2026-01-01 00:00\",\"2026-01-02 00:00\")}'")]).since(14),
    ty("tstzmultirange", &[("one", "'{[\"2026-01-01 00:00+00\",)}'")]).since(14),
    ty("datemultirange", &[("one", "'{[2026-01-01,2026-02-01)}'")]).since(14),
    ty(
        "int4[]",
        &[("empty", "'{}'"), ("with null", "'{1,NULL,3}'"), ("nested", "'{{1,2},{3,4}}'"), ("lower bound", "'[0:1]={1,2}'")],
    )
    .covers("int4"),
    ty(
        "text[]",
        &[
            ("empty", "'{}'"),
            ("odd", "ARRAY['', NULL, 'NULL', 'a,b', 'q\"uote', 'back\\slash', 'new' || chr(10) || 'line', ' sp ', '{x}', '''']"),
            ("nested", "ARRAY[ARRAY['a', NULL], ARRAY['', 'b']]"),
        ],
    )
    .covers("text"),
    ty("bytea[]", &[("two", "ARRAY['\\x00'::bytea, NULL, '\\x5c22'::bytea]")]).covers("bytea"),
    ty("bool[]", &[("two", "ARRAY[true, NULL, false]")]).covers("bool"),
    ty("numeric(10,2)[]", &[("two", "ARRAY[1.5, -2]::numeric(10,2)[]")]).covers("numeric"),
    ty("timestamptz[]", &[("two", "ARRAY['2026-10-25 00:30:00+00', 'infinity']::timestamptz[]")]).covers("timestamptz"),
    ty("jsonb[]", &[("two", "ARRAY['{\"a\":\"q\\\\\"}'::jsonb, 'null'::jsonb, NULL]")]).covers("jsonb"),
    ty("box[]", &[("two", "ARRAY['(1,1),(0,0)'::box, '(2,2),(1,1)'::box]")]).covers("box").by_text().no_key(),
    ty(
        "enum",
        &[("first", "'sad'"), ("last", "'happy'"), ("odd", "'it''s \\ \"so\"'"), ("digit", "'1'")],
    )
    .written("jnana_ty_mood")
    .covers("jnana_ty_mood"),
    ty("enum[]", &[("two", "ARRAY['sad', 'it''s \\ \"so\"']::jnana_ty_mood[]")]).written("jnana_ty_mood[]").covers("jnana_ty_mood"),
    ty("domain numeric", &[("plain", "1.50"), ("negative", "-2")]).written("jnana_ty_price").covers("jnana_ty_price").by_text(),
    ty("domain boolean", &[("true", "true"), ("false", "false")]).written("jnana_ty_flag").covers("jnana_ty_flag").shown_as("{v}::boolean::text"),
    ty(
        "composite",
        &[
            ("plain", "ROW(1, 'x')"), ("all null", "ROW(NULL, NULL)"), ("null and empty", "ROW(NULL, '')"),
            ("odd", "ROW(2, 'q\"u\\o, (x) ''')"), ("lines", "ROW(3, 'a' || chr(10) || 'b')"),
        ],
    )
    .written("jnana_ty_pair")
    .covers("jnana_ty_pair"),
    ty("composite[]", &[("two", "ARRAY[ROW(1, 'a b')::jnana_ty_pair, NULL]")]).written("jnana_ty_pair[]").covers("jnana_ty_pair"),
    ty("range of float8", &[("plain", "'[1.5,NaN]'"), ("empty", "'empty'")]).written("jnana_ty_frange").covers("jnana_ty_frange"),
];
