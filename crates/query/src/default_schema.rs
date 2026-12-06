//! "Make this the default" in the location row's schema menu (phase 11f,
//! board ConnOpensIn): the connection's sessions open in the schema shown
//! (`ConnectionProfile::opens_in`), saved through [`ProfileStore`] like any
//! profile edit. New sessions and the sidebar follow from their next
//! connect; the session in front already is in that schema.
//!
//! MySQL and MariaDB have no schema apart from the database (Opens in is the
//! Database field there), so the item is not offered for them.

use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{ActiveTheme as _, v_flex};
use gpui_kit::{App, ParentElement as _, SharedString, Styled as _, div, rems};
use jnana_connections::ProfileStore;
use jnana_db::{ConnectionProfile, Engine};
use uuid::Uuid;

/// What the menu offers for `schema` on a connection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DefaultChoice {
    /// The engine has no schemas apart from the database.
    NotOffered,
    /// `schema` already is where the connection opens: "New tabs open in sales".
    IsDefault(String),
    /// "Make this the default", and the note under it.
    Make { note: String },
}

/// The choice for `schema` on `profile`.
pub fn choice(profile: &ConnectionProfile, schema: &str) -> DefaultChoice {
    if profile.engine == Engine::MySql || schema.trim().is_empty() {
        return DefaultChoice::NotOffered;
    }
    match profile.opens_in() {
        Some(current) if current == schema => DefaultChoice::IsDefault(format!("New tabs open in {schema}")),
        Some(current) => DefaultChoice::Make { note: format!("New tabs and the sidebar start in {schema}. Was {current}.") },
        None => DefaultChoice::Make { note: format!("New tabs and the sidebar start in {schema}.") },
    }
}

/// Sets where `connection` opens to `schema` and saves the profile.
/// Nothing when the connection is unknown or already opens there.
pub fn make_default(connection: Uuid, schema: &str, cx: &mut App) {
    let store = ProfileStore::global(cx);
    let Some(mut profile) = store.read(cx).profile(connection).cloned() else { return };
    if profile.opens_in() == Some(schema) {
        return;
    }
    profile.opens_in = Some(schema.to_string());
    store.update(cx, |s, cx| s.save(profile, cx));
}

/// Adds the item for the session's `schema` to the location row's schema
/// menu (after a separator): "Make this the default" with its note, or the
/// line saying new tabs already open there. Nothing for MySQL/MariaDB or
/// without a schema.
pub fn menu_item(menu: PopupMenu, connection: Uuid, schema: Option<SharedString>, cx: &App) -> PopupMenu {
    let Some(schema) = schema else { return menu };
    let Some(profile) = ProfileStore::global(cx).read(cx).profile(connection) else { return menu };
    match choice(profile, &schema) {
        DefaultChoice::NotOffered => menu,
        DefaultChoice::IsDefault(text) => menu.separator().item(PopupMenuItem::label(text)),
        DefaultChoice::Make { note } => {
            let note = SharedString::from(note);
            menu.separator().item(
                PopupMenuItem::element(move |_, cx| {
                    v_flex()
                        .w(rems(15.))
                        .child(div().child("Make this the default"))
                        .child(div().text_xs().text_color(cx.theme().muted_foreground).child(note.clone()))
                })
                .on_click(move |_, _, cx| make_default(connection, &schema, cx)),
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn profile(engine: Engine, opens_in: Option<&str>) -> ConnectionProfile {
        ConnectionProfile { opens_in: opens_in.map(Into::into), ..ConnectionProfile::new(engine) }
    }

    #[test]
    fn the_item_names_the_schema_and_what_it_was() {
        assert_eq!(
            choice(&profile(Engine::Postgres, Some("sales")), "audit"),
            DefaultChoice::Make { note: "New tabs and the sidebar start in audit. Was sales.".into() }
        );
        assert_eq!(
            choice(&profile(Engine::Oracle, None), "JNANA"),
            DefaultChoice::Make { note: "New tabs and the sidebar start in JNANA.".into() }
        );
        assert_eq!(choice(&profile(Engine::Postgres, Some("sales")), "sales"), DefaultChoice::IsDefault("New tabs open in sales".into()));
    }

    #[test]
    fn mysql_has_no_schema_apart_from_the_database() {
        assert_eq!(choice(&profile(Engine::MySql, None), "shop"), DefaultChoice::NotOffered);
        assert_eq!(choice(&profile(Engine::Postgres, None), " "), DefaultChoice::NotOffered);
    }
}
