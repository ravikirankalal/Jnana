//! Every difference between the engines' SQL that the scenarios meet, and the
//! fixtures made from them: tables with a made-up prefix, dropped at the end.
//!
//! Not here: running the SQL (`databases.rs`), what is checked
//! (`scenarios.rs`).

use jnana_db::Engine;

use crate::databases::{Database, Side};

/// One column of the every-type table: its type, the literal put in it, and
/// words the shown value must hold (only where no display choice changes it).
pub struct TypeCase {
    pub column: &'static str,
    pub ddl: &'static str,
    pub literal: &'static str,
    pub shows: Option<&'static str>,
}

const fn case(column: &'static str, ddl: &'static str, literal: &'static str, shows: Option<&'static str>) -> TypeCase {
    TypeCase { column, ddl, literal, shows }
}

const POSTGRES: &[TypeCase] = &[
    case("c_smallint", "smallint", "7", Some("7")),
    case("c_integer", "integer", "123456", Some("123456")),
    case("c_bigint", "bigint", "9007199254740993", Some("9007199254740993")),
    case("c_numeric", "numeric(20,5)", "12345.67891", Some("12345.67891")),
    case("c_real", "real", "1.5", Some("1.5")),
    case("c_double", "double precision", "2.25", Some("2.25")),
    case("c_boolean", "boolean", "true", None),
    case("c_text", "text", "'hello text'", Some("hello text")),
    case("c_varchar", "varchar(20)", "'hello'", Some("hello")),
    case("c_char", "char(5)", "'ab'", Some("ab")),
    case("c_bytea", "bytea", "'\\xdeadbeef'", None),
    case("c_date", "date", "'2024-02-29'", Some("2024-02-29")),
    case("c_time", "time", "'13:14:15'", Some("13:14:15")),
    case("c_timestamp", "timestamp", "'2024-02-29 13:14:15'", Some("2024-02-29 13:14:15")),
    case("c_timestamptz", "timestamptz", "'2024-02-29 13:14:15+00'", Some("2024-02-29")),
    case("c_interval", "interval", "'1 day 2 hours'", None),
    case("c_uuid", "uuid", "'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'", Some("a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11")),
    case("c_json", "json", "'{\"a\": 1}'", Some("\"a\"")),
    case("c_jsonb", "jsonb", "'{\"b\": 2}'", Some("\"b\"")),
    case("c_array", "integer[]", "ARRAY[1,2,3]", None),
    case("c_inet", "inet", "'10.1.2.3'", Some("10.1.2.3")),
    case("c_cidr", "cidr", "'10.0.0.0/8'", Some("10.0.0.0/8")),
    case("c_macaddr", "macaddr", "'08:00:2b:01:02:03'", Some("08:00:2b:01:02:03")),
    case("c_money", "money", "'12.50'", None),
    case("c_xml", "xml", "'<a>1</a>'", Some("<a>1</a>")),
    case("c_point", "point", "'(1,2)'", None),
    case("c_range", "int4range", "'[1,5)'", None),
    case("c_bit", "bit(4)", "B'1010'", None),
];

const MYSQL: &[TypeCase] = &[
    case("c_tinyint", "tinyint", "7", Some("7")),
    case("c_smallint", "smallint", "300", Some("300")),
    case("c_mediumint", "mediumint", "70000", Some("70000")),
    case("c_int", "int", "123456", Some("123456")),
    case("c_bigint", "bigint unsigned", "18446744073709551615", Some("18446744073709551615")),
    case("c_decimal", "decimal(20,5)", "12345.67891", Some("12345.67891")),
    case("c_float", "float", "1.5", Some("1.5")),
    case("c_double", "double", "2.25", Some("2.25")),
    case("c_bit", "bit(8)", "b'1010'", None),
    case("c_bool", "boolean", "true", None),
    case("c_char", "char(5)", "'ab'", Some("ab")),
    case("c_varchar", "varchar(20)", "'hello'", Some("hello")),
    case("c_tinytext", "tinytext", "'tiny'", Some("tiny")),
    case("c_text", "text", "'hello text'", Some("hello text")),
    case("c_longtext", "longtext", "'long text'", Some("long text")),
    case("c_binary", "binary(4)", "x'DEADBEEF'", None),
    case("c_varbinary", "varbinary(8)", "x'CAFE'", None),
    case("c_blob", "blob", "x'00FF'", None),
    case("c_date", "date", "'2024-02-29'", Some("2024-02-29")),
    case("c_time", "time", "'13:14:15'", Some("13:14:15")),
    case("c_datetime", "datetime", "'2024-02-29 13:14:15'", Some("2024-02-29 13:14:15")),
    case("c_timestamp", "timestamp NULL", "'2024-02-29 13:14:15'", Some("2024-02-29")),
    case("c_year", "year", "2024", Some("2024")),
    case("c_enum", "enum('a','b')", "'b'", Some("b")),
    case("c_set", "set('x','y')", "'x,y'", Some("x,y")),
    case("c_json", "json", "'{\"a\": 1}'", Some("\"a\"")),
    case("c_point", "point", "ST_GeomFromText('POINT(1 2)')", None),
];

