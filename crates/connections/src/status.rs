use gpui_kit::component::{ActiveTheme as _, spinner::Spinner, Sizable as _};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, prelude::FluentBuilder as _};

use crate::ConnStatus;

/// A fixed-width status slot: filled dot when connected, ring when idle,
/// spinner while connecting, hollow danger ring when failed. Always paired with
/// a text label by the caller, so status never depends on colour alone.
#[derive(IntoElement)]
pub struct StatusIndicator {
    status: ConnStatus,
    lost: bool,
}

impl StatusIndicator {
    pub fn new(status: ConnStatus) -> Self {
        Self { status, lost: false }
    }

    /// Draw the session as lost (a danger ring), whatever `status` says.
    pub fn lost(mut self, lost: bool) -> Self {
        self.lost = lost;
        self
    }
}

impl RenderOnce for StatusIndicator {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = cx.theme();
        div()
            .size_4()
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .map(|this| match &self.status {
                _ if self.lost => {
                    this.child(div().size_2().rounded_full().border_1().border_color(theme.danger))
                }
                ConnStatus::Connecting => this.child(Spinner::new().xsmall()),
                ConnStatus::Connected => {
                    this.child(div().size_2().rounded_full().bg(theme.success))
                }
                ConnStatus::Failed(_) => {
                    this.child(div().size_2().rounded_full().border_1().border_color(theme.danger))
                }
                ConnStatus::Idle => this.child(div().size_2().rounded_full().border_1().border_color(theme.muted_foreground)),
            })
    }
}
