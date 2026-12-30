//! Words from outside Jnana (a server's, a program's, a driver's) with no
//! secret in them. Nothing is taken out of the words but the secrets
//! themselves: what a screen might not show (control characters, direction and
//! zero-width marks, a break between two chunks or lines), and what may be a
//! terminal's escape, is only looked past while a secret is looked for, and
//! may as well be part of one. So whatever is shown of the result, by any
//! screen, has no secret in it. Cutting the words to length comes after, never
//! before.
//! Not here: which secrets there are (who calls), or how the words are cleaned
//! for the screen (`ssh::ask::shown`).

use unicode_normalization::char::{canonical_combining_class, decompose_canonical};

const DOTS: &str = "••••";
/// Up to this many characters a secret is replaced only between word edges, so
/// that a short one doesn't eat the words around it.
const SHORT: usize = 5;

/// Unicode's Default_Ignorable_Code_Point (DerivedCoreProperties.txt), in
/// its order: what a screen draws nothing for.
const IGNORABLE: [(char, char); 17] = [
    ('\u{00ad}', '\u{00ad}'),
    ('\u{034f}', '\u{034f}'),
    ('\u{061c}', '\u{061c}'),
    ('\u{115f}', '\u{1160}'),
    ('\u{17b4}', '\u{17b5}'),
    ('\u{180b}', '\u{180f}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{ffa0}', '\u{ffa0}'),
    ('\u{fff0}', '\u{fff8}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0000}', '\u{e0fff}'),
];

/// Not in that list and as blank: the line and paragraph separators, the
/// interlinear annotation marks, the empty Braille pattern, the Khitan filler
/// and the empty notehead.
const BLANK: [(char, char); 5] = [
    ('\u{2028}', '\u{2029}'),
    ('\u{2800}', '\u{2800}'),
    ('\u{fff9}', '\u{fffb}'),
    ('\u{16fe4}', '\u{16fe4}'),
    ('\u{1d159}', '\u{1d159}'),
];

/// A character a secret may be split by without looking split.
fn unseen(c: char) -> bool {
    c.is_control() || IGNORABLE.iter().chain(&BLANK).any(|(from, to)| (*from..=*to).contains(&c))
}

/// One character of the words, in the normal form both sides are compared in.
struct Unit {
    c: char,
    /// The bytes of the character it came from.
    from: usize,
    to: usize,
    /// A secret may go on over it: it doesn't show, it is white space (a
    /// wrapped line, say), or it may be part of a terminal's escape.
    passed: bool,
    /// White space: a run of it stands for any run of it, since what shows
    /// the words may turn one kind into another.
    space: bool,
    /// Part of an escape, which is where a word begins or ends.
    escape: bool,
}

/// Which characters may be part of a terminal's escape, by their byte:
/// "[…letter" (colours), or "]…" up to BEL or `ESC \` (titles), and at the
/// latest the end of the line.
fn escapes(text: &str) -> Vec<bool> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut escape = vec![false; text.len()];
    let within = |i: usize, range: std::ops::RangeInclusive<char>| chars.get(i).is_some_and(|(_, c)| range.contains(c));
    let mut i = 0;
    while i < chars.len() {
        if chars[i].1 != '\u{1b}' {
            i += 1;
            continue;
        }
        let mut end = i + 1;
        match chars.get(end).map(|(_, c)| *c) {
            Some('[') => {
                end += 1;
                while within(end, '0'..='?') {
                    end += 1;
                }
                while within(end, ' '..='/') {
                    end += 1;
                }
                if within(end, '@'..='~') {
                    end += 1;
                }
            }
            Some(']') => {
                while end < chars.len() && chars[end].1 != '\n' {
                    let c = chars[end].1;
                    end += 1;
                    if c == '\u{7}' {
                        break;
                    }
                    if c == '\u{1b}' && chars.get(end).is_some_and(|(_, c)| *c == '\\') {
                        end += 1;
                        break;
                    }
                }
            }
            _ => {}
        }
        for (at, _) in &chars[i..end.min(chars.len())] {
            escape[*at] = true;
        }
        i = end.max(i + 1);
    }
    escape
}

/// The words as units, decomposed, combining marks in their canonical order.
fn units(text: &str) -> Vec<Unit> {
    let escape = escapes(text);
    let mut out: Vec<Unit> = Vec::with_capacity(text.len());
    for (from, c) in text.char_indices() {
        let to = from + c.len_utf8();
        let space = c.is_whitespace();
        let passed = space || unseen(c) || escape[from];
        decompose_canonical(c, |c| out.push(Unit { c, from, to, passed, space, escape: escape[from] }));
    }
    let mut start = 0;
    while start < out.len() {
        let mut end = start;
        while end < out.len() && canonical_combining_class(out[end].c) != 0 {
            end += 1;
        }
        out[start..end].sort_by_key(|u| canonical_combining_class(u.c));
        start = end + 1;
    }
    out
}

