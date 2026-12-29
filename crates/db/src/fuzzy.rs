//! Fuzzy matching for the palette: every character of the query, in order,
//! in the text (case-insensitive), in runs or at word starts (a letter or
//! two may be missing inside a word), scored so that runs of consecutive
//! characters, word starts and an early start rank first. One swapped pair
//! of neighbouring letters is forgiven, ranked below real matches. The
//! matched characters are returned so the row can colour exactly those.
//!
//! Plain functions over `&str`, free of UI, so the ranking rules are tested
//! on their own. A cheap subsequence check runs before the scoring pass, so
//! a list of tens of thousands of names filters in a few milliseconds.

/// What a query scored against one text: higher is better, and the char
/// indices (not bytes) of the matched characters, ascending.
#[derive(Clone, Debug, PartialEq)]
pub struct Match {
    pub score: i32,
    pub hits: Vec<usize>,
}

const HIT: i32 = 16;
const CONSECUTIVE: i32 = 18;
const WORD_START: i32 = 14;
const FIRST_CHAR: i32 = 20;
const GAP: i32 = 2;
const GAP_MAX: i32 = 20;
const EXACT: i32 = 60;
/// Letters that may be missing between two matched ones inside a word.
const SKIP_MAX: usize = 2;
/// Shortest query that forgives one swapped pair of letters.
const TRANSPOSE_MIN: usize = 3;
/// What a swapped pair costs: below a real match of the same letters.
const TRANSPOSED: i32 = 40;

/// Longest text scored with the full pass; longer texts (SQL) only take a
/// case-insensitive substring match.
const FUZZY_MAX_CHARS: usize = 160;

fn is_separator(c: char) -> bool {
    matches!(c, ' ' | '_' | '-' | '.' | '/' | '\\' | ':' | '(' | ',' | '·')
}

/// Whether the char at `ix` starts a word: the text's first char, a char
/// after a separator, or an upper-case char after a lower-case one.
fn word_start(chars: &[char], ix: usize) -> bool {
    if ix == 0 {
        return true;
    }
    let prev = chars[ix - 1];
    is_separator(prev) || (prev.is_lowercase() && chars[ix].is_uppercase())
}

fn fold(c: char) -> char {
    c.to_lowercase().next().unwrap_or(c)
}

/// Fuzzy-matches `query` (already trimmed) against `text`; `None` when some
/// query character is missing. An empty query matches everything with 0.
///
/// Letters may be skipped inside a word (a missing letter or two), but a
/// jump to another word must land on that word's start, so `cust` does not
/// find "Back to previous tab" by its scattered letters. When nothing
/// matches, one swapped pair of neighbouring letters is forgiven
/// (`prodcuts` finds "products"), scored below any real match.
pub fn fuzzy(query: &str, text: &str) -> Option<Match> {
    let q: Vec<char> = query.chars().map(fold).collect();
    if q.is_empty() {
        return Some(Match { score: 0, hits: Vec::new() });
    }
    let chars: Vec<char> = text.chars().collect();
    if chars.len() > FUZZY_MAX_CHARS {
        return substring(query, text);
    }
    let folded: Vec<char> = chars.iter().copied().map(fold).collect();
    if let Some(m) = place(&q, &chars, &folded) {
        return Some(m);
    }
    if q.len() < TRANSPOSE_MIN {
        return None;
    }
    let mut best: Option<Match> = None;
    let mut swapped = q.clone();
    for i in 0..q.len() - 1 {
        if q[i] == q[i + 1] {
            continue;
        }
        swapped.swap(i, i + 1);
        if let Some(m) = place(&swapped, &chars, &folded)
            && best.as_ref().is_none_or(|b| m.score > b.score)
        {
            best = Some(m);
        }
        swapped.swap(i, i + 1);
    }
    best.map(|mut m| {
        m.score -= TRANSPOSED;
        m
    })
}

/// Whether the next query letter may sit at `j` after the previous one at
/// `k` with letters skipped between: at a word start, or later in the same
/// word with at most [`SKIP_MAX`] letters missing.
fn gap_allowed(chars: &[char], k: usize, j: usize) -> bool {
    word_start(chars, j) || (j - k - 1 <= SKIP_MAX && !(k + 1..j).any(|t| word_start(chars, t) || is_separator(chars[t])))
}

