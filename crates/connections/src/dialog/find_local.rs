//! "Find on this computer…": the local scan and what it found, shown in the
//! connection dialog's page in the form's place. Picking a database, or going
//! back to the details, is an event for the dialog.
//!
//! Not here: what a pick does to the form (`super`), the footer's button that
//! opens this (`render.rs`), or the window's start view with everything Jnana
//! found (`crate::start_view`).

use gpui_kit::component::{
    ActiveTheme as _, Icon, IconName, Sizable as _, h_flex,
    button::{Button, ButtonVariants as _},
    progress::Progress,
    v_flex,
};
use gpui_kit::{
    AnyElement, Context, EventEmitter, FocusHandle, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _, Render, Styled as _, Task,
    Window, div, prelude::FluentBuilder as _,
};
use jnana_db::Engine;
use jnana_ui::system::{Caption, IconButton, LoadingRow};
use jnana_ui::AppIcon;

use super::style::{cv, panel};
use crate::core_api::Found;

#[derive(Debug, Clone)]
pub(crate) enum FindEvent {
    Picked(Found),
    /// Back to the form, nothing picked.
    Close,
}

enum Scan {
    Idle,
    Scanning,
    Found(Vec<Found>),
    Nothing,
    /// Looking is switched off for this run (`JNANA_NO_DISCOVERY`): nothing
    /// was looked for, and it says so (last QA).
    Off,
}

/// The local scan panel's title when it ends with nothing: that nothing
/// was found, or, with looking off, the Start view's words for it.
fn nothing_title(off: bool) -> &'static str {
    if off { crate::start_view::LOOKING_OFF } else { "Nothing found on this computer." }
}

pub(crate) struct FindPanel {
    scan: Scan,
    /// The panel's first row or button: focused when it opens, so Esc and
    /// the keyboard work in it.
    pub(crate) focus: FocusHandle,
    _scan_task: Option<Task<()>>,
}

impl EventEmitter<FindEvent> for FindPanel {}

impl FindPanel {
    pub(crate) fn new(cx: &mut Context<Self>) -> Self {
        Self { scan: Scan::Idle, focus: cx.focus_handle(), _scan_task: None }
    }

