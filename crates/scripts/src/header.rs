//! The first line of a table tab's script, which ties the file to its table:
//!
//! ```text
//! -- jnana: table-tab connection=nfs-prod database=shop table=public.orders
//! ```
//!
//! Values with spaces, quotes or backslashes (or empty ones) are written in
//! double quotes with `\"` and `\\` escapes; the parser accepts either form
//! and the keys in any order.

/// What a table tab's script is about.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ScriptHeader {
    /// The connection's name, as shown in the title bar.
    pub connection: String,
    pub database: String,
    /// `schema.table` (or a bare `table` where the engine has no schemas).
    pub table: String,
}

impl ScriptHeader {
    pub fn new(connection: impl Into<String>, database: impl Into<String>, table: impl Into<String>) -> Self {
        Self { connection: connection.into(), database: database.into(), table: table.into() }
    }

    /// The schema and table name: `("public", "orders")`, or `("", "orders")`
    /// for an unqualified table.
    pub fn schema_and_table(&self) -> (&str, &str) {
        match self.table.split_once('.') {
            Some((schema, table)) => (schema, table),
            None => ("", self.table.as_str()),
        }
    }

    /// The header line itself, without a line break.
    pub fn line(&self) -> String {
        format!(
            "{PREFIX} connection={} database={} table={}",
            quote(&self.connection),
            quote(&self.database),
            quote(&self.table)
        )
    }
}

const PREFIX: &str = "-- jnana: table-tab";

/// Splits a script into its table-tab header and the body after it, or
/// `None` when the first line is not a complete header.
pub fn parse_header(text: &str) -> Option<(ScriptHeader, &str)> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let (line, body) = match text.find('\n') {
        Some(ix) => (&text[..ix], &text[ix + 1..]),
        None => (text, ""),
    };
    let line = line.strip_suffix('\r').unwrap_or(line);
    let rest = line.trim_start().strip_prefix(PREFIX)?;
    // "table-tab" must be a whole word.
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let (mut connection, mut database, mut table) = (None, None, None);
    for (key, value) in fields(rest)? {
        match key.as_str() {
            "connection" => connection = Some(value),
            "database" => database = Some(value),
            "table" => table = Some(value),
            _ => {}
        }
    }
    let header = ScriptHeader { connection: connection?, database: database?, table: table? };
    if header.table.is_empty() {
        return None;
    }
    Some((header, body))
}

/// The script text: the header line, a line break, then `body`.
pub fn write_header(header: &ScriptHeader, body: &str) -> String {
    let line = header.line();
    let mut out = String::with_capacity(line.len() + 1 + body.len());
    out.push_str(&line);
    out.push('\n');
    out.push_str(body);
    out
}

/// `key=value` pairs, whitespace-separated; `None` on an unterminated quote
/// or a word without `=`.
fn fields(s: &str) -> Option<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut chars = s.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        if chars.peek().is_none() {
            return Some(out);
        }
        let mut key = String::new();
        while let Some(c) = chars.next_if(|c| *c != '=' && !c.is_whitespace()) {
            key.push(c);
        }
        chars.next_if_eq(&'=')?;
        let mut value = String::new();
        if chars.next_if_eq(&'"').is_some() {
            loop {
                match chars.next()? {
                    '"' => break,
                    '\\' => value.push(chars.next()?),
                    c => value.push(c),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                value.push(c);
            }
        }
        out.push((key, value));
    }
}

fn quote(value: &str) -> String {
    let plain = !value.is_empty() && !value.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\');
    if plain {
        return value.to_string();
    }
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        if c == '"' || c == '\\' {
            out.push('\\');
        }
        // A line break would end the header line: keep the value on it.
        out.push(if c == '\n' || c == '\r' { ' ' } else { c });
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_canvas_header() {
        let text = "-- jnana: table-tab connection=nfs-prod database=shop table=public.orders\nSELECT 1;\n";
        let (h, body) = parse_header(text).unwrap();
        assert_eq!(h, ScriptHeader::new("nfs-prod", "shop", "public.orders"));
        assert_eq!(h.schema_and_table(), ("public", "orders"));
        assert_eq!(body, "SELECT 1;\n");
    }

    #[test]
    fn writes_the_canvas_header() {
        let h = ScriptHeader::new("nfs-prod", "shop", "public.orders");
        assert_eq!(
            write_header(&h, "SELECT 1;"),
            "-- jnana: table-tab connection=nfs-prod database=shop table=public.orders\nSELECT 1;"
        );
    }

    #[test]
    fn round_trips_awkward_values() {
        for h in [
            ScriptHeader::new("shop (test)", "my db", "public.\"Order Lines\""),
            ScriptHeader::new("a\\b", "", "orders"),
            ScriptHeader::new("x=y", "d", "s.t"),
        ] {
            let text = write_header(&h, "body\nmore");
            let (back, body) = parse_header(&text).unwrap();
            assert_eq!(back, h);
            assert_eq!(body, "body\nmore");
        }
    }

    #[test]
    fn accepts_any_order_crlf_bom_and_no_body() {
        let text = "\u{feff}-- jnana: table-tab table=orders database=\"shop\" connection=c\r\n";
        let (h, body) = parse_header(text).unwrap();
        assert_eq!(h, ScriptHeader::new("c", "shop", "orders"));
        assert_eq!(h.schema_and_table(), ("", "orders"));
        assert_eq!(body, "");
        assert!(parse_header("-- jnana: table-tab connection=c database=d table=t").is_some_and(|(_, b)| b.is_empty()));
    }

    #[test]
    fn rejects_other_first_lines() {
        for text in [
            "",
            "SELECT 1;",
            "-- jnana: table-tabs connection=c database=d table=t",
            "-- jnana: table-tab connection=c database=d",
            "-- jnana: table-tab connection=c database=d table=",
            "-- jnana: table-tab connection=\"c database=d table=t",
            "-- jnana: table-tab connection database=d table=t",
            "SELECT 1;\n-- jnana: table-tab connection=c database=d table=t",
        ] {
            assert!(parse_header(text).is_none(), "{text:?}");
        }
    }

    #[test]
    fn a_line_break_in_a_value_stays_on_the_header_line() {
        let h = ScriptHeader::new("two\nlines", "d", "t");
        let text = write_header(&h, "SELECT 1;");
        assert_eq!(text.lines().count(), 2);
        assert_eq!(parse_header(&text).unwrap().0.connection, "two lines");
    }
}