/// What is looked for of `secret`: what shows of it, each run of white space
/// as one space, none at either end.
fn sought(secret: &str) -> Vec<char> {
    let mut out: Vec<char> = Vec::new();
    for unit in units(secret) {
        if unit.space {
            if out.last().is_some_and(|c| *c != ' ') {
                out.push(' ');
            }
        } else if !unseen(unit.c) {
            out.push(unit.c);
        }
    }
    if out.last() == Some(&' ') {
        out.pop();
    }
    out
}

/// Where `secret` ([`sought`]) stands in `text`, as byte ranges.
fn find(text: &str, units: &[Unit], secret: &[char], found: &mut Vec<(usize, usize)>) {
    let short = secret.len() <= SHORT;
    let word = |c: char| c.is_alphanumeric();
    // Whether the words go on just before byte `at`, or from it.
    let tells = |u: &&Unit| u.escape || !unseen(u.c) || u.c.is_whitespace();
    let edge_before = |at: usize| {
        let before = units[..units.partition_point(|u| u.to <= at)].iter().rev().find(tells);
        before.is_none_or(|u| u.escape || !word(u.c))
    };
    let edge_after = |at: usize| {
        let after = units[units.partition_point(|u| u.from < at)..].iter().find(tells);
        after.is_none_or(|u| u.escape || !word(u.c))
    };
    // `begun[n]`: where the latest match of the first `n` characters that is
    // still open began, the earliest of them.
    let mut begun: Vec<Option<usize>> = vec![None; secret.len()];
    for unit in units {
        let mut next: Vec<Option<usize>> = vec![None; secret.len()];
        let mut whole = None;
        let mut step = |to: usize, start: usize| {
            let slot = if to == secret.len() { &mut whole } else { &mut next[to] };
            *slot = Some(slot.map_or(start, |other: usize| other.min(start)));
        };
        for (n, start) in begun.iter().enumerate() {
            let Some(start) = *start else { continue };
            let hit = if secret[n] == ' ' { unit.space } else { unit.c == secret[n] };
            if hit {
                step(n + 1, start);
            }
            if unit.passed {
                step(n, start);
            }
        }
        if unit.c == secret[0] && (!short || edge_before(unit.from)) {
            step(1, unit.from);
        }
        if let Some(start) = whole
            && (!short || edge_after(unit.to))
        {
            debug_assert!(text.is_char_boundary(start));
            found.push((start, unit.to));
        }
        begun = next;
    }
}

/// `text` with each of `secrets` replaced by dots, however it is split by what
/// doesn't show, wrapped or spaced, and composed. Where two overlap, all of
/// both goes.
pub(crate) fn masked(text: &str, secrets: &[String]) -> String {
    let read = units(text);
    let mut found = Vec::new();
    for secret in secrets {
        let secret = sought(secret);
        if !secret.is_empty() {
            find(text, &read, &secret, &mut found);
        }
    }
    found.sort_unstable();
    let (mut out, mut done) = (String::with_capacity(text.len()), 0);
    let mut found = found.into_iter().peekable();
    while let Some((start, mut end)) = found.next() {
        while let Some((_, next)) = found.next_if(|(at, _)| *at < end) {
            end = end.max(next);
        }
        out.push_str(&text[done..start]);
        out.push_str(DOTS);
        done = end;
    }
    out.push_str(&text[done..]);
    out
}

#[cfg(test)]
mod tests {
    fn masked(text: &str, secret: &str) -> String {
        let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
        p.password = secret.into();
        crate::without_secrets(text, &p)
    }

    /// The most any screen makes of `words`: nothing unseen, no line breaks.
    fn screen(words: &str) -> String {
        words.chars().filter(|c| !super::unseen(*c)).collect()
    }

    /// What may come between two pieces of a secret without looking like it.
    const BETWEEN: [&str; 20] = [
        "\u{2800}",
        "\u{fff9}\u{fffb}",
        "\u{fff0}\u{1bca0}",
        "\u{1d173}\u{16fe4}",
        "",
        "\u{7}",
        "\u{200b}",
        "\u{202e}",
        "\u{fe0f}",
        "\u{e0101}",
        "\u{3164}",
        "\u{115f}\u{1160}",
        "\n",
        "\r\n",
        "\u{1b}",
        "\u{1b}[31m",
        "\u{1b}[",
        "\u{1b}]0;title\u{7}",
        "\u{1b}]0;title\u{1b}\\",
        "\u{ad}\u{0}\u{feff}",
    ];
    /// What may stand before and after it: escapes that would swallow its
    /// first letters if they were taken out, ones that never end, words.
    const AROUND: [&str; 7] = ["", " ", "\u{1b}[", "\u{1b}]0;", "\u{1b}]0;t\u{1b}\\", "\u{1b}[1;", "x\u{7}"];