    pub(crate) fn scan(&mut self, cx: &mut Context<Self>) {
        if crate::discovery::scanning_off() {
            self.scan = Scan::Off;
            cx.notify();
            return;
        }
        self.scan = Scan::Scanning;
        let task = jnana_ui::on_tokio(cx, jnana_db::discover::local());
        self._scan_task = Some(cx.spawn(async move |this, cx| {
            let found = task.await;
            _ = this.update(cx, |this, cx| {
                this.scan = if found.is_empty() { Scan::Nothing } else { Scan::Found(found) };
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn render_scan(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let back = |id: &'static str, cx: &mut Context<Self>| {
            Button::new(id).outline().label("Back to the details").on_click(cx.listener(|_, _, _, cx| cx.emit(FindEvent::Close)))
        };
        let first = self.focus.clone();
        Some(match &self.scan {
            Scan::Idle => return None,
            Scan::Scanning => panel(&theme)
                .id("local-scanning")
                .gap_2()
                .p_3()
                .child(
                    h_flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div().flex_1().min_w_0().child(
                                LoadingRow::new("Checking localhost and Docker…").id("local-scan").detail("Ports 5432, 3306 and 1521, and running containers"),
                            ),
                        )
                        .child(div().w(cv(96.)).flex_none().child(Progress::new("local-progress").loading(true).accessibility_label("Scanning"))),
                )
                .child(h_flex().child(back("scanning-back", cx).track_focus(&first)))
                .into_any_element(),
            Scan::Nothing => panel(&theme)
                .id("local-none")
                .gap_1()
                .p_3()
                .text_sm()
                .child(div().font_weight(FontWeight::MEDIUM).child(nothing_title(false)))
                .child(Caption::new("local-none-note", "Is the database running in Docker or on another port?"))
                .child(
                    h_flex()
                        .gap_2()
                        .pt_1()
                        .child(back("none-manual", cx).track_focus(&first))
                        .child(Button::new("none-rescan").ghost().label("Scan again").on_click(cx.listener(|this, _, _, cx| this.scan(cx)))),
                )
                .into_any_element(),
            // Looking is off for this run: no Scan again (it would do
            // nothing), only the way back.
            Scan::Off => panel(&theme)
                .id("local-off")
                .gap_1()
                .p_3()
                .text_sm()
                .child(div().font_weight(FontWeight::MEDIUM).child(nothing_title(true)))
                .child(Caption::new("local-off-note", crate::start_view::MAKE_ONE))
                .child(h_flex().pt_1().child(back("off-manual", cx).track_focus(&first)))
                .into_any_element(),
            Scan::Found(found) => {
                let count = found.len();
                let rows = found.iter().enumerate().map(|(ix, f)| {
                    let found = f.clone();
                    let place = f.location();
                    Button::new(gpui_kit::ElementId::Name(format!("found-{}", f.port).into()))
                        .when(ix == 0, |b| b.track_focus(&first))
                        .ghost()
                        .w_full()
                        .h_auto()
                        .py_2()
                        .px_2()
                        .justify_start()
                        .accessibility_label(format!("{} on {}", f.product, place))
                        .child(
                            h_flex()
                                .w_full()
                                .gap(cv(10.))
                                .child(if f.product.contains("MariaDB") {
                                    marks_slot(&[jnana_db::EngineMark::MariaDb], &theme).into_any_element()
                                } else {
                                    glyph(f.engine, &theme).into_any_element()
                                })
                                .child(
                                    v_flex()
                                        .flex_1()
                                        .min_w_0()
                                        .items_start()
                                        .gap(cv(2.))
                                        .child(
                                            h_flex()
                                                .child(div().font_weight(FontWeight::MEDIUM).child(f.product.clone()))
                                                .when_some(f.version.clone(), |row, v| {
                                                    row.child(div().text_color(theme.muted_foreground).child(format!(" · {v}")))
                                                }),
                                        )
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_family(theme.mono_font_family.clone())
                                                .text_color(theme.muted_foreground)
                                                .child(place),
                                        ),
                                )
                                .child(Icon::new(IconName::ChevronRight).small().text_color(theme.muted_foreground)),
                        )
                        .on_click(cx.listener(move |_, _, _, cx| cx.emit(FindEvent::Picked(found.clone()))))
                });
                panel(&theme)
                    .id("local-found")
                    .text_sm()
                    .child(
                        h_flex()
                            .justify_between()
                            .h(cv(34.))
                            .pl_3()
                            .pr(cv(6.))
                            .text_xs()
                            .border_b_1()
                            .border_color(theme.border)
                            .child(div().font_weight(FontWeight::MEDIUM).child(format!("Found {count} on this computer")))
                            .child(
                                IconButton::new("rescan", AppIcon::Refresh, "Scan again")
                                    .on_click(cx.listener(|this, _, _, cx| this.scan(cx))),
                            ),
                    )
                    .child(v_flex().p_1().children(rows))
                    .child(
                        div()
                            .px_3()
                            .py_2()
                            .text_xs()
                            .text_color(theme.muted_foreground)
                            .border_t_1()
                            .border_color(theme.border)
                            .child("Scanned ports 5432, 3306 and 1521 and running Docker containers."),
                    )
                    .child(h_flex().px_3().pb_2().child(back("found-back", cx)))
                    .into_any_element()
            }
        })
    }
}

/// The database's mark (phase 11f), muted; MySQL or MariaDB shows both
/// until the server says which.
fn glyph(engine: Engine, theme: &gpui_kit::component::Theme) -> impl IntoElement + use<> {
    let marks: &[jnana_db::EngineMark] = match engine {
        Engine::Postgres => &[jnana_db::EngineMark::Postgres],
        Engine::MySql => &[jnana_db::EngineMark::MySql, jnana_db::EngineMark::MariaDb],
        Engine::Oracle => &[jnana_db::EngineMark::Oracle],
    };
    marks_slot(marks, theme)
}

/// One mark, or two side by side, in the 28-unit slot.
fn marks_slot(marks: &[jnana_db::EngineMark], theme: &gpui_kit::component::Theme) -> impl IntoElement + use<> {
    let size = if marks.len() > 1 { cv(14.) } else { cv(20.) };
    let dark = theme.is_dark();
    h_flex()
        .min_w(cv(28.))
        .h(cv(28.))
        .flex_none()
        .gap(cv(2.))
        .items_center()
        .justify_center()
        .children(marks.iter().map(move |m| jnana_ui::engine_mark(*m).size(size).text_color(jnana_ui::engine_color(*m, dark))))
}

impl Render for FindPanel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex().id("find-local-panel").w_full().children(self.render_scan(cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Last QA: with looking off for this run, the dialog's local scan says
    /// so in the Start view's words, not "Nothing found".
    #[test]
    fn looking_off_says_so_in_the_start_views_words() {
        assert_eq!(nothing_title(false), "Nothing found on this computer.");
        assert_eq!(nothing_title(true), "Looking for databases on this computer is off for this run.");
        assert_eq!(crate::start_view::MAKE_ONE, "Make one yourself: it takes a host, a user and a password.");
    }
}
