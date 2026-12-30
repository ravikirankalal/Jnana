//! What an agent is given of one cell: a long binary value cut to its first
//! bytes, saying so and how to read the rest.
//!
//! Not here: what a cell holds (`jnana_db`'s budget), the terminal's text for
//! an agent (`jnana_terminal`).

use jnana_db::ValueKind;

/// The most bytes of a binary value an agent is given.
const AGENT_BYTES: usize = 512;

/// `value` of a column of type `type_name` as an agent is told it: a stand-in
/// in its words, without the mark; a cut value ends in `…`, so it is never
/// written back as if it were whole.
pub fn cut_for_agent(type_name: &str, value: String) -> String {
    if jnana_db::is_stand_in(&value) {
        return jnana_db::stand_in_words(&value).to_string();
    }
    let binary = ValueKind::from_type_name(type_name) == ValueKind::Binary
        || ["GEOMETRY", "VECTOR"].iter().any(|t| type_name.eq_ignore_ascii_case(t));
    if !binary {
        return value;
    }
    let prefix = if value.starts_with("0x") || value.starts_with("\\x") { 2 } else { 0 };
    let hex = &value[prefix..];
    if hex.len() <= AGENT_BYTES * 2 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return value;
    }
    format!(
        "{} (cut: the first {AGENT_BYTES} of {} bytes; read the rest with your own SELECT using SUBSTR and HEX, \
         on PostgreSQL substring and encode)…",
        &value[..prefix + AGENT_BYTES * 2],
        hex.len() / 2
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_long_binary_values_are_cut_and_they_say_so() {
        let long = format!("0x{}", "AB".repeat(2_000));
        let told = cut_for_agent("BLOB", long.clone());
        assert!(told.starts_with(&long[..1_026]) && told.contains("the first 512 of 2000 bytes") && told.ends_with('…'), "{told}");
        assert!(told.len() < 1_250);
        let short = format!("0x{}", "AB".repeat(512));
        assert_eq!(cut_for_agent("BLOB", short.clone()), short);
        let text = "a".repeat(3_000);
        assert_eq!(cut_for_agent("TEXT", text.clone()), text);
        let told = cut_for_agent("TEXT", jnana_db::not_shown("9000 characters of text"));
        assert_eq!(told, "<not shown: 9000 characters of text>");
    }
}
