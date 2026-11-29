use gpui_kit::component::{ActiveTheme as _, spinner::Spinner, Sizable as _};
use gpui_kit::{App, IntoElement, ParentElement as _, RenderOnce, Styled as _, Window, div, prelude::FluentBuilder as _};

use crate::SessionStatus;

/// A fixed-width status slot: filled dot when connected, ring when idle,
/// spinner while connecting, hollow danger ring when failed. Always paired with
/// a text label by the caller, so status never depends on colour alone.
#[derive(IntoElement)]
pub struct StatusIndicator {
    status: Option<SessionStatus>,
}

impl StatusIndicator {
    pub fn new(status: Option<&SessionStatus>) -> Self {
        Self { status: status.cloned() }
    }

    /// Short state text for the same status ("connected", "connecting…", "failed", "").
    pub fn label(status: Option<&SessionStatus>) -> &'static str {
        match status {
            Some(SessionStatus::Connected(_)) => "connected",
            Some(SessionStatus::Connecting) => "connecting…",
            Some(SessionStatus::Failed(_)) => "failed",
            None => "",
        }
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
                Some(SessionStatus::Connecting) => this.child(Spinner::new().xsmall()),
                Some(SessionStatus::Connected(_)) => {
                    this.child(div().size_2().rounded_full().bg(theme.success))
                }
                Some(SessionStatus::Failed(_)) => {
                    this.child(div().size_2().rounded_full().border_1().border_color(theme.danger))
                }
                None => this.child(div().size_2().rounded_full().border_1().border_color(theme.muted_foreground)),
            })
    }
}
