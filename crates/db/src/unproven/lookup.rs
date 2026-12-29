//! The dictionary queries of [`super`]: the user's code once per connection,
//! and what one object depends on and is written as.
//!
//! Not here: judging what they answer (`unproven.rs`), running them
//! (`connection.rs`).

use super::{Object, REACHING};
use crate::Engine;
use crate::sql::quote_literal_standard as lit;

const OURS: &str = "(SELECT username FROM all_users WHERE oracle_maintained = 'Y')";
const CODE: &str = "('FUNCTION', 'PACKAGE', 'TYPE', 'OPERATOR')";

/// The user's code: (owner, name, kind, target owner, target name).
pub(crate) fn catalog_sql(engine: Engine) -> String {
    if engine == Engine::Postgres {
        return "SELECT DISTINCT '', p.proname, l.lanname, NULL, NULL FROM pg_proc p JOIN pg_language l ON l.oid = p.prolang
WHERE NOT l.lanpltrusted AND l.lanname NOT IN ('internal', 'c', 'sql')"
            .into();
    }
    let reaching = REACHING.iter().map(|n| lit(n)).collect::<Vec<_>>().join(", ");
    format!(
        "SELECT owner, object_name, object_type, CAST(NULL AS VARCHAR2(128)), CAST(NULL AS VARCHAR2(128)) FROM all_objects
WHERE object_type IN {CODE} AND owner NOT IN {OURS}
UNION ALL
SELECT s.owner, s.synonym_name, o.object_type, o.owner, o.object_name FROM all_synonyms s
JOIN all_objects o ON o.owner = s.table_owner AND o.object_name = s.table_name
WHERE o.object_type IN ('FUNCTION', 'PACKAGE', 'TYPE', 'OPERATOR', 'VIEW')
AND (o.owner NOT IN {OURS} OR s.synonym_name <> o.object_name AND o.object_name IN ({reaching}))
UNION ALL
SELECT owner, name, 'VIEW', NULL, NULL FROM (SELECT DISTINCT owner, name FROM
(SELECT owner, name, type, referenced_owner, referenced_name, referenced_type, referenced_link_name
FROM all_dependencies WHERE owner NOT IN {OURS})
WHERE type = 'VIEW'
START WITH referenced_link_name IS NOT NULL OR referenced_name IN ({reaching})
OR referenced_type IN {CODE} AND referenced_owner NOT IN {OURS}
CONNECT BY NOCYCLE PRIOR owner = referenced_owner AND PRIOR name = referenced_name)"
    )
}

fn pairs(objects: &[Object]) -> String {
    objects.iter().map(|o| format!("({}, {})", lit(&o.owner), lit(&o.name))).collect::<Vec<_>>().join(", ")
}

/// Everything below `objects`, all levels: (from kind, owner, name, kind,
/// link, supplied).
pub(crate) fn references_sql(objects: &[Object]) -> String {
    format!(
        "SELECT DISTINCT type, referenced_owner, referenced_name, referenced_type, referenced_link_name,
CASE WHEN referenced_owner IN {OURS} THEN 'Y' END FROM
(SELECT owner, name, type, referenced_owner, referenced_name, referenced_type, referenced_link_name
FROM all_dependencies WHERE owner NOT IN {OURS})
START WITH (owner, name) IN ({})
CONNECT BY NOCYCLE PRIOR referenced_owner = owner AND PRIOR referenced_name = name",
        pairs(objects)
    )
}

/// The source lines of `objects` the session may see: (owner, name, type,
/// text).
pub(crate) fn source_sql(objects: &[Object]) -> String {
    format!(
        "SELECT owner, name, type, text FROM all_source WHERE (owner, name) IN ({})
AND type IN ('FUNCTION', 'PROCEDURE', 'PACKAGE', 'PACKAGE BODY', 'TYPE', 'TYPE BODY')
ORDER BY owner, name, type, line",
        pairs(objects)
    )
}
