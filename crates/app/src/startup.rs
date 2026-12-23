//! The window's root while Jnana opens: the splash, then the workspace.
//!
//! The window paints first, then builds the workspace on the next frame, so
//! a slow start shows the brand instead of a blank window. The splash (the
//! approved design: the loading mark, the name and the version) appears only
//! when opening has already taken longer than `SHOW_AFTER`; once shown it stays
//! at least `MIN_SHOWN`, then fades out over `FADE`. A fast start never
//! flashes it. `JNANA_NO_SPLASH=1` turns it off: the screenshot harness sets
//! it, so runs are deterministic.

use std::time::{Duration, Instant};

use gpui_kit::component::{ActiveTheme as _, TitleBar, h_flex, v_flex};
use gpui_kit::{
    Animation, AnimationExt as _, AppContext as _, Context, Div, Entity, Stateful, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div, px,
};
use jnana_ui::BrandMark;

use crate::Workspace;

const SHOW_AFTER: Duration = Duration::from_millis(200);
const MIN_SHOWN: Duration = Duration::from_millis(600);
const FADE: Duration = Duration::from_millis(150);

#[derive(Clone, Copy, PartialEq, Debug)]
enum Splash {
    /// Not shown (yet, or ever: a fast start).
    Hidden,
    /// Shown since.
    Shown(Instant),
    /// Fading out over the ready workspace.
    Fading,
    /// Done.
    Gone,
}

pub struct Startup {
    workspace: Option<Entity<Workspace>>,
    splash: Splash,
}

impl Startup {
    /// `launched` is when the process started: the splash's threshold counts
    /// everything before the window could paint.
    pub fn new(launched: Instant, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let opted_out = std::env::var_os("JNANA_NO_SPLASH").is_some_and(|v| v == "1");
        let splash = if !opted_out && launched.elapsed() >= SHOW_AFTER {
            Splash::Shown(Instant::now())
        } else {
            Splash::Hidden
        };
        // Let this frame paint, then build the workspace.
        cx.on_next_frame(window, |this, window, cx| this.build(window, cx));
        Self { workspace: None, splash }
    }

    /// For the headless tests: a finished startup around a window's
    /// workspace, as the agent tools find it.
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn of_workspace(workspace: Entity<Workspace>) -> Self {
        Self { workspace: Some(workspace), splash: Splash::Hidden }
    }

    /// The workspace, once built (the automation driver, debug builds).
    pub fn workspace(&self) -> Option<Entity<Workspace>> {
        self.workspace.clone()
    }

    fn build(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace = Some(cx.new(|cx| Workspace::new(window, cx)));
        match self.splash {
            Splash::Shown(since) => {
                let wait = MIN_SHOWN.saturating_sub(since.elapsed());
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(wait).await;
                    let _ = this.update(cx, |this, cx| {
                        this.splash = Splash::Fading;
                        cx.notify();
                    });
                    cx.background_executor().timer(FADE).await;
                    let _ = this.update(cx, |this, cx| {
                        this.splash = Splash::Gone;
                        cx.notify();
                    });
                })
                .detach();
            }
            _ => self.splash = Splash::Gone,
        }
        cx.notify();
    }

    fn render_splash(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let theme = cx.theme();
        v_flex()
            .id("splash")
            .absolute()
            .inset_0()
            .bg(theme.background)
            .text_color(theme.foreground)
            .child(TitleBar::new())
            .child(
                v_flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .gap_4()
                    .pb(px(38.))
                    .child(BrandMark::new("splash-mark", px(112.)).loading())
                    .child(
                        v_flex()
                            .items_center()
                            .gap_1()
                            .child(div().text_2xl().font_weight(FontWeight::SEMIBOLD).child("Jnana"))
                            .child(
                                h_flex()
                                    .text_xs()
                                    .font_family(theme.mono_font_family.clone())
                                    .text_color(theme.muted_foreground)
                                    .child(env!("CARGO_PKG_VERSION")),
                            ),
                    ),
            )
    }
}

impl Render for Startup {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div().size_full().relative().bg(cx.theme().background);
        let root = match &self.workspace {
            Some(ws) => root.child(ws.clone()),
            None => root,
        };
        match self.splash {
            Splash::Shown(_) => root.child(self.render_splash(cx)),
            Splash::Fading => root.child(
                self.render_splash(cx)
                    .with_animation("splash-fade", Animation::new(FADE), |el, t| el.opacity(1.0 - t)),
            ),
            Splash::Hidden | Splash::Gone => root,
        }
    }
}