const ORACLE: &[TypeCase] = &[
    case("c_integer", "NUMBER(19)", "9007199254740993", Some("9007199254740993")),
    case("c_number", "NUMBER(20,5)", "12345.67891", Some("12345.67891")),
    case("c_bfloat", "BINARY_FLOAT", "1.5", Some("1.5")),
    case("c_bdouble", "BINARY_DOUBLE", "2.25", Some("2.25")),
    case("c_varchar2", "VARCHAR2(20)", "'hello'", Some("hello")),
    case("c_nvarchar2", "NVARCHAR2(20)", "N'héllo'", Some("héllo")),
    case("c_char", "CHAR(5)", "'ab'", Some("ab")),
    case("c_nchar", "NCHAR(5)", "N'cd'", Some("cd")),
    case("c_clob", "CLOB", "TO_CLOB('hello clob')", Some("hello clob")),
    case("c_nclob", "NCLOB", "TO_NCLOB('hello nclob')", Some("hello nclob")),
    case("c_blob", "BLOB", "HEXTORAW('DEADBEEF')", None),
    case("c_raw", "RAW(8)", "HEXTORAW('CAFE')", None),
    case("c_date", "DATE", "DATE '2024-02-29'", Some("2024-02-29")),
    case("c_timestamp", "TIMESTAMP", "TIMESTAMP '2024-02-29 13:14:15'", Some("2024-02-29 13:14:15")),
    case("c_timestamptz", "TIMESTAMP WITH TIME ZONE", "TIMESTAMP '2024-02-29 13:14:15 +00:00'", Some("2024-02-29")),
    case("c_interval_ds", "INTERVAL DAY TO SECOND", "INTERVAL '1 02:00:00' DAY TO SECOND", None),
    case("c_interval_ym", "INTERVAL YEAR TO MONTH", "INTERVAL '1-2' YEAR TO MONTH", None),
];

/// The text that is neither Latin nor in the basic plane alone.
pub const NON_LATIN: &str = "ज्ञान 知識 Ωμέγα \u{1F642}";

/// Rows of the table that is sorted, filtered and paged.
pub const ROWS: usize = 250;

/// One engine's spellings, and this run's table names.
pub struct Dialect {
    pub engine: Engine,
    prefix: String,
    /// The schema the fixtures are made in, as the catalog names it.
    pub schema: String,
}

impl Dialect {
    pub fn new(db: &Database) -> Self {
        let schema = match db.engine {
            Engine::Postgres => "public".to_string(),
            Engine::MySql => db.database.clone(),
            Engine::Oracle => db.user.to_uppercase(),
        };
        Self { engine: db.engine, prefix: format!("jnana_e2e_{}", std::process::id()), schema }
    }

    /// A table's name as the catalog holds it.
    pub fn table(&self, what: &str) -> String {
        let name = format!("{}_{what}", self.prefix);
        if self.engine == Engine::Oracle { name.to_uppercase() } else { name }
    }

