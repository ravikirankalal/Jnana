//! What an agent reads on demand (`codemode.describe("table tab")`): the
//! guides of docs/AGENTS.md, taken from that file so there is one text.
//!
//! Not here: the MCP instructions (`bridge`), how code reads a guide
//! (`jnana_codemode`).

use jnana_codemode::Guide;

const DOC: &str = include_str!("../../../../docs/AGENTS.md");

/// Every `<!-- guide: name -->` … `<!-- /guide -->` of `doc`.
fn parse(doc: &str) -> Vec<Guide> {
    doc.split("\n<!-- guide: ")
        .skip(1)
        .filter_map(|part| {
            let (name, rest) = part.split_once(" -->\n")?;
            let (text, _) = rest.split_once("\n<!-- /guide -->")?;
            Some(Guide { name: name.to_string(), text: text.trim().to_string() })
        })
        .collect()
}

pub(super) fn all() -> Vec<Guide> {
    parse(DOC)
}