/// The best placement of `q` in the text (see [`fuzzy`]), or `None`.
fn place(q: &[char], chars: &[char], folded: &[char]) -> Option<Match> {
    // Quick reject: is it a subsequence at all?
    let mut qi = 0;
    for &c in folded {
        if qi < q.len() && c == q[qi] {
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }

    // Best score for matching q[..=i] with q[i] at text position j, over all
    // earlier placements. O(len(q) * len(text)^2) in the worst case, but the
    // texts here are short names.
    let (n, m) = (q.len(), folded.len());
    const NONE: i32 = i32::MIN / 2;
    let mut best = vec![vec![NONE; m]; n];
    let mut from = vec![vec![usize::MAX; m]; n];
    for j in 0..m {
        if folded[j] == q[0] {
            let mut s = HIT - (j as i32 * GAP).min(GAP_MAX);
            if j == 0 {
                s += FIRST_CHAR;
            }
            if word_start(chars, j) {
                s += WORD_START;
            }
            best[0][j] = s;
        }
    }
    for i in 1..n {
        for j in i..m {
            if folded[j] != q[i] {
                continue;
            }
            let bonus = HIT + if word_start(chars, j) { WORD_START } else { 0 };
            let mut top = NONE;
            let mut arg = usize::MAX;
            for k in (i - 1)..j {
                if best[i - 1][k] == NONE {
                    continue;
                }
                let s = if k + 1 == j {
                    best[i - 1][k] + CONSECUTIVE
                } else if gap_allowed(chars, k, j) {
                    best[i - 1][k] - ((j - k - 1) as i32 * GAP).min(GAP_MAX)
                } else {
                    continue;
                };
                if s > top {
                    top = s;
                    arg = k;
                }
            }
            if arg != usize::MAX {
                best[i][j] = top + bonus;
                from[i][j] = arg;
            }
        }
    }
    let (mut j, mut score) = (usize::MAX, NONE);
    for (k, &s) in best[n - 1].iter().enumerate() {
        if s > score {
            score = s;
            j = k;
        }
    }
    if j == usize::MAX {
        return None;
    }
    let mut hits = vec![0; n];
    for i in (0..n).rev() {
        hits[i] = j;
        if i > 0 {
            j = from[i][j];
        }
    }
    if n == m {
        score += EXACT;
    }
    // A shorter text with the same matches is the closer one.
    score -= (m as i32 - n as i32).min(40) / 4;
    Some(Match { score, hits })
}

/// A case-insensitive substring match: the first occurrence, scored like a
/// consecutive run (for long texts such as SQL, where scattered characters
/// would match almost anything).
pub fn substring(query: &str, text: &str) -> Option<Match> {
    let q: Vec<char> = query.chars().map(fold).collect();
    if q.is_empty() {
        return Some(Match { score: 0, hits: Vec::new() });
    }
    let chars: Vec<char> = text.chars().collect();
    let folded: Vec<char> = chars.iter().copied().map(fold).collect();
    let start = folded.windows(q.len()).position(|w| w == q.as_slice())?;
    let mut score = q.len() as i32 * (HIT + CONSECUTIVE) - CONSECUTIVE;
    if word_start(&chars, start) {
        score += WORD_START;
    }
    score -= (start as i32 * GAP).min(GAP_MAX);
    Some(Match { score, hits: (start..start + q.len()).collect() })
}

/// Byte ranges of `text` for the char indices `hits`, merged where they
/// touch, for `StyledText` highlights.
pub fn byte_ranges(text: &str, hits: &[usize]) -> Vec<std::ops::Range<usize>> {
    let mut out: Vec<std::ops::Range<usize>> = Vec::new();
    let mut want = hits.iter().copied().peekable();
    for (ci, (bi, c)) in text.char_indices().enumerate() {
        if want.peek() != Some(&ci) {
            continue;
        }
        want.next();
        let end = bi + c.len_utf8();
        match out.last_mut() {
            Some(last) if last.end == bi => last.end = end,
            _ => out.push(bi..end),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hits(q: &str, t: &str) -> Vec<usize> {
        fuzzy(q, t).expect("matches").hits
    }

    #[test]
    fn every_query_character_must_appear_in_order() {
        assert!(fuzzy("ord", "orders").is_some());
        assert!(fuzzy("ORD", "orders").is_some(), "case-insensitive");
        assert!(fuzzy("odr", "orders").is_some(), "o, d, r in order");
        assert!(fuzzy("dro", "orders").is_none());
        assert!(fuzzy("x", "orders").is_none());
        assert_eq!(fuzzy("", "orders"), Some(Match { score: 0, hits: vec![] }));
    }

    #[test]
    fn hits_are_the_best_placement() {
        assert_eq!(hits("ord", "orders"), vec![0, 1, 2]);
        // The run inside "word" beats scattered letters.
        assert_eq!(hits("ord", "Toggle word wrap"), vec![8, 9, 10]);
        // A word start beats a mid-word letter.
        assert_eq!(hits("oi", "order_items"), vec![0, 6]);
    }

    #[test]
    fn ranking_prefers_prefixes_runs_and_short_names() {
        let score = |q: &str, t: &str| fuzzy(q, t).map(|m| m.score).unwrap_or(i32::MIN);
        assert!(score("ord", "orders") > score("ord", "reorder_stock()"), "a prefix beats a mid-word run");
        assert!(score("ord", "orders") > score("ord", "order_items"), "the shorter name wins a tie");
        assert!(score("ord", "reorder_stock()") > score("ord", "rexoxrxd"), "a run beats scattered letters");
        assert!(score("orders", "orders") > score("orders", "orders_by_day"), "an exact match is first");
        assert!(score("oi", "order_items") > score("oi", "notification"), "word starts count");
    }

    #[test]
    fn a_missing_letter_inside_a_word_still_matches() {
        assert!(fuzzy("custmers", "customers").is_some());
        assert!(fuzzy("ORDR", "orders").is_some());
        assert_eq!(hits("rbc", "revenue_by_country"), vec![0, 8, 11], "word starts");
    }

    #[test]
    fn scattered_letters_across_words_do_not_match() {
        assert!(fuzzy("cust", "Back to previous tab").is_none(), "u, s, t sit mid-word in other words");
        assert!(fuzzy("emp", "customers_sample.sql").is_none());
        assert!(fuzzy("ordr", "Toggle word wrap").is_none());
        assert!(fuzzy("cus", "customers").is_some());
    }

    #[test]
    fn one_swapped_pair_is_forgiven_below_real_matches() {
        let m = fuzzy("prodcuts", "products").expect("a transposition is forgiven");
        assert_eq!(m.hits.len(), 8);
        let real = fuzzy("products", "products").unwrap().score;
        assert!(m.score < real);
        assert!(fuzzy("od", "do").is_none(), "too short to forgive");
        assert!(fuzzy("xyz", "products").is_none());
    }

    #[test]
    fn long_texts_take_a_substring_match() {
        let sql = format!("SELECT status, count(*) FROM dispute_txn GROUP BY 1; -- {}", "x".repeat(200));
        let m = fuzzy("disp", &sql).expect("found");
        assert_eq!(m.hits, (29..33).collect::<Vec<_>>());
        assert!(fuzzy("dsxp", &sql).is_none(), "no scattered matches in long SQL");
        assert_eq!(substring("DISP", "select * from dispute").unwrap().hits, vec![14, 15, 16, 17]);
    }

    #[test]
    fn byte_ranges_merge_runs_and_respect_utf8() {
        assert_eq!(byte_ranges("orders", &[0, 1, 2]), vec![0..3]);
        assert_eq!(byte_ranges("orders", &[0, 2]), vec![0..1, 2..3]);
        assert_eq!(byte_ranges("é_ord", &[2, 3]), vec![3..5]);
        assert_eq!(byte_ranges("abc", &[]), Vec::<std::ops::Range<usize>>::new());
    }

    #[test]
    fn twenty_thousand_names_filter_quickly() {
        let names: Vec<String> = (0..20_000).map(|i| format!("table_{i}_audit_log")).collect();
        // The best of a few: other tests and builds run beside this one.
        let best = (0..5)
            .map(|_| {
                let started = std::time::Instant::now();
                assert!(names.iter().filter(|n| fuzzy("t19999a", n).is_some()).count() >= 1);
                started.elapsed()
            })
            .min()
            .expect("it ran");
        assert!(best.as_millis() < 400, "took {best:?}");
    }
}
