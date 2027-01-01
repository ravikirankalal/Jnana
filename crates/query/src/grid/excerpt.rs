//! A value quoted in a sentence: on one line, and only its start when it is
//! long.
//!
//! Not here: what a cell draws of a long value (`crate::logic::display_text`),
//! the sentences themselves (`rules`, `crate::table_query`).

/// Characters of a value a sentence quotes.
const QUOTED: usize = 40;

/// `value` as a sentence quotes it: its line breaks and tabs shown as spaces,
/// cut after [`QUOTED`] characters with "…". Reads no more of it than that.
pub(super) fn excerpt(value: &str) -> String {
    let mut chars = value.chars();
    let mut out: String = chars.by_ref().take(QUOTED).map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}
