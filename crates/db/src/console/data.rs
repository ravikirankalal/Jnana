//! Data files for `\copy`, `LOAD DATA LOCAL INFILE` and SQLcl `LOAD`:
//! reading records from text and writing them back (CSV, or the tab-
//! separated text format of psql and MySQL).

/// CSV, or delimited text with backslash escapes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DataKind {
    Csv,
    /// psql's text format, MySQL's default: `\t`, `\n`, `\\` escapes,
    /// `\N` for NULL.
    Text,
}

/// The first line of the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Header {
    None,
    /// A header line, skipped on read and written on write (psql HEADER).
    Skip,
    /// A header line naming the columns to load (SQLcl LOAD).
    Names,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataFormat {
    pub kind: DataKind,
    pub delimiter: char,
    /// CSV: the quote character (MySQL `ENCLOSED BY`).
    pub quote: Option<char>,
    /// The escape character inside fields (`\` for text; CSV: none, a
    /// doubled quote).
    pub escape: Option<char>,
    /// An unquoted field equal to this is NULL (CSV: empty; text: `\N`).
    pub null: String,
    pub header: Header,
    /// Lines to skip at the start (MySQL `IGNORE n LINES`), after the header.
    pub skip: usize,
}

impl DataFormat {
    /// psql `csv`: comma, `"` quotes, empty unquoted field is NULL.
    pub fn csv() -> Self {
        Self { kind: DataKind::Csv, delimiter: ',', quote: Some('"'), escape: None, null: String::new(), header: Header::None, skip: 0 }
    }

    /// psql / MySQL text: tab-separated, backslash escapes, `\N` is NULL.
    pub fn text() -> Self {
        Self { kind: DataKind::Text, delimiter: '\t', quote: None, escape: Some('\\'), null: "\\N".into(), header: Header::None, skip: 0 }
    }
}

/// The records of `data` (a field is `None` for NULL). With
/// [`Header::Names`] the first record is returned too, as the column names.
pub fn parse_records(data: &str, f: &DataFormat) -> Vec<Vec<Option<String>>> {
    let mut out = Vec::new();
    let mut chars = data.chars().peekable();
    let mut record: Vec<Option<String>> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut any = false;
    loop {
        let Some(c) = chars.next() else {
            if any || !field.is_empty() || !record.is_empty() {
                record.push(finish(&field, quoted, f));
                out.push(std::mem::take(&mut record));
            }
            break;
        };
        any = true;
        if Some(c) == f.quote && field.is_empty() && !quoted {
            quoted = true;
            // Inside quotes until the closing quote (a doubled quote is one).
            while let Some(q) = chars.next() {
                if Some(q) == f.quote {
                    if chars.peek() == Some(&q) {
                        chars.next();
                        field.push(q);
                        continue;
                    }
                    break;
                }
                if Some(q) == f.escape && f.escape != f.quote {
                    if let Some(n) = chars.next() {
                        field.push(unescape(n));
                    }
                    continue;
                }
                field.push(q);
            }
            continue;
        }
        if Some(c) == f.escape && !quoted {
            match chars.next() {
                Some('N') if f.kind == DataKind::Text || f.escape == Some('\\') => field.push_str("\\N"),
                Some(n) => field.push(unescape_text(n)),
                None => {}
            }
            continue;
        }
        if c == f.delimiter {
            record.push(finish(&field, quoted, f));
            field.clear();
            quoted = false;
            continue;
        }
        if c == '\r' && chars.peek() == Some(&'\n') {
            continue;
        }
        if c == '\n' {
            record.push(finish(&field, quoted, f));
            field.clear();
            quoted = false;
            any = false;
            out.push(std::mem::take(&mut record));
            continue;
        }
        field.push(c);
    }
    let skip = f.skip + usize::from(f.header == Header::Skip);
    out.into_iter().skip(skip).collect()
}

fn finish(field: &str, quoted: bool, f: &DataFormat) -> Option<String> {
    if quoted {
        return Some(field.to_string());
    }
    if field == f.null || field == "\\N" && f.escape == Some('\\') {
        return None;
    }
    Some(field.to_string())
}

fn unescape(c: char) -> char {
    unescape_text(c)
}

fn unescape_text(c: char) -> char {
    match c {
        't' => '\t',
        'n' => '\n',
        'r' => '\r',
        '0' => '\0',
        'b' => '\u{8}',
        'Z' => '\u{1a}',
        other => other,
    }
}

/// `rows` (and the header `names`, when the format has one) as file text.
pub fn write_records(names: &[String], rows: &[Vec<Option<String>>], f: &DataFormat) -> String {
    let mut out = String::new();
    if f.header != Header::None {
        let head: Vec<Option<String>> = names.iter().map(|n| Some(n.clone())).collect();
        write_record(&mut out, &head, f);
    }
    for r in rows {
        write_record(&mut out, r, f);
    }
    out
}

fn write_record(out: &mut String, r: &[Option<String>], f: &DataFormat) {
    for (i, v) in r.iter().enumerate() {
        if i > 0 {
            out.push(f.delimiter);
        }
        match v {
            None => out.push_str(&f.null),
            Some(v) => match f.kind {
                DataKind::Csv => {
                    let q = f.quote.unwrap_or('"');
                    let needs = v.is_empty() && f.null.is_empty()
                        || v.contains(f.delimiter)
                        || v.contains(q)
                        || v.contains('\n')
                        || v.contains('\r')
                        || *v == f.null;
                    if needs {
                        out.push(q);
                        for c in v.chars() {
                            if c == q {
                                out.push(q);
                            }
                            out.push(c);
                        }
                        out.push(q);
                    } else {
                        out.push_str(v);
                    }
                }
                DataKind::Text => {
                    for c in v.chars() {
                        match c {
                            '\\' => out.push_str("\\\\"),
                            '\t' => out.push_str("\\t"),
                            '\n' => out.push_str("\\n"),
                            '\r' => out.push_str("\\r"),
                            c if c == f.delimiter => {
                                out.push('\\');
                                out.push(c);
                            }
                            c => out.push(c),
                        }
                    }
                }
            },
        }
    }
    out.push('\n');
}
