//! The start view's title.
//!
//! Not here: the scan's line, progress and places (`scan_log.rs`).

use gpui_kit::component::label::Label;
use gpui_kit::{AnyElement, FontWeight, InteractiveElement as _, IntoElement, Styled as _, rems};

/// The page's name.
pub(super) fn title() -> AnyElement {
    Label::new("Connect to a database").id("start-title").text_xl().line_height(rems(1.75)).font_weight(FontWeight::SEMIBOLD).into_any_element()
}
