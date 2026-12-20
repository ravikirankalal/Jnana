//! Divider: a quiet break in a list ("12 min later"), canvas component
//! Divider. The kit's Separator as is (its label in text_xs, muted); this
//! helper only fixes the one way Jnana draws it, so call sites don't.

use gpui_kit::SharedString;
use gpui_kit::component::separator::Separator;

/// A horizontal rule with `label` on it; an empty label gives the bare rule
/// (the kit would draw an empty chip on it).
pub fn divider(label: impl Into<SharedString>) -> Separator {
    let label = label.into();
    if label.is_empty() { Separator::horizontal() } else { Separator::horizontal().label(label) }
}

#[cfg(test)]
mod tests {
    use gpui_kit::{IntoElement as _, TestAppContext};

    use super::*;
    use crate::system::harness;

    #[gpui_kit::test]
    fn it_draws_its_label(cx: &mut TestAppContext) {
        let window = harness::mount(cx, |_, _| divider("12 min later").into_any_element());
        harness::look(cx, window, |_, _| {});
    }
}
