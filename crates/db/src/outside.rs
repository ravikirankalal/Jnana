//! Words from outside Jnana (a server's, a program's, a driver's) with no
//! secret in them: what can't be seen is looked past first (control
//! characters, terminal escapes, direction and zero-width marks, a break
//! between two chunks or lines), then each secret is replaced by dots. Cutting
//! the words to length comes after, never before.
//! Not here: which secrets there are (who calls), or how the words are cleaned
//! for the screen (`ssh::ask::shown`).

const DOTS: &str = "••••";

/// A character a secret may be split by without looking split.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00ad}' | '\u{034f}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}' | '\u{2029}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
        )
}

/// The characters of `text` that show, each with the bytes it takes.
fn visible(text: &str) -> Vec<(usize, char)> {
    let mut out = Vec::with_capacity(text.len());
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '\u{1b}' {
            // A terminal's escape: "[…letter" (colours) or "]…BEL" (titles).
            match chars.peek().map(|(_, next)| *next) {
                Some('[') => {
                    chars.next();
                    for (_, c) in chars.by_ref() {
                        if ('@'..='~').contains(&c) {
                            break;
                        }
                    }
                }
                Some(']') => {
                    for (_, c) in chars.by_ref() {
                        if c == '\u{7}' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        } else if !unseen(c) {
            out.push((at, c));
        }
    }
    out
}

/// `text` with each of `secrets` replaced by dots, however it is split by what
/// doesn't show. One of one or two characters is replaced only where it stands
/// alone, so the rest of the words survive.
pub(crate) fn masked(text: &str, secrets: &[String]) -> String {
    let mut secrets: Vec<Vec<char>> =
        secrets.iter().map(|s| visible(s).into_iter().map(|(_, c)| c).collect::<Vec<_>>()).filter(|s| !s.is_empty()).collect();
    // Longest first, so one secret inside another leaves no tail.
    secrets.sort_by_key(|s| std::cmp::Reverse(s.len()));
    let mut out = text.to_string();
    for secret in secrets {
        let shown = visible(&out);
        let (mut done, mut next, mut at) = (0, String::with_capacity(out.len()), 0);
        while at + secret.len() <= shown.len() {
            let found = &shown[at..at + secret.len()];
            let (start, (last, c)) = (found[0].0, found[found.len() - 1]);
            let end = last + c.len_utf8();
            let alone = || {
                !out[..start].chars().next_back().is_some_and(char::is_alphanumeric)
                    && !out[end..].chars().next().is_some_and(char::is_alphanumeric)
            };
            if found.iter().map(|(_, c)| *c).eq(secret.iter().copied()) && (secret.len() >= 3 || alone()) {
                next.push_str(&out[done..start]);
                next.push_str(DOTS);
                done = end;
                at += secret.len();
            } else {
                at += 1;
            }
        }
        next.push_str(&out[done..]);
        out = next;
    }
    out
}

#[cfg(test)]
mod tests {
    fn masked(text: &str, secret: &str) -> String {
        let mut p = crate::ConnectionProfile::new(crate::Engine::Postgres);
        p.password = secret.into();
        crate::without_secrets(text, &p)
    }

    #[test]
    fn a_secret_is_found_however_it_is_split() {
        let secret = "hunter2-lab";
        for split in [
            "hunter2-lab",
            "hunt\u{7}er2-lab",
            "hunt\u{200b}er2-lab",
            "hunt\u{202e}er2-lab",
            "hunt\ner2-lab",
            "hunt\r\ner2-lab",
            "hunt\u{1b}[31mer2-lab",
            "hu\u{ad}nt\u{0}er2-la\u{feff}b",
        ] {
            assert_eq!(masked(&format!("said {split}, twice {split}."), secret), "said ••••, twice ••••.", "{split:?}");
        }
        assert_eq!(masked("hunter2 lab", secret), "hunter2 lab", "a space shows");
    }
}
