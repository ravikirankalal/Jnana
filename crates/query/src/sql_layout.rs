//! Format SQL: `sqlformat`'s line breaks and indents put between the text's
//! own tokens, so that no token is ever rewritten, split or joined; a result
//! that wouldn't read as the same statements is not offered.
//!
//! Not here: the editor command and its words (tab/tab_api.rs), a result's
//! rows as text (formats.rs).

use jnana_db::Engine;
use jnana_db::sql::{LexRules, Token, TokenKind, lex, tokenize};

/// One token of the text as written.
#[derive(Debug, Clone, Copy)]
struct Piece<'a> {
    text: &'a str,
    kind: TokenKind,
    /// What stood before it.
    gap: &'a str,
    /// A `-` or `+` the lexer read as the tail of the operator before it.
    split: bool,
}

/// `sql` laid out: clauses on their own lines, two-space indent, keyword case
/// as written, one blank line between statements. `None` when that can't be
/// done without changing what it says.
pub fn format_sql(sql: &str, engine: Option<Engine>) -> Option<String> {
    // The client's DELIMITER lines are read line by line: left as they are.
    if engine == Some(Engine::MySql) && sql.lines().any(|l| l.trim_start().get(..10).is_some_and(|w| w.eq_ignore_ascii_case("delimiter "))) {
        return None;
    }
    let options = sqlformat::FormatOptions {
        indent: sqlformat::Indent::Spaces(2),
        uppercase: None,
        lines_between_queries: 2,
        ignore_case_convert: None,
    };
    let laid = sqlformat::format(sql, &sqlformat::QueryParams::None, &options);
    let gaps = gaps_before(sql, &laid)?;
    let written = pieces(sql, engine);
    let mut out = String::with_capacity(laid.len());
    // How many non-blank characters of `sql` come before the piece.
    let mut at = 0;
    for (i, piece) in written.iter().enumerate() {
        if let Some(prev) = i.checked_sub(1).map(|p| written[p]) {
            let gap = gaps.get(at).copied().unwrap_or("");
            out.push_str(gap_between(&written, i, prev, *piece, gap, engine));
        }
        out.push_str(piece.text);
        at += piece.text.chars().filter(|c| !c.is_whitespace()).count();
    }
    // Keep the text's own trailing newline, if it had one.
    if sql.ends_with('\n') {
        out.push('\n');
    }
    let same = |a: &str| pieces(a, engine).iter().map(|p| p.text.trim_end().to_string()).collect::<Vec<_>>();
    (same(&out) == same(sql)).then_some(out)
}

/// The blank text before each non-blank character of `laid`, when its
/// non-blank characters are those of `sql`.
fn gaps_before<'a>(sql: &str, laid: &'a str) -> Option<Vec<&'a str>> {
    let mut gaps = Vec::new();
    let mut end = 0;
    let mut theirs = sql.chars().filter(|c| !c.is_whitespace());
    for (i, c) in laid.char_indices().filter(|(_, c)| !c.is_whitespace()) {
        if theirs.next() != Some(c) {
            return None;
        }
        gaps.push(&laid[end..i]);
        end = i + c.len_utf8();
    }
    theirs.next().is_none().then_some(gaps)
}

/// The tokens of `sql` other than blanks, with a sign the lexer glued to an
/// operator (`=-`) read as its own, as the servers read it.
fn pieces(sql: &str, engine: Option<Engine>) -> Vec<Piece<'_>> {
    let tokens: Vec<Token> = match engine {
        Some(engine) => tokenize(sql, engine),
        None => lex(sql, &LexRules::STANDARD),
    };
    let mut out = Vec::new();
    let mut gap = "";
    for token in tokens {
        let mut text = &sql[token.start..token.end];
        if token.kind == TokenKind::Whitespace {
            gap = text;
            continue;
        }
        let mut signs = Vec::new();
        // PostgreSQL's rule: an operator with none of these ends in no sign.
        if token.kind == TokenKind::Operator && !text.contains(['~', '!', '@', '#', '^', '&', '|', '%']) {
            while text.len() > 1 && text.ends_with(['-', '+']) {
                signs.push(&text[text.len() - 1..]);
                text = &text[..text.len() - 1];
            }
        }
        out.push(Piece { text, kind: token.kind, gap, split: false });
        out.extend(signs.into_iter().rev().map(|text| Piece { text, kind: TokenKind::Operator, gap: "", split: true }));
        gap = "";
    }
    out
}

