//! TypeFamily: what a column holds, as one glyph and one ink wherever a data
//! type stands (board `edit-schema`, phase 35): a type's family in, its look
//! out. Six families, for the eight kinds of value the engines are read in:
//! JSON, bytes and UUIDs are one, being what programs read rather than people,
//! and because no more hues are free beside those that mean a change, a
//! refusal, a drop, a key or an actor. Text has the page's own ink and an
//! unknown type is muted, so a table of mostly text stays quiet.
//!
//! Not here: which kind a type's name is (`jnana_db::ValueKind`), the type's
//! own words (the caller draws them beside the glyph), the hues themselves
//! (`crate::Accent`).

use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _};
use gpui_kit::{App, Hsla, InteractiveElement as _, IntoElement, ParentElement as _, RenderOnce, Role, SharedString, StatefulInteractiveElement as _, Styled as _, TestSupportExt as _, Window, div};
use jnana_db::ValueKind;

use crate::{Accent, AppIcon};

/// The family of a data type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeFamily {
    Text,
    Number,
    Truth,
    Time,
    /// JSON, bytes, UUIDs.
    Structured,
    /// The database's own types, and those not known.
    Other,
}

impl From<ValueKind> for TypeFamily {
    fn from(kind: ValueKind) -> Self {
        match kind {
            ValueKind::Text => Self::Text,
            ValueKind::Number => Self::Number,
            ValueKind::Bool => Self::Truth,
            ValueKind::Temporal => Self::Time,
            ValueKind::Json | ValueKind::Binary | ValueKind::Uuid => Self::Structured,
            ValueKind::Other => Self::Other,
        }
    }
}

impl TypeFamily {
    /// Of a type as the server writes it ("numeric(10,2)").
    pub fn of(type_name: &str) -> Self {
        ValueKind::from_type_name(type_name).into()
    }

    pub(crate) fn icon(self) -> AppIcon {
        match self {
            Self::Text => AppIcon::HoldsText,
            Self::Number => AppIcon::HoldsNumbers,
            Self::Truth => AppIcon::HoldsTruth,
            Self::Time => AppIcon::HoldsTimes,
            Self::Structured => AppIcon::HoldsStructure,
            Self::Other => AppIcon::HoldsOther,
        }
    }

    /// In a word, for who doesn't see the glyph.
    pub fn word(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Number => "number",
            Self::Truth => "true or false",
            Self::Time => "date or time",
            Self::Structured => "structured",
            Self::Other => "other type",
        }
    }

    /// The ink of the type's words and glyph.
    pub(crate) fn ink(self, cx: &App) -> Hsla {
        match self {
            Self::Text => cx.theme().foreground,
            Self::Number => Accent::TypeNumber.color(cx),
            Self::Truth => Accent::TypeBool.color(cx),
            Self::Time => Accent::TypeTime.color(cx),
            Self::Structured => Accent::TypeStructured.color(cx),
            Self::Other => cx.theme().muted_foreground,
        }
    }
}

/// The family's glyph alone, in its ink.
#[derive(IntoElement)]
pub struct TypeMark {
    id: SharedString,
    family: TypeFamily,
}

impl TypeMark {
    pub fn new(id: impl Into<SharedString>, family: TypeFamily) -> Self {
        Self { id: id.into(), family }
    }
}

impl RenderOnce for TypeMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        div()
            .id(self.id)
            .test_support()
            .role(Role::Image)
            .aria_label(self.family.word())
            .flex_none()
            .text_color(self.family.ink(cx))
            .child(Icon::new(self.family.icon()).xsmall())
    }
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use gpui_kit::component::v_flex;
    use gpui_kit::test::TestWindowExt as _;

    use super::*;
    use crate::system::harness;

    /// The same type is of the same family on every engine, and each says
    /// which without its colour.
    #[gpui_kit::test]
    fn a_type_is_marked_by_its_family(cx: &mut TestAppContext) {
        const TYPES: [(&str, &str); 9] = [
            ("character varying(40)", "text"),
            ("VARCHAR2(40)", "text"),
            ("numeric(10,2)", "number"),
            ("bigint", "number"),
            ("boolean", "true or false"),
            ("timestamp with time zone", "date or time"),
            ("jsonb", "structured"),
            ("uuid", "structured"),
            ("order_state", "other type"),
        ];
        let window = harness::mount(cx, |_, _| v_flex().children(TYPES.map(|(name, _)| TypeMark::new(name, TypeFamily::of(name)))).into_any_element());
        harness::look(cx, window, |window, _| {
            for (name, word) in TYPES {
                assert_eq!(window.find(name).label(), Some(word), "{name}");
            }
        });
    }
}
