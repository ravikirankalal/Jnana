//! MariaDB's types and values (10.11, 11.4, 13.1): MySQL's, without what
//! MariaDB does otherwise, and its own.
//!
//! Not here: the types both have, and the shared SQL forms (`mysql`).
//!
//! Version numbers (`since`) are major × 100 + minor.

use super::mysql;
use super::spec::{Same, SameName, Spec, Type, ty};

pub fn spec() -> Spec {
    // JSON is a longtext here, and VECTOR is MariaDB's own form.
    let shared = mysql::TYPES.iter().filter(|t| !matches!(t.label, "json" | "vector")).copied();
    let types: Vec<Type> = shared.chain(OWN.iter().copied()).collect();
    let base = mysql::spec();
    let same_names: Vec<SameName> = base
        .same_names
        .iter()
        .filter(|s| s.name != "JSON")
        .chain(OWN_SAME_NAMES)
        .map(|s| SameName { name: s.name, sql: s.sql, input: s.input, shown: s.shown, note: s.note })
        .collect();
    let documented: Vec<&'static str> = base.documented.iter().copied().chain(["uuid", "inet4", "inet6"]).collect();
    Spec {
        types: Vec::leak(types),
        documented: Vec::leak(documented),
        same_names: Vec::leak(same_names),
        major_version: "SELECT CAST(SUBSTRING_INDEX(VERSION(), '.', 1) AS UNSIGNED) * 100 \
                        + CAST(SUBSTRING_INDEX(SUBSTRING_INDEX(VERSION(), '.', 2), '.', -1) AS UNSIGNED)",
        ..base
    }
}

const fn same_name(name: &'static str, sql: &'static str, input: &'static str, shown: &'static str, note: &'static str) -> SameName {
    SameName { name, sql, input, shown: Some(shown), note }
}

const OWN_SAME_NAMES: &[SameName] = &[
    same_name("JSON", "json", "'{\"b\":1,  \"a\":2}'", "{\"b\":1,  \"a\":2}", "a longtext kept as written; MySQL's is normalised"),
    same_name("UUID", "uuid", "'A0EEBC999C0B4EF8BB6D6BB9BD380A11'", "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11", "lower case with hyphens, as PostgreSQL's"),
    same_name("INET", "inet6", "'::FFFF:1.2.3.4'", "::ffff:1.2.3.4", "INET4 and INET6; PostgreSQL has one inet"),
];

const OWN: &[Type] = &[
    ty(
        "json",
        &[
            ("object", "'{\"b\":1, \"a\":[1,null]}'"), ("json null", "'null'"), ("string", "'\"text\"'"),
            ("lines", "CONCAT('{', CHAR(10), '\"a\": 1}')"), ("emoji", "'{\"e\":\"😀\"}'"),
        ],
    )
    .compared(Same::Text)
    .no_key(),
    ty(
        "uuid",
        &[
            ("nil", "'00000000-0000-0000-0000-000000000000'"), ("max", "'ffffffff-ffff-ffff-ffff-ffffffffffff'"),
            ("version 1", "'6ccd780c-baba-1026-9564-5b8c656024db'"), ("plain", "'a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11'"),
        ],
    )
    .since(1007),
    ty("inet4", &[("zero", "'0.0.0.0'"), ("all", "'255.255.255.255'"), ("plain", "'192.168.0.1'")]).since(1010),
    ty("inet6", &[("loopback", "'::1'"), ("mapped", "'::ffff:1.2.3.4'"), ("any", "'::'"), ("link local", "'fe80::1'")]).since(1005),
    ty("vector", &[("three", "VEC_FromText('[1.5,-2,0]')")])
        .written("vector(3)")
        .since(1107)
        .no_key()
        .shown_as("IF({v} IS NULL, NULL, CONCAT('0x', HEX({v})))"),
];