/// What goes between `prev` and `piece` (`written[i]`), where `sqlformat`
/// put `laid`.
fn gap_between<'a>(written: &[Piece<'a>], i: usize, prev: Piece<'a>, piece: Piece<'a>, laid: &'a str, engine: Option<Engine>) -> &'a str {
    let comment_to_line_end = prev.kind == TokenKind::Comment && !prev.text.starts_with("/*");
    let symbol = |p: Piece| match p.kind {
        TokenKind::Operator => true,
        TokenKind::Punct => !matches!(p.text, "(" | ")" | "," | "." | "[" | "]" | "{" | "}"),
        TokenKind::Param => p.text == "?",
        _ => false,
    };
    let word = matches!(prev.kind, TokenKind::Ident | TokenKind::Keyword | TokenKind::Type | TokenKind::Function);
    // Written together and only one thing together: `?|`, `#>>`, `@name`,
    // `:bind`, `x'00'`, `U&'…'`.
    let glued = piece.gap.is_empty()
        && !piece.split
        && ((symbol(prev) && symbol(piece))
            || (symbol(prev) && prev.text.ends_with(['@', ':', '#']))
            || (piece.kind == TokenKind::String && (word || prev.text == "&"))
            || (prev.text.eq_ignore_ascii_case("u") && piece.text.starts_with('&')));
    let sign = |p: Piece| matches!(p.text, "-" | "+");
    // Unary minus is written against its number, as people do.
    if !comment_to_line_end && sign(prev) && unary(written, i - 1) && !sign(piece) && piece.kind != TokenKind::Comment {
        return "";
    }
    if piece.kind == TokenKind::SlashLine || prev.kind == TokenKind::SlashLine {
        return if laid.contains('\n') { laid } else { "\n" };
    }
    if comment_to_line_end {
        return if laid.contains('\n') { laid } else { "\n" };
    }
    if glued {
        return "";
    }
    if !laid.is_empty() {
        return laid;
    }
    if sign(piece) || sign(prev) {
        // Never `--`, never `2 -3`, never `(- 1)`.
        return if sign(piece) && unary(written, i) && matches!(prev.text, "(" | "[") { "" } else { " " };
    }
    // Keep apart what would read as one.
    let together = format!("{}{}", prev.text, piece.text);
    let apart = pieces(&together, engine);
    if !piece.gap.is_empty() && !(apart.len() == 2 && apart[0].text == prev.text && apart[1].text == piece.text) { " " } else { "" }
}

/// Whether the sign at `written[i]` belongs to what follows it rather than
/// standing between two values.
fn unary(written: &[Piece], i: usize) -> bool {
    const BEFORE_A_VALUE: [&str; 22] = [
        "SELECT", "WHERE", "AND", "OR", "NOT", "THEN", "ELSE", "WHEN", "CASE", "ON", "BY", "IN", "LIKE", "BETWEEN", "LIMIT", "OFFSET",
        "RETURN", "RETURNING", "HAVING", "INTERVAL", "DISTINCT", "VALUES",
    ];
    let Some(before) = written[..i].iter().rev().find(|p| p.kind != TokenKind::Comment) else { return true };
    match before.kind {
        TokenKind::Operator | TokenKind::Semicolon => true,
        TokenKind::Punct => matches!(before.text, "(" | "," | "["),
        _ => BEFORE_A_VALUE.iter().any(|w| before.text.eq_ignore_ascii_case(w)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pg(sql: &str) -> Option<String> {
        format_sql(sql, Some(Engine::Postgres))
    }

    #[test]
    fn it_lays_out_clauses_and_keeps_statements() {
        let out = pg("select id, name from customers where id = 1; select 2;\n").expect("laid out");
        assert!(out.lines().count() > 3, "clauses go on their own lines: {out}");
        assert_eq!(out.matches(';').count(), 2, "{out}");
        assert!(out.ends_with('\n'));
        assert!(!pg("select 1").expect("laid out").ends_with('\n'));
    }

    #[test]
    fn a_minus_is_written_as_people_write_it_and_never_becomes_a_comment() {
        for (sql, wanted) in [
            ("select * from t where id = -1", "id = -1"),
            ("select * from t where id=-1", "id = -1"),
            ("select 2 * -3", "2 * -3"),
            ("select 2 - -3", "2 - -3"),
            ("select a - (-b)", "a - (-b)"),
            ("select - -1", "- -1"),
            ("select a-1", "a - 1"),
        ] {
            let out = pg(sql).unwrap_or_else(|| panic!("{sql} wasn't laid out"));
            assert!(out.contains(wanted), "{sql}: {out}");
            assert!(!out.contains("--"), "{sql}: {out}");
        }
    }

    #[test]
    fn operators_strings_comments_and_binds_stay_whole() {
        let keeps = |engine: Engine, sql: &str, kept: &[&str]| {
            let out = format_sql(sql, Some(engine)).unwrap_or_else(|| panic!("{sql} wasn't laid out"));
            for k in kept {
                assert!(out.contains(k), "{k} in {sql}: {out}");
            }
        };
        keeps(
            Engine::Postgres,
            "select /*+ hint */ a->>'k', b#>>'{x}', c @> d, e ?| f, g::int, h !~* 'x', E'a\\'b', $tag$ a  b $tag$ from t where x => 1 -- end\n",
            &["/*+ hint */", "->>", "#>>", "@>", "?|", "::", "!~*", "E'a\\'b'", "$tag$ a  b $tag$", "=>", "-- end"],
        );
        keeps(Engine::MySql, "select @total := 1, a <=> b from t where c = @v", &["@total", ":=", "<=>", "@v"]);
        keeps(Engine::Oracle, "select q'[it's  here]' from dual where id = :id", &["q'[it's  here]'", ":id"]);
    }

    #[test]
    fn a_delimiter_script_is_left_alone() {
        assert_eq!(format_sql("DELIMITER //\ncreate procedure p() begin select 1; end //\nDELIMITER ;\n", Some(Engine::MySql)), None);
    }
}