    pub fn types(&self) -> &'static [TypeCase] {
        match self.engine {
            Engine::Postgres => POSTGRES,
            Engine::MySql => MYSQL,
            Engine::Oracle => ORACLE,
        }
    }

    /// Whether an empty string is stored as NULL.
    pub fn empty_is_null(&self) -> bool {
        self.engine == Engine::Oracle
    }

    /// How long the long value is.
    pub fn long(&self) -> usize {
        if self.engine == Engine::Oracle { 4000 } else { 10_000 }
    }

    pub fn one_value(&self, value: &str) -> String {
        match self.engine {
            Engine::Oracle => format!("SELECT {value} FROM dual"),
            _ => format!("SELECT {value}"),
        }
    }

    /// A statement that takes thirty seconds and changes nothing.
    pub fn slow(&self) -> &'static str {
        match self.engine {
            Engine::Postgres => "SELECT pg_sleep(30)",
            Engine::MySql => "SELECT SLEEP(30)",
            Engine::Oracle => "BEGIN DBMS_SESSION.SLEEP(30); END;",
        }
    }

    /// Ends a script's insert where the engine keeps it open.
    pub fn script_end(&self) -> &'static str {
        if self.engine == Engine::Oracle { ";\nCOMMIT" } else { "" }
    }

    fn fill_rows(&self, table: &str) -> String {
        match self.engine {
            Engine::Postgres => format!("INSERT INTO {table} SELECT g, 'row ' || g FROM generate_series(1, {ROWS}) g"),
            Engine::MySql => format!(
                "INSERT INTO {table} WITH RECURSIVE s(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM s WHERE n < {ROWS}) SELECT n, CONCAT('row ', n) FROM s"
            ),
            Engine::Oracle => format!("INSERT INTO {table} SELECT LEVEL, 'row ' || LEVEL FROM dual CONNECT BY LEVEL <= {ROWS}"),
        }
    }

    /// Makes this run's tables.
    pub fn make(&self, side: &Side) -> anyhow::Result<()> {
        let (int, short, long, charset) = match self.engine {
            Engine::Postgres => ("integer", "varchar(40)", "text", ""),
            Engine::MySql => ("int", "varchar(40)", "text", " DEFAULT CHARSET=utf8mb4"),
            Engine::Oracle => ("NUMBER(10)", "VARCHAR2(40)", "VARCHAR2(4000)", ""),
        };
        let types = self.table("types");
        let columns: Vec<String> = self.types().iter().map(|c| format!("{} {}", c.column, c.ddl)).collect();
        side.execute(&format!("CREATE TABLE {types} ({}){charset}", columns.join(", ")))?;
        let literals: Vec<&str> = self.types().iter().map(|c| c.literal).collect();
        side.execute(&format!("INSERT INTO {types} VALUES ({})", literals.join(", ")))?;

        let text = self.table("text");
        side.execute(&format!("CREATE TABLE {text} (id {int} PRIMARY KEY, v {long}){charset}"))?;
        let repeated = match self.engine {
            Engine::Postgres => format!("repeat('x', {})", self.long()),
            Engine::MySql => format!("REPEAT('x', {})", self.long()),
            Engine::Oracle => format!("RPAD('x', {}, 'x')", self.long()),
        };
        let national = if self.engine == Engine::Oracle { "UNISTR('\\091C\\094D\\091E\\093E\\0928 \\77E5\\8B58 \\03A9\\03BC\\03AD\\03B3\\03B1 \\D83D\\DE42')".to_string() } else { format!("'{NON_LATIN}'") };
        for (id, value) in [(1, "NULL".to_string()), (2, "''".to_string()), (3, repeated), (4, national)] {
            side.execute(&format!("INSERT INTO {text} VALUES ({id}, {value})"))?;
        }

        let rows = self.table("rows");
        side.execute(&format!("CREATE TABLE {rows} (id {int} PRIMARY KEY, name {short}){charset}"))?;
        side.execute(&self.fill_rows(&rows))?;

        side.execute(&format!("CREATE TABLE {} (id {int}){charset}", self.table("log")))?;
        Ok(())
    }

    /// Drops what [`Self::make`] made, and nothing else; a table that was
    /// never made is no error.
    pub fn drop_all(&self, side: &Side) {
        for what in ["types", "text", "rows", "log"] {
            if let Err(e) = side.execute(&format!("DROP TABLE {}", self.table(what))) {
                eprintln!("jnana-e2e: not dropped: {e}");
            }
        }
    }
}
