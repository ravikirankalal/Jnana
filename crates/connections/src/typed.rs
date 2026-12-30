//! What a text typed or pasted into a find field is: a database's address,
//! one that can't be read, or a search; the first page's fields and the
//! palette's Connections list both ask here.
//!
//! Not here: reading the string (`jnana_db::parse`), the form it opens
//! (`dialog`), or what each field does with a search.

use gpui_kit::{App, Window};

use crate::core_api::{self, ParsedConnection};
use crate::dialog::{Entry, Mode, logic, open_with};

/// Which field the text is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Field {
    /// A field for an address and nothing else.
    Address,
    /// A field that also searches connections; `matches`: something matches.
    Search { matches: bool },
}

/// What the text is.
pub enum Typed {
    Address(Address),
    /// Written as an address that can't be read: the sentence that says why,
    /// quoting nothing that may be a password.
    Unreadable(String),
    Search,
}

/// A readable address.
#[derive(Clone)]
pub struct Address(ParsedConnection);

impl Address {
    /// The address, never with its password.
    pub fn shown(&self) -> String {
        self.0.to_profile().to_url(false)
    }

    /// Opens New connection filled in from it; `connect`: and connects at
    /// once, as ↵ on a typed string does.
    pub fn open(&self, connect: bool, window: &mut Window, cx: &mut App) {
        open_with(Mode::New, Entry::Pasted(self.0.clone()), connect, window, cx);
    }
}

/// Whether `text` is written as a connection string, readable or not.
pub(crate) fn looks_like_one(text: &str) -> bool {
    text.contains("://") || text.trim_start().starts_with("jdbc:") || text.contains(" -h ")
}

/// Reads `text` as typed into `field`.
pub fn read_typed(text: &str, field: Field) -> Typed {
    if text.trim().is_empty() {
        return Typed::Search;
    }
    // In a search, one bare word is a search, also "psql" and "mysql".
    let written = field == Field::Address || text.trim().contains(|c: char| c.is_whitespace() || ":/@=(".contains(c));
    let why = match core_api::connection_string(text) {
        Ok(parsed) if written => return Typed::Address(Address(parsed)),
        Ok(_) => return Typed::Search,
        Err(why) => why,
    };
    let unreadable = match field {
        Field::Address => true,
        Field::Search { matches } => looks_like_one(text) || (text.contains('@') && !matches),
    };
    if unreadable { Typed::Unreadable(logic::safe_reason(text, why)) } else { Typed::Search }
}

/// Whether what is typed into a search field may hold a password, so it is
/// masked.
pub fn hides_typed(text: &str) -> bool {
    logic::find_may_hold_secret(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_an_address_an_unreadable_one_or_a_search() {
        let search = Field::Search { matches: false };
        let shown = |text: &str| match read_typed(text, search) {
            Typed::Address(a) => Some(a.shown()),
            _ => None,
        };
        for text in ["postgres://app:s3cret@db/shop", "psql -h db -U app -d shop", "jdbc:postgresql://db/shop?user=app&password=s3cret"] {
            let shown = shown(text).unwrap_or_else(|| panic!("{text}"));
            assert!(shown.starts_with("postgres://app@db:5432/shop") && !shown.contains("s3cret"), "{text}: {shown}");
        }
        for text in ["shop", "psql", "mysql", "local mysql"] {
            assert!(matches!(read_typed(text, search), Typed::Search), "{text}");
        }
        let Typed::Unreadable(why) = read_typed("mongodb://app:s3cret@db/shop", search) else { panic!("unreadable") };
        assert!(!why.contains("s3cret"), "{why}");
    }
}