    #[test]
    fn whatever_it_came_in_no_screen_shows_the_secret() {
        for secret in ["hunter2-lab", "h.unter", "1;mpass"] {
            let chars: Vec<char> = secret.chars().collect();
            for before in AROUND {
                for after in AROUND {
                    for between in BETWEEN {
                        for cut in 1..chars.len() {
                            let (a, b): (String, String) = (chars[..cut].iter().collect(), chars[cut..].iter().collect());
                            let words = format!("said{before}{a}{between}{b}{after} done");
                            let shown = screen(&masked(&words, secret));
                            assert!(!shown.contains(secret), "{secret:?} in {words:?}: {shown:?}");
                        }
                    }
                }
            }
        }
    }

    /// A screen that shows any white space as one space (`ssh`'s quoting of a
    /// server turns line breaks and tabs into spaces).
    fn spaced(words: &str) -> String {
        let shown: String = words.chars().filter(|c| c.is_whitespace() || !super::unseen(*c)).collect();
        shown.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// What a passphrase's spaces may come back as.
    const SPACES: [&str; 8] = [" ", "  ", "\n", "\r\n", "\t", "\u{a0}", "\u{2003}", "\n    \u{200b}"];

    #[test]
    fn a_passphrase_is_found_however_it_is_spaced_or_wrapped() {
        for secret in ["correct horse battery", "  lead and trail\n", "a b c d e f"] {
            let words: Vec<&str> = secret.split_whitespace().collect();
            let whole = words.join(" ");
            for between in SPACES {
                let echoed = words.join(between);
                // Also wrapped inside a word.
                for cut in (1..echoed.len()).filter(|at| echoed.is_char_boundary(*at)) {
                    let (a, b) = echoed.split_at(cut);
                    for wrap in ["", "\n", "\r\n\t"] {
                        let text = format!("said:{between}{a}{wrap}{b}{between}done");
                        let shown = masked(&text, secret);
                        assert!(!spaced(&shown).contains(&whole), "{secret:?} in {text:?}: {shown:?}");
                        assert!(!screen(&shown).contains(&screen(&echoed)), "{secret:?} in {text:?}: {shown:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_wrapped_passphrase_is_taken_out_whole() {
        assert_eq!(masked("bye correct\nhorse\t battery.", "correct horse battery"), "bye ••••.");
    }

    #[test]
    fn an_escape_before_a_secret_takes_none_of_it() {
        assert_eq!(screen(&masked("\u{1b}[hunter2-lab", "hunter2-lab")), "[••••");
    }

    #[test]
    fn a_title_that_ends_without_a_bel_hides_nothing_after_it() {
        assert_eq!(screen(&masked("\u{1b}]0;t\u{1b}\\said hunter2-lab", "hunter2-lab")), "]0;t\\said ••••");
        assert_eq!(screen(&masked("\u{1b}]0;never ends\nsaid hunter2-lab", "hunter2-lab")), "]0;never endssaid ••••");
    }

    #[test]
    fn composed_or_not_is_the_same_secret() {
        assert_eq!(masked("said caf\u{e9}-au-lait", "cafe\u{301}-au-lait"), "said ••••");
        assert_eq!(masked("said cafe\u{301}-au-lait.", "caf\u{e9}-au-lait"), "said ••••.");
    }

    #[test]
    fn two_that_overlap_go_whole() {
        let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
        p.password = "abcdefgh".into();
        let mut ssh = crate::SshTunnel::new("bastion", "ops");
        ssh.secret = "efghijkl".into();
        p.ssh = Some(ssh);
        assert_eq!(crate::without_secrets("[abcdefghijkl]", &p), "[••••]");
    }

    #[test]
    fn a_short_secret_goes_only_between_word_edges() {
        assert_eq!(masked("the other one: 'the'", "the"), "•••• other one: '••••'");
        assert_eq!(masked("an answer: 'an' was refused", "an"), "•••• answer: '••••' was refused");
    }

    #[test]
    fn a_name_of_the_connections_own_is_left() {
        let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
        (p.user, p.password) = ("postgres".into(), "postgres".into());
        assert_eq!(crate::without_secrets("user \"postgres\" was refused", &p), "user \"postgres\" was refused");
    }
}
